//! Native tests of the Aquarius, SushiSwap V3 and Comet hops against mainnet code, all verified by
//! `fixtures/wasm/SHA256SUMS`: the Aggregator v3 (`72138d72…`), the Aquarius router (`b369fb31…`),
//! constant-product pool (`ba2e2579…`), LP token (`72eb5d52…`), plane (`bca81fb6…`), config storage
//! (`497976cf…`) and reward boost feed (`3f605ed5…`), the SushiSwap V3 factory (`9f94c577…`) and
//! pool (`003710b3…`), and the Comet pool (`d735c339…`). Each is set up through its own functions;
//! the Aquarius reward and boost tokens are Stellar asset contracts, as on mainnet.
//!
//! The budget is raised as in `soroswap_tests.rs`; the mainnet per-invocation limits still apply.
extern crate std;
use crate::{
    soroswap_tests::{context_error, execute, origin, route, single, swap, v3, AMOUNT, FEE},
    testutils::{Fixture, VAULT_WASM},
    types::*,
};
use soroban_sdk::{
    symbol_short,
    testutils::Address as _,
    token::{StellarAssetClient, TokenClient},
    vec,
    xdr::{ScError, ScErrorCode},
    Address, BytesN, Env, FromVal, IntoVal, Symbol, Vec, U256,
};

#[allow(clippy::too_many_arguments)]
mod aqua {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/aqua_router_b369fb31.wasm");
}
#[allow(clippy::too_many_arguments)]
mod aqua_pool {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/aqua_pool_ba2e2579.wasm");
}
mod aqua_token {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/aqua_lp_token_72eb5d52.wasm");
}
mod aqua_plane {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/aqua_plane_bca81fb6.wasm");
}
mod aqua_config {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/aqua_config_storage_497976cf.wasm");
}
mod aqua_feed {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/aqua_boost_feed_3f605ed5.wasm");
}
mod sushi_factory {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/sushi_factory_9f94c577.wasm");
}
#[allow(clippy::too_many_arguments)]
mod sushi_pool {
    // Named by the pool's spec but not defined in it; only the unused `SwapStepResult` holds one.
    type SqrtPriceX96 = soroban_sdk::U256;
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/sushi_pool_003710b3.wasm");
}
mod comet {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/comet_pool_d735c339.wasm");
}

const PROTOCOL_BPS: u32 = 10;
const DEPTH: i128 = SEED_ASSETS * 100;

struct Venues {
    f: Fixture,
    /// The Aquarius router.
    aqua: Address,
    /// The pool hash of a constant-product pool at a 0.3% fee, and at a 0.1% fee.
    hash: BytesN<32>,
    other_hash: BytesN<32>,
    /// A listed and an unlisted USDC/XLM pool of each venue.
    sushi: [Address; 2],
    comet: [Address; 2],
}

