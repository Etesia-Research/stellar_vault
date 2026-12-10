//! Native tests of the Aquarius, SushiSwap V3 and Comet hops against mainnet code, all verified by
//! `fixtures/wasm/SHA256SUMS`: the Aggregator v3 (`72138d72…`), the Aquarius router (`b369fb31…`),
//! constant-product pool (`ba2e2579…`), LP token (`72eb5d52…`), plane (`bca81fb6…`), config storage
//! (`497976cf…`) and reward boost feed (`3f605ed5…`), the SushiSwap V3 factory (`9f94c577…`) and
//! pool (`003710b3…`), and the Comet pool (`d735c339…`). Each is set up through its own functions;
//! the Aquarius reward and boost tokens are Stellar asset contracts, as on mainnet.
//!
//! The budget is raised as in `soroswap_tests.rs`; the mainnet per-invocation limits still apply.
//!
//! The exempt flattens at the end run on the pinned Blend stack (`Fixture::blend_with_venue`) with these venues and a
//! Soroswap router, factory and pair (`4c3db3eb…`, `5db738b0…`, `18051456…`). The pool's oracle is `OracleFixture`, a
//! double; the venues are real, so no fill is set: each fill is found by quoting the real swap (`Quoter`, a test
//! contract that swaps and reverts) and searching the input.
extern crate std;
use crate::{
    blend::PoolClient,
    configure_tests::call,
    execution::AggregatorClient,
    soroswap_tests::{context_error, execute, origin, route, single, swap, v3, AMOUNT, FEE},
    testutils::{Fixture, VAULT_WASM},
    types::*,
};
use soroban_sdk::{
    auth::{ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    contract, contractimpl, panic_with_error, symbol_short,
    testutils::Address as _,
    token::{StellarAssetClient, TokenClient},
    vec,
    xdr::{ScError, ScErrorCode},
    Address, BytesN, Env, FromVal, IntoVal, Symbol, Val, Vec, U256,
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
#[allow(clippy::too_many_arguments)]
mod soroswap_router {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/soroswap_router.wasm");
}
mod soroswap_factory {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/soroswap_factory.wasm");
}
mod soroswap_pair {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/soroswap_pair.wasm");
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
    /// The listed Soroswap USDC/XLM pair, in `venues(true)` only.
    soroswap: Option<Address>,
}

// v3 with the Aquarius router, and pools seeded at parity with the oracle fixture.
// route_contracts = [Sushi USDC/XLM, Comet USDC/XLM]. aqua_pools = USDC/XLM, USDC/RESERVE and
// RESERVE/XLM under `hash`. Not listed: USDC/RISK under `hash`, USDC/XLM under `other_hash`, and a
// second Sushi and Comet USDC/XLM pool.
fn fixture() -> Venues {
    venues(false)
}
/// `fixture()` when `short` is false. When it is true, the same venues and, besides: the vault on the pinned Blend
/// stack (`Fixture::blend_with_venue`); the mainnet Soroswap router (`4c3db3eb…`), factory (`5db738b0…`) and pair
/// (`18051456…`), a USDC/XLM pair seeded at parity as in `soroswap_tests.rs`, as v3's Soroswap router; and that pair
/// listed last in route_contracts.
fn venues(short: bool) -> Venues {
    let mut venues = None;
    let venue = |e: &Env, admin: &Address, tokens: &[Address]| {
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
        let soroswap = short.then(|| {
            let factory = e.register(soroswap_factory::WASM, ());
            let pair_hash = e.deployer().upload_contract_wasm(soroswap_pair::WASM);
            soroswap_factory::Client::new(e, &factory).initialize(admin, &pair_hash);
            let router = e.register(soroswap_router::WASM, ());
            let r = soroswap_router::Client::new(e, &router);
            r.initialize(&factory);
            r.add_liquidity(usdc, xlm, &DEPTH, &DEPTH, &0, &0, &lp, &u64::MAX);
            (
                router,
                soroswap_factory::Client::new(e, &factory).get_pair(usdc, xlm),
            )
        });
        let v3 = e.register(
            v3::WASM,
            (
                admin,
                Address::generate(e),
                PROTOCOL_BPS,
                PROTOCOL_BPS,
                soroswap
                    .as_ref()
                    .map(|(router, _)| router.clone())
                    .unwrap_or_else(|| Address::generate(e)),
                &aqua,
            ),
        );
        let mut listed = vec![e, pools.get(0).unwrap(), pools.get(2).unwrap()];
        if let Some((_, pair)) = &soroswap {
            listed.push_back(pair.clone());
        }
        venues = Some((aqua, hashes, pools, soroswap.map(|(_, pair)| pair)));
        (v3, listed)
    };
    let f = if short {
        Fixture::blend_with_venue(Env::default(), venue)
    } else {
        Fixture::with_venue(Env::default(), false, false, venue)
    };
    let (aqua, hashes, pools, soroswap) = venues.unwrap();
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
        soroswap,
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

// An exempt flatten whose buy-back crosses each venue (read of stage 2, "The meeting with piece 08", row 3; design
// 3.4 and 8.4), on the pinned Blend stack. The venues are real pools: a fill cannot be set, so the test finds, for
// each fill it needs, the USDC input that the venue turns into exactly that XLM, by quoting the swap through the
// aggregator in the same ledger state (`Quoter`) and searching the input.

/// One whole token, seven decimals.
const U: i128 = 10_000_000;

/// Test code. What the aggregator pays for `s` in the current state, without changing it: the quoter swaps as the vault
/// does (one authorization, the aggregator's pull of exactly `amount`), then reverts with the amount of `token_out`
/// it received as its error code, so the top-level call, and the swap with it, is rolled back.
#[contract]
struct Quoter;
#[contractimpl]
impl Quoter {
    pub fn quote(e: Env, v3: Address, s: Swap) {
        let this = e.current_contract_address();
        let out = TokenClient::new(&e, &s.token_out);
        let before = out.balance(&this);
        // Made after the read above: it holds for the next contract call only.
        e.authorize_as_current_contract(vec![
            &e,
            InvokerContractAuthEntry::Contract(SubContractInvocation {
                context: ContractContext {
                    contract: s.token_in.clone(),
                    fn_name: symbol_short!("transfer"),
                    args: (&this, &v3, s.amount).into_val(&e),
                },
                sub_invocations: vec![&e],
            }),
        ]);
        AggregatorClient::new(&e, &v3).swap_exact_in(
            &this,
            &s.token_in,
            &s.amount,
            &s.token_out,
            &s.minimum,
            &s.routes,
            &None,
        );
        let received = u32::try_from(out.balance(&this) - before).unwrap();
        panic_with_error!(&e, soroban_sdk::Error::from_contract_error(received));
    }
}
/// The aggregator's protocol fee on `amount`, which a route's share leaves out.
fn protocol_fee(amount: i128) -> i128 {
    amount * i128::from(PROTOCOL_BPS) / BPS
}
/// A swap of `amount` of `input` for at least 99% of it in `output` (the slippage bound at the oracle fixture's equal
/// marks), over one route of `hop`.
fn over(f: &Fixture, input: &Address, output: &Address, amount: i128, hop: Hop) -> Swap {
    Swap {
        token_in: input.clone(),
        token_out: output.clone(),
        amount,
        minimum: (amount * 99 + 99) / 100,
        routes: vec![&f.e, route(f, amount - protocol_fee(amount), &[hop])],
    }
}
/// The XLM that `quoter` receives for `paid` USDC over `hop`, read and rolled back.
fn quote(v: &Venues, quoter: &Address, hop: &Hop, paid: i128) -> i128 {
    let f = &v.f;
    let mut s = over(f, &f.usdc, &f.xlm, paid, hop.clone());
    s.minimum = 1;
    match QuoterClient::new(&f.e, quoter).try_quote(&f.router, &s) {
        Err(Ok(err)) if err.is_type(soroban_sdk::xdr::ScErrorType::Contract) => {
            i128::from(err.get_code())
        }
        other => panic!("{other:?}"),
    }
}
/// The least USDC input for which the venue of `hop` pays at least `fill` XLM, found by bisection (the fill grows with
/// the input); the venue must pay exactly `fill` for it.
fn paying(v: &Venues, quoter: &Address, hop: &Hop, fill: i128) -> i128 {
    let (mut lo, mut hi) = (fill, fill * 101 / 100);
    assert!(quote(v, quoter, hop, lo) < fill && quote(v, quoter, hop, hi) >= fill);
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if quote(v, quoter, hop, mid) >= fill {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    assert_eq!(
        quote(v, quoter, hop, hi),
        fill,
        "no input pays exactly {fill}"
    );
    hi
}
fn raw_debt(f: &Fixture) -> i128 {
    let pool = PoolClient::new(&f.e, &f.pool);
    let r = pool.get_reserve(&f.xlm);
    let d = pool
        .get_positions(&f.vault)
        .liabilities
        .get(r.config.index)
        .unwrap_or(0);
    (d * r.data.d_rate + PRICE_SCALE - 1) / PRICE_SCALE
}
fn xlm_held(f: &Fixture) -> i128 {
    TokenClient::new(&f.e, &f.xlm).balance(&f.vault)
}
/// `venues(true)` with equity 10,000 USDC (the seed and 9,000 of the user's) and a short opened by the vault's own
/// `execute`: 300 USDC of collateral, 100 XLM borrowed and sold for the Reserve asset over the Aquarius RESERVE/XLM
/// pool, and 1 USDC into the Reserve asset over the Aquarius USDC/RESERVE pool (a plan must bring the book nearer the
/// target). Health on the pool's oracle is 285 / 133.33, inside [1.25, 3]. No XLM is held: the shortfall of a buy-back
/// is the whole debt. With a quoter holding 1,000 USDC.
fn short() -> (Venues, Address) {
    let v = venues(true);
    let (f, e) = (&v.f, &v.f.e);
    f.deposit(SEED_ASSETS * 9);
    assert_eq!(f.client().total_assets(), 10_000 * U);
    let (usdc, xlm, reserve) = (&f.usdc, &f.xlm, &f.reserve);
    f.execute(vec![
        e,
        Action::Collateral(usdc.clone(), 300 * U),
        Action::Borrow(xlm.clone(), 100 * U),
        Action::Swap(over(
            f,
            xlm,
            reserve,
            100 * U,
            aqua(e, xlm, &[(reserve, xlm, &v.hash, reserve)]),
        )),
        Action::Swap(over(
            f,
            usdc,
            reserve,
            U,
            aqua(e, usdc, &[(usdc, reserve, &v.hash, reserve)]),
        )),
    ]);
    assert_eq!((raw_debt(f), xlm_held(f)), (100 * U, 0));
    let quoter = e.register(Quoter, ());
    e.mock_all_auths();
    StellarAssetClient::new(e, usdc).mint(&quoter, &(1_000 * U));
    e.mock_auths(&[]);
    (v, quoter)
}
/// The executor's `unwind` of `actions` with its exact authorization, checked on success.
fn unwind(f: &Fixture, actions: &Vec<Action>) -> Result<(), soroban_sdk::Error> {
    let args: Vec<Val> = (actions.clone(), f.client().state().nonce, u64::MAX).into_val(&f.e);
    f.auth(&f.executor, "unwind", args.clone());
    let r = call(f, "unwind", args.clone());
    if r.is_ok() {
        assert_eq!(f.e.auths(), f.authorized(&f.executor, "unwind", args));
    }
    r
}
/// For the buy-back hop that `hop` gives (with the pool that takes its USDC): on a fresh `short()` each time, an exempt
/// `unwind` of [buy-back of USDC into XLM over the hop, Repay of 110 XLM (more than the debt), Release of the 300 USDC
/// of collateral] with the venue paying exactly the shortfall, and exactly the shortfall plus its tolerance, flattens
/// the short to zero and leaves `State.turnover` and `State.loss` unchanged; the venue paying one unit more than that
/// is `Limit` and changes nothing.
fn flattens_over(hop: fn(&Venues) -> (Hop, Address)) {
    for at_tolerance in [false, true] {
        let (v, quoter) = short();
        let (f, e, c) = (&v.f, &v.f.e, v.f.client());
        let pool = PoolClient::new(e, &f.pool);
        let (hop, venue) = hop(&v);
        let shortfall = raw_debt(f) - xlm_held(f);
        let tolerance = shortfall * i128::from(c.config().max_slippage_bps) / BPS;
        assert_eq!((shortfall, tolerance), (100 * U, U));
        let fill = shortfall + if at_tolerance { tolerance } else { 0 };
        let plan = |paid: i128| {
            vec![
                e,
                Action::Swap(over(f, &f.usdc, &f.xlm, paid, hop.clone())),
                Action::Repay(f.xlm.clone(), 110 * U),
                Action::Release(f.usdc.clone(), 300 * U),
            ]
        };
        let state = c.state();
        let positions = pool.get_positions(&f.vault);
        if at_tolerance {
            let paid = paying(&v, &quoter, &hop, fill + 1);
            assert_eq!(unwind(f, &plan(paid)), Err(Error::Limit.into()));
            assert_eq!(c.state(), state);
            assert_eq!(pool.get_positions(&f.vault), positions);
            assert_eq!(xlm_held(f), 0);
        }
        let paid = paying(&v, &quoter, &hop, fill);
        let usdc = TokenClient::new(e, &f.usdc);
        let taken = usdc.balance(&venue);
        unwind(f, &plan(paid)).unwrap();
        // The venue of the hop took the route's USDC.
        assert_eq!(usdc.balance(&venue) - taken, paid - protocol_fee(paid));
        let p = pool.get_positions(&f.vault);
        assert!(p.liabilities.is_empty() && p.collateral.is_empty());
        assert!(c
            .holdings()
            .iter()
            .all(|h| h.debt == 0 && h.collateral == 0));
        // What is bought beyond the debt stays as spot XLM.
        assert_eq!(xlm_held(f), fill - shortfall);
        // Exempt: only the nonce and the last execution move.
        assert_eq!(
            c.state(),
            State {
                nonce: state.nonce + 1,
                last_execution: e.ledger().sequence(),
                ..state
            }
        );
    }
}

#[test]
fn an_exempt_flatten_with_a_soroswap_buy_back_passes_at_the_shortfall_and_at_its_tolerance_and_is_limit_one_unit_above(
) {
    flattens_over(|v| {
        let pair = v.soroswap.clone().unwrap();
        let hop = Hop::Soroswap(SoroswapHop {
            pair: pair.clone(),
            token_in: v.f.usdc.clone(),
            token_out: v.f.xlm.clone(),
        });
        (hop, pair)
    });
}
#[test]
fn an_exempt_flatten_with_an_aquarius_buy_back_passes_at_the_shortfall_and_at_its_tolerance_and_is_limit_one_unit_above(
) {
    flattens_over(|v| {
        let f = &v.f;
        let hop = aqua(&f.e, &f.usdc, &[(&f.usdc, &f.xlm, &v.hash, &f.xlm)]);
        (hop, aqua_pool(v, &f.usdc, &f.xlm))
    });
}
#[test]
fn an_exempt_flatten_with_a_sushiswap_v3_buy_back_passes_at_the_shortfall_and_at_its_tolerance_and_is_limit_one_unit_above(
) {
    flattens_over(|v| (sushi(v, &v.sushi[0]), v.sushi[0].clone()));
}
#[test]
fn an_exempt_flatten_with_a_comet_buy_back_passes_at_the_shortfall_and_at_its_tolerance_and_is_limit_one_unit_above(
) {
    flattens_over(|v| (comet(v, &v.comet[0]), v.comet[0].clone()));
}