// v3 with the Aquarius router, and pools seeded at parity with the oracle fixture.
// route_contracts = [Sushi USDC/XLM, Comet USDC/XLM]. aqua_pools = USDC/XLM, USDC/RESERVE and
// RESERVE/XLM under `hash`. Not listed: USDC/RISK under `hash`, USDC/XLM under `other_hash`, and a
// second Sushi and Comet USDC/XLM pool.
fn fixture() -> Venues {
    let mut venues = None;
    let f = Fixture::with_venue(Env::default(), false, false, |e, admin, tokens| {
        e.cost_estimate()
            .budget()
            .reset_limits(400_000_000, 1 << 30);
        let (usdc, xlm, reserve, risk) = (&tokens[0], &tokens[1], &tokens[2], &tokens[3]);
        let lp = Address::generate(e);
        for t in tokens {
            StellarAssetClient::new(e, t).mint(&lp, &(DEPTH * 20));
        }
        let aqua = e.register(aqua::WASM, ());
        let router = aqua::Client::new(e, &aqua);
        router.init_admin(admin);
        let plane = e.register(aqua_plane::WASM, ());
        aqua_plane::Client::new(e, &plane).init_admin(admin);
        let sac = || {
            e.register_stellar_asset_contract_v2(admin.clone())
                .address()
        };
        let admins = vec![e, admin.clone()];
        router.set_privileged_addrs(admin, admin, admin, admin, &admins, admin);
        router.set_pool_hash(admin, &e.deployer().upload_contract_wasm(aqua_pool::WASM));
        router.set_token_hash(admin, &e.deployer().upload_contract_wasm(aqua_token::WASM));
        router.set_reward_token(admin, &sac());
        router.set_reward_boost_config(
            admin,
            &sac(),
            &e.register(aqua_feed::WASM, (admin, admin, admin)),
        );
        router.set_pools_plane(admin, &plane);
        router.init_config_storage(admin, &e.register(aqua_config::WASM, (admin, admin)));
        router.configure_init_pool_payment(admin, &sac(), &0, &0, &0, admin);
        let mut hashes = std::vec![];
        for (a, b, fee) in [
            (usdc, xlm, 30),
            (usdc, reserve, 30),
            (reserve, xlm, 30),
            (usdc, risk, 30),
            (usdc, xlm, 10),
        ] {
            let set = pair(e, a, b);
            let (hash, _) = router.init_standard_pool(&lp, &set, &fee);
            let depth = vec![e, DEPTH as u128, DEPTH as u128];
            router.deposit(&lp, &set, &hash, &depth, &0);
            hashes.push(hash);
        }
        let factory = e.register(
            sushi_factory::WASM,
            (
                admin,
                e.deployer().upload_contract_wasm(sushi_pool::WASM),
                admin,
            ),
        );
        let parity = U256::from_u32(e, 1).shl(96);
        let mut pools = Vec::new(e);
        for fee in [3000, 500] {
            let pool = sushi_factory::Client::new(e, &factory)
                .create_and_initialize_pool(usdc, xlm, &fee, &parity);
            let p = sushi_pool::Client::new(e, &pool);
            p.mint(
                &lp,
                &lp,
                &-887_220,
                &887_220,
                &(DEPTH as u128),
                &p.get_oracle_hints(),
            );
            pools.push_back(pool);
        }
        for _ in 0..2 {
            let pool = e.register(comet::WASM, ());
            comet::Client::new(e, &pool).init(
                &lp,
                &vec![e, usdc.clone(), xlm.clone()],
                &vec![e, 5_000_000i128, 5_000_000],
                &vec![e, DEPTH, DEPTH],
                &30_000,
            );
            pools.push_back(pool);
        }
        let v3 = e.register(
            v3::WASM,
            (
                admin,
                Address::generate(e),
                PROTOCOL_BPS,
                PROTOCOL_BPS,
                Address::generate(e),
                &aqua,
            ),
        );
        let listed = vec![e, pools.get(0).unwrap(), pools.get(2).unwrap()];
        venues = Some((aqua, hashes, pools));
        (v3, listed)
    });
    let (aqua, hashes, pools) = venues.unwrap();
    let e = &f.e;
    let mut config = f.client().config();
    for (a, b) in [
        (&f.usdc, &f.xlm),
        (&f.usdc, &f.reserve),
        (&f.reserve, &f.xlm),
    ] {
        config
            .aqua_pools
            .push_back((pair(e, a, b), hashes[0].clone()));
    }
    e.mock_all_auths();
    f.client().configure(&config);
    e.mock_auths(&[]);
    Venues {
        aqua,
        hash: hashes[0].clone(),
        other_hash: hashes[4].clone(),
        sushi: [pools.get(0).unwrap(), pools.get(1).unwrap()],
        comet: [pools.get(2).unwrap(), pools.get(3).unwrap()],
        f,
    }
}
/// The token set of an Aquarius pool: sorted by address.
fn pair(e: &Env, a: &Address, b: &Address) -> Vec<Address> {
    if a < b {
        vec![e, a.clone(), b.clone()]
    } else {
        vec![e, b.clone(), a.clone()]
    }
}
/// An Aqua hop from `token_in` whose steps each name a pool by token pair and hash, and the step's output.
fn aqua(e: &Env, token_in: &Address, steps: &[(&Address, &Address, &BytesN<32>, &Address)]) -> Hop {
    let mut s = Vec::new(e);
    for (a, b, hash, out) in steps {
        s.push_back((pair(e, a, b), (*hash).clone(), (*out).clone()));
    }
    Hop::Aqua(AquaHop {
        steps: s,
        token_in: token_in.clone(),
    })
}
fn sushi(v: &Venues, pool: &Address) -> Hop {
    let f = &v.f;
    Hop::Sushi(SushiHop {
        pool: pool.clone(),
        token_in: f.usdc.clone(),
        token_out: f.xlm.clone(),
        zero_for_one: sushi_pool::Client::new(&f.e, pool).token0() == f.usdc,
    })
}
fn comet(v: &Venues, pool: &Address) -> Hop {
    Hop::Comet(CometHop {
        pool: pool.clone(),
        token_in: v.f.usdc.clone(),
        token_out: v.f.xlm.clone(),
    })
}
fn aqua_pool(v: &Venues, a: &Address, b: &Address) -> Address {
    aqua::Client::new(&v.f.e, &v.aqua).get_pool(&pair(&v.f.e, a, b), &v.hash)
}
/// Runs `s`, a USDC -> XLM swap of AMOUNT, and checks that the vault spent exactly AMOUNT and got at least the
/// minimum, that the treasury got the fee and that `pools` took the routes' USDC.
fn accepted(v: &Venues, s: Swap, pools: &[Address]) {
    let (f, e) = (&v.f, &v.f.e);
    let (usdc, xlm) = (TokenClient::new(e, &f.usdc), TokenClient::new(e, &f.xlm));
    let treasury = v3::Client::new(e, &f.router).config().treasury;
    let held = |pools: &[Address]| pools.iter().map(|p| usdc.balance(p)).sum::<i128>();
    let (before, before_pools) = (usdc.balance(&f.vault), held(pools));
    let minimum = s.minimum;
    assert_eq!(execute(f, s), Ok(()));
    assert_eq!(before - usdc.balance(&f.vault), AMOUNT);
    assert!(xlm.balance(&f.vault) >= minimum);
    assert_eq!(usdc.balance(&treasury), FEE);
    assert_eq!(held(pools) - before_pools, AMOUNT - FEE);
}
/// `s` fails with `error`, raised by the vault, and the vault's holdings are unchanged.
fn reverts(v: &Venues, s: Swap, error: Error) {
    let f = &v.f;
    let before = f.client().holdings();
    assert_eq!(execute(f, s), Err(error.into()));
    assert_eq!(
        origin(&f.e),
        (f.vault.clone(), ScError::Contract(error as u32))
    );
    assert_eq!(f.client().holdings(), before);
}

#[test]
fn aquarius_hop_through_a_listed_pool_swaps_through_the_real_router_and_pool() {
    let v = fixture();
    let f = &v.f;
    let h = aqua(&f.e, &f.usdc, &[(&f.usdc, &f.xlm, &v.hash, &f.xlm)]);
    accepted(&v, single(f, h), &[aqua_pool(&v, &f.usdc, &f.xlm)]);
}
#[test]
fn two_step_aquarius_hop_through_an_intermediate_asset_leaves_its_balance_unchanged() {
    let v = fixture();
    let f = &v.f;
    let h = aqua(
        &f.e,
        &f.usdc,
        &[
            (&f.usdc, &f.reserve, &v.hash, &f.reserve),
            (&f.reserve, &f.xlm, &v.hash, &f.xlm),
        ],
    );
    accepted(&v, single(f, h), &[aqua_pool(&v, &f.usdc, &f.reserve)]);
    assert_eq!(TokenClient::new(&f.e, &f.reserve).balance(&f.vault), 0);
}
#[test]
fn aquarius_hop_with_a_listed_token_set_and_an_unlisted_pool_hash_fails_unauthorized_in_the_vault()
{
    let v = fixture();
    let f = &v.f;
    // A real USDC/XLM pool at another fee, under its own hash.
    let h = aqua(&f.e, &f.usdc, &[(&f.usdc, &f.xlm, &v.other_hash, &f.xlm)]);
    reverts(&v, single(f, h), Error::Unauthorized);
}
#[test]
fn aquarius_hop_with_a_listed_pool_hash_under_an_unlisted_token_set_fails_unauthorized_in_the_vault(
) {
    let v = fixture();
    let f = &v.f;
    // The real USDC/RISK pool shares the hash of the listed pools, as pools do on mainnet.
    let h = aqua(&f.e, &f.usdc, &[(&f.usdc, &f.risk, &v.hash, &f.risk)]);
    let mut s = f.swap(&f.usdc, &f.risk, AMOUNT);
    s.routes = vec![&f.e, route(f, AMOUNT - FEE, &[h])];
    reverts(&v, s, Error::Unauthorized);
}
#[test]
fn sushiswap_v3_hop_through_a_listed_pool_swaps_through_the_real_pool() {
    let v = fixture();
    accepted(&v, single(&v.f, sushi(&v, &v.sushi[0])), &v.sushi[..1]);
}
#[test]
fn sushiswap_v3_hop_through_an_unlisted_pool_fails_unauthorized_in_the_vault() {
    let v = fixture();
    reverts(
        &v,
        single(&v.f, sushi(&v, &v.sushi[1])),
        Error::Unauthorized,
    );
}
#[test]
fn comet_hop_through_a_listed_pool_swaps_through_the_real_pool() {
    let v = fixture();
    accepted(&v, single(&v.f, comet(&v, &v.comet[0])), &v.comet[..1]);
}
#[test]
fn comet_hop_through_an_unlisted_pool_fails_unauthorized_in_the_vault() {
    let v = fixture();
    reverts(
        &v,
        single(&v.f, comet(&v, &v.comet[1])),
        Error::Unauthorized,
    );
}
#[test]
fn one_leg_split_between_aquarius_and_sushiswap_v3_routes_runs_in_one_swap() {
    let v = fixture();
    let f = &v.f;
    let half = (AMOUNT - FEE) / 2;
    let s = swap(
        f,
        &[
            route(
                f,
                half,
                &[aqua(&f.e, &f.usdc, &[(&f.usdc, &f.xlm, &v.hash, &f.xlm)])],
            ),
            route(f, AMOUNT - FEE - half, &[sushi(&v, &v.sushi[0])]),
        ],
    );
    let aqua = aqua_pool(&v, &f.usdc, &f.xlm);
    let usdc = TokenClient::new(&f.e, &f.usdc);
    let before = [usdc.balance(&aqua), usdc.balance(&v.sushi[0])];
    accepted(&v, s, &[aqua.clone(), v.sushi[0].clone()]);
    assert_eq!(usdc.balance(&aqua) - before[0], half);
    assert_eq!(usdc.balance(&v.sushi[0]) - before[1], AMOUNT - FEE - half);
}
#[test]
fn aquarius_hop_without_steps_fails_invalid_and_phoenix_hop_fails_unauthorized_in_the_vault() {
    for case in 0..2 {
        let v = fixture();
        let f = &v.f;
        if case == 0 {
            reverts(&v, single(f, aqua(&f.e, &f.usdc, &[])), Error::Invalid);
        } else {
            let h = Hop::Phoenix(PhoenixHop {
                pool: v.sushi[0].clone(),
                token_in: f.usdc.clone(),
                token_out: f.xlm.clone(),
            });
            reverts(&v, single(f, h), Error::Unauthorized);
        }
    }
}
#[test]
fn aquarius_hop_of_five_steps_fails_invalid_and_of_four_unlisted_steps_fails_unauthorized() {
    for (n, error) in [(5, Error::Invalid), (4, Error::Unauthorized)] {
        let v = fixture();
        let f = &v.f;
        // USDC/XLM under `other_hash` is not listed.
        let (usdc, xlm) = (&f.usdc, &f.xlm);
        let steps = [
            (usdc, xlm, &v.other_hash, xlm),
            (usdc, xlm, &v.other_hash, usdc),
            (usdc, xlm, &v.other_hash, xlm),
            (usdc, xlm, &v.other_hash, usdc),
            (usdc, xlm, &v.other_hash, xlm),
        ];
        reverts(&v, single(f, aqua(&f.e, usdc, &steps[..n])), error);
    }
}
#[test]
fn aquarius_step_whose_listed_pool_holds_an_unconfigured_token_fails_invalid_in_the_vault() {
    let v = fixture();
    let f = &v.f;
    let e = &f.e;
    let mut tokens = std::vec![f.usdc.clone(), f.xlm.clone(), Address::generate(e)];
    tokens.sort();
    let tokens = Vec::from_slice(e, &tokens);
    let mut config = f.client().config();
    config
        .aqua_pools
        .push_back((tokens.clone(), v.hash.clone()));
    // Written to storage: `configure` refuses an entry that names an unconfigured token.
    e.as_contract(&f.vault, || {
        e.storage()
            .instance()
            .set(&crate::storage::Key::Config, &config)
    });
    let h = Hop::Aqua(AquaHop {
        steps: vec![e, (tokens, v.hash.clone(), f.xlm.clone())],
        token_in: f.usdc.clone(),
    });
    reverts(&v, single(f, h), Error::Invalid);
}
#[test]
fn an_aquarius_step_output_is_an_intermediate_whose_balance_must_not_change() {
    // The v3-ABI mock pays one atom of RESERVE to the vault as a side transfer.
    let f = Fixture::new(false, false);
    let e = &f.e;
    let hash = BytesN::from_array(e, &[1; 32]);
    let mut config = f.client().config();
    for (a, b) in [(&f.usdc, &f.reserve), (&f.reserve, &f.xlm)] {
        config.aqua_pools.push_back((pair(e, a, b), hash.clone()));
    }
    e.mock_all_auths();
    f.client().configure(&config);
    e.as_contract(&f.router, || {
        e.storage()
            .instance()
            .set(&symbol_short!("inflow"), &f.reserve)
    });
    let h = aqua(
        e,
        &f.usdc,
        &[
            (&f.usdc, &f.reserve, &hash, &f.reserve),
            (&f.reserve, &f.xlm, &hash, &f.xlm),
        ],
    );
    let mut s = f.swap(&f.usdc, &f.xlm, AMOUNT);
    s.routes = vec![e, route(&f, AMOUNT, &[h])];
    assert_eq!(execute(&f, s), Err(Error::Slippage.into()));
}
#[test]
fn a_token_of_an_aquarius_step_pool_is_an_intermediate_whose_balance_must_not_change() {
    // RESERVE is only in the step's pool; in the failing case the v3-ABI mock pays the vault one atom of it.
    for inflow in [false, true] {
        let f = Fixture::new(false, false);
        let e = &f.e;
        let hash = BytesN::from_array(e, &[1; 32]);
        let mut tokens = std::vec![f.usdc.clone(), f.xlm.clone(), f.reserve.clone()];
        tokens.sort();
        let tokens = Vec::from_slice(e, &tokens);
        let mut config = f.client().config();
        config.aqua_pools.push_back((tokens.clone(), hash.clone()));
        e.mock_all_auths();
        f.client().configure(&config);
        if inflow {
            e.as_contract(&f.router, || {
                e.storage()
                    .instance()
                    .set(&symbol_short!("inflow"), &f.reserve)
            });
        }
        let h = Hop::Aqua(AquaHop {
            steps: vec![e, (tokens, hash, f.xlm.clone())],
            token_in: f.usdc.clone(),
        });
        let mut s = f.swap(&f.usdc, &f.xlm, AMOUNT);
        s.routes = vec![e, route(&f, AMOUNT, &[h])];
        let expected = if inflow {
            Err(Error::Slippage.into())
        } else {
            Ok(())
        };
        assert_eq!(execute(&f, s), expected);
    }
}
#[test]
fn curve_hop_fails_to_decode_in_the_native_and_the_wasm_vault_and_moves_nothing() {
    // The vault's `Hop` has no Curve variant, so the route is built with v3's own types and sent
    // to `execute` as a raw invocation. Decoding the hop in the vault's route checks fails in the
    // host, and the caller sees the host's Context error, not a vault error code.
    let native = fixture();
    let wasm = Fixture::from_wasm(VAULT_WASM, false, false);
    for (f, raised) in [
        (&native.f, ScErrorCode::InvalidInput),
        (&wasm, ScErrorCode::MissingValue),
    ] {
        let e = &f.e;
        let curve = vec![
            e,
            v3::Route {
                amount_in: AMOUNT - FEE,
                hops: vec![
                    e,
                    v3::Hop::Curve(v3::CurveHop {
                        i: 0,
                        j: 1,
                        pool: f.pair.clone(),
                        token_in: f.usdc.clone(),
                        token_out: f.xlm.clone(),
                    }),
                ],
            },
        ];
        let mut s = f.swap(&f.usdc, &f.xlm, AMOUNT);
        s.routes = Vec::from_val(e, &curve.to_val());
        let p = f.plan(vec![e, Action::Swap(s)], 0);
        let before = f.client().holdings();
        f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
        assert_eq!(
            e.try_invoke_contract::<(), soroban_sdk::Error>(
                &f.vault,
                &Symbol::new(e, "execute"),
                vec![e, p.into_val(e)],
            ),
            Err(Ok(context_error()))
        );
        assert_eq!(origin(e), (f.vault.clone(), ScError::Value(raised)));
        assert_eq!(f.client().holdings(), before);
    }
}
