// The pinned Soroswap Aggregator v3 ABI has eight parameters.
#![allow(clippy::too_many_arguments)]
extern crate std;
use crate::{blend::*, types::*, Vault, VaultClient};
use soroban_sdk::{
    contract, contractimpl, contracttype, map, panic_with_error, symbol_short,
    testutils::{
        Address as _, AuthorizedFunction, AuthorizedInvocation, Ledger, MockAuth, MockAuthInvoke,
    },
    token::{StellarAssetClient, TokenClient},
    vec, Address, Env, IntoVal, Map, Symbol, Vec,
};

#[contract]
pub struct OracleFixture;
#[contractimpl]
impl OracleFixture {
    pub fn mark(e: Env, asset: Address) -> Mark {
        e.storage().instance().get(&asset).unwrap_or(Mark {
            price: PRICE_SCALE,
            timestamp: e.ledger().timestamp(),
        })
    }
    pub fn lastprice(e: Env, asset: OracleAsset) -> Option<PriceData> {
        let OracleAsset::Stellar(a) = asset else {
            return None;
        };
        // Set only by `Fixture::no_lastprice`: the oracle has no price for `a`.
        if e.storage()
            .instance()
            .has(&(symbol_short!("nolast"), a.clone()))
        {
            return None;
        }
        let m = Self::mark(e, a);
        Some(PriceData {
            price: m.price,
            timestamp: m.timestamp,
        })
    }
    /// The decimals of `lastprice`, which the pinned Blend pool reads as its oracle's (pool/src/pool/pool.rs:102-110):
    /// the marks' twelve.
    pub fn decimals(_e: Env) -> u32 {
        12
    }
}
// Blend's emission records, which the vault no longer reads: the double still serves them.
#[contracttype]
#[derive(Clone, Debug)]
pub struct ReserveEmissionData {
    pub expiration: u64,
    pub eps: u64,
    pub index: i128,
    pub last_time: u64,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct UserEmissionData {
    pub index: i128,
    pub accrued: i128,
}
/// The pinned pool's refusals that the double models, with its error codes (pool/src/errors.rs).
pub const INVALID_HF: u32 = 1205;
pub const INVALID_UTIL_RATE: u32 = 1207;
pub const MIN_COLLATERAL_NOT_MET: u32 = 1224;
#[contract]
pub struct PoolFixture;
impl PoolFixture {
    fn value(e: &Env, key: (Symbol, Address), default: i128) -> i128 {
        e.storage().instance().get(&key).unwrap_or(default)
    }
    /// After a collateral withdrawal by a user with liabilities, the pool's health check
    /// (pool/src/pool/submit.rs:186-195, health_factor.rs), on the oracle's `lastprice` with a scalar of 10^7.
    fn check_health(e: &Env, p: &Positions) {
        use crate::math::mul_div;
        if p.liabilities.is_empty() {
            return;
        }
        let config = Self::get_config(e.clone());
        let oracle = HealthOracleClient::new(e, &config.oracle);
        let (mut collateral, mut liability) = (0, 0);
        for (i, asset) in Self::get_reserve_list(e.clone()).iter().enumerate() {
            let b = p.collateral.get(i as u32).unwrap_or(0);
            let d = p.liabilities.get(i as u32).unwrap_or(0);
            if b == 0 && d == 0 {
                continue;
            }
            let r = Self::get_reserve(e.clone(), asset.clone());
            let price = oracle
                .lastprice(&OracleAsset::Stellar(asset))
                .unwrap()
                .price;
            let b = mul_div(e, b, r.data.b_rate, PRICE_SCALE, false);
            let b = mul_div(e, b, i128::from(r.config.c_factor), 10_000_000, false);
            collateral += mul_div(e, price, b, r.scalar, false);
            let d = mul_div(e, d, r.data.d_rate, PRICE_SCALE, true);
            let d = mul_div(e, d, 10_000_000, i128::from(r.config.l_factor), true);
            liability += mul_div(e, price, d, r.scalar, true);
        }
        if mul_div(e, collateral, 10_000_000, liability, false) < 10_000_100 {
            panic_with_error!(e, soroban_sdk::Error::from_contract_error(INVALID_HF));
        }
        if collateral < config.min_collateral {
            panic_with_error!(
                e,
                soroban_sdk::Error::from_contract_error(MIN_COLLATERAL_NOT_MET)
            );
        }
    }
}
#[contractimpl]
impl PoolFixture {
    pub fn __constructor(e: Env, assets: Vec<Address>, oracle: Address) {
        e.storage()
            .instance()
            .set(&symbol_short!("assets"), &assets);
        e.storage()
            .instance()
            .set(&symbol_short!("oracle"), &oracle);
    }
    pub fn get_config(e: Env) -> PoolConfig {
        PoolConfig {
            oracle: e
                .storage()
                .instance()
                .get(&symbol_short!("oracle"))
                .unwrap(),
            min_collateral: e
                .storage()
                .instance()
                .get(&symbol_short!("mincoll"))
                .unwrap_or(1),
            bstop_rate: 0,
            status: 0,
            max_positions: 7,
        }
    }
    pub fn get_reserve_list(e: Env) -> Vec<Address> {
        e.storage()
            .instance()
            .get(&symbol_short!("assets"))
            .unwrap()
    }
    pub fn get_reserve(e: Env, asset: Address) -> Reserve {
        let assets = Self::get_reserve_list(e.clone());
        let index = assets.first_index_of(asset.clone()).unwrap();
        let b_rate = e
            .storage()
            .instance()
            .get(&(symbol_short!("brate"), asset.clone()))
            .unwrap_or(PRICE_SCALE);
        let d_rate = e
            .storage()
            .instance()
            .get(&(symbol_short!("drate"), asset.clone()))
            .unwrap_or(PRICE_SCALE);
        Reserve {
            asset: asset.clone(),
            scalar: 10_000_000,
            config: ReserveConfig {
                index,
                decimals: 7,
                c_factor: Self::value(&e, (symbol_short!("cfactor"), asset.clone()), 8_000_000)
                    as u32,
                l_factor: 8_000_000,
                util: 7_500_000,
                max_util: 9_500_000,
                r_base: 0,
                r_one: 0,
                r_two: 0,
                r_three: 0,
                reactivity: 0,
                supply_cap: MAX_AMOUNT,
                enabled: true,
            },
            data: ReserveData {
                b_rate,
                d_rate,
                ir_mod: 10_000_000,
                b_supply: Self::value(
                    &e,
                    (symbol_short!("bsupply"), asset.clone()),
                    100_000_000_000,
                ),
                d_supply: Self::value(
                    &e,
                    (symbol_short!("dsupply"), asset.clone()),
                    50_000_000_000,
                ),
                backstop_credit: 0,
                last_time: e.ledger().timestamp(),
            },
        }
    }
    pub fn get_positions(e: Env, address: Address) -> Positions {
        e.storage().persistent().get(&address).unwrap_or(Positions {
            supply: Map::new(&e),
            collateral: Map::new(&e),
            liabilities: Map::new(&e),
        })
    }
    pub fn get_reserve_emissions(e: Env, reserve_token_id: u32) -> Option<ReserveEmissionData> {
        e.storage()
            .instance()
            .get(&(symbol_short!("emission"), reserve_token_id))
    }
    pub fn get_user_emissions(
        e: Env,
        user: Address,
        reserve_token_id: u32,
    ) -> Option<UserEmissionData> {
        e.storage().persistent().get(&(user, reserve_token_id))
    }
    pub fn claim(e: Env, from: Address, reserve_token_ids: Vec<u32>, to: Address) -> i128 {
        from.require_auth();
        let _ = reserve_token_ids;
        let amount: i128 = e
            .storage()
            .instance()
            .get(&symbol_short!("claim"))
            .unwrap_or(0);
        if amount > 0 {
            let reward: Address = e
                .storage()
                .instance()
                .get(&symbol_short!("reward"))
                .unwrap();
            TokenClient::new(&e, &reward).transfer(&e.current_contract_address(), &to, &amount);
            e.storage().instance().set(&symbol_short!("claim"), &0i128);
        }
        amount
            + e.storage()
                .instance()
                .get::<_, i128>(&symbol_short!("badclaim"))
                .unwrap_or(0)
    }
    pub fn submit(
        e: Env,
        from: Address,
        spender: Address,
        to: Address,
        requests: Vec<Request>,
    ) -> Positions {
        spender.require_auth();
        if from != spender {
            from.require_auth();
        }
        assert!(!e
            .storage()
            .instance()
            .get(&symbol_short!("frozen"))
            .unwrap_or(false));
        let mut p = Self::get_positions(e.clone(), from.clone());
        let mut released = false;
        for r in requests.iter() {
            let reserve = Self::get_reserve(e.clone(), r.address.clone());
            let i = reserve.config.index;
            let token = TokenClient::new(&e, &r.address);
            let (map, rate) = match r.request_type {
                0 | 1 => (&mut p.supply, reserve.data.b_rate),
                2 | 3 => (&mut p.collateral, reserve.data.b_rate),
                _ => (&mut p.liabilities, reserve.data.d_rate),
            };
            let old = map.get(i).unwrap_or(0);
            let mut amount = r.amount;
            let shares = match r.request_type {
                0 | 2 => crate::math::mul_div(&e, amount, PRICE_SCALE, rate, false),
                1 | 3 => {
                    amount = amount.min(crate::math::mul_div(&e, old, rate, PRICE_SCALE, false));
                    crate::math::mul_div(&e, amount, PRICE_SCALE, rate, true)
                }
                4 => crate::math::mul_div(&e, amount, PRICE_SCALE, rate, true),
                5 => {
                    amount = amount.min(crate::math::mul_div(&e, old, rate, PRICE_SCALE, true));
                    crate::math::mul_div(&e, amount, PRICE_SCALE, rate, false)
                }
                _ => panic!("invalid request"),
            };
            let next = if matches!(r.request_type, 0 | 2 | 4) {
                old + shares
            } else {
                old - shares
            };
            assert!(next >= 0);
            if next == 0 {
                map.remove(i);
            } else {
                map.set(i, next);
            }
            // b-tokens are minted and burnt on the reserve's supply; a collateral withdrawal must leave its utilisation
            // below 100% (pool/src/pool/actions.rs:379, reserve.rs:113-140).
            if r.request_type <= 3 {
                let b_supply = reserve.data.b_supply
                    + if r.request_type % 2 == 0 {
                        shares
                    } else {
                        -shares
                    };
                e.storage()
                    .instance()
                    .set(&(symbol_short!("bsupply"), r.address.clone()), &b_supply);
                let supply =
                    crate::math::mul_div(&e, b_supply, reserve.data.b_rate, PRICE_SCALE, false);
                let liabilities = crate::math::mul_div(
                    &e,
                    reserve.data.d_supply,
                    reserve.data.d_rate,
                    PRICE_SCALE,
                    true,
                );
                if r.request_type == 3
                    && liabilities > 0
                    && (liabilities >= supply
                        || crate::math::mul_div(&e, liabilities, 10_000_000, supply, true)
                            >= 10_000_000)
                {
                    panic_with_error!(
                        &e,
                        soroban_sdk::Error::from_contract_error(INVALID_UTIL_RATE)
                    );
                }
                released |= r.request_type == 3;
            }
            if matches!(r.request_type, 0 | 2 | 5) {
                token.transfer(&spender, e.current_contract_address(), &amount);
            } else {
                token.transfer(&e.current_contract_address(), &to, &amount);
            }
        }
        if released {
            Self::check_health(&e, &p);
        }
        e.storage().persistent().set(&from, &p);
        p
    }
}
// A v3-ABI aggregator mock. `take` is the input it keeps (the rest is refunded), `output`
// the token_out it pays, `reenter` calls back into the vault and `inflow` pays one atom of
// that token as an unexpected side transfer.
#[contract]
pub struct RouterFixture;
#[contractimpl]
impl RouterFixture {
    pub fn swap_exact_in(
        e: Env,
        user: Address,
        token_in: Address,
        amount_in: i128,
        token_out: Address,
        min_out: i128,
        routes: Vec<Route>,
        partner: Option<Partner>,
    ) -> i128 {
        user.require_auth();
        assert!(!routes.is_empty() && partner.is_none());
        let this = e.current_contract_address();
        let store = e.storage().instance();
        let input = TokenClient::new(&e, &token_in);
        input.transfer(&user, &this, &amount_in);
        let take = store.get(&symbol_short!("take")).unwrap_or(amount_in);
        if take < amount_in {
            input.transfer(&this, &user, &(amount_in - take));
        }
        let output = store.get(&symbol_short!("output")).unwrap_or(amount_in);
        if store.get(&symbol_short!("reenter")).unwrap_or(false) {
            VaultClient::new(&e, &user).collect_fees();
        }
        if let Some(token) = store.get::<_, Address>(&symbol_short!("inflow")) {
            TokenClient::new(&e, &token).transfer(&this, &user, &1);
        }
        TokenClient::new(&e, &token_out).transfer(&this, &user, &output);
        let _ = min_out;
        output
    }
}

/// The schema 1 release that this one upgrades from, built from its source.
pub const VAULT_WASM_1: &[u8] = include_bytes!("../../../target/upgrade/vault-1/etesia_vault.wasm");
pub const VAULT_WASM: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/etesia_vault.wasm");
pub const VAULT_WASM_3: &[u8] = include_bytes!("../../../target/upgrade/vault-3/etesia_vault.wasm");
pub const VAULT_WASM_4: &[u8] = include_bytes!("../../../target/upgrade/vault-4/etesia_vault.wasm");

fn leb(w: &[u8], i: &mut usize) -> usize {
    let (mut value, mut shift) = (0, 0);
    loop {
        let b = w[*i];
        *i += 1;
        value |= usize::from(b & 0x7f) << shift;
        if b < 0x80 {
            return value;
        }
        shift += 7;
    }
}
fn bytes<'a>(w: &'a [u8], i: &mut usize) -> &'a [u8] {
    let n = leb(w, i);
    *i += n;
    &w[*i - n..*i]
}
fn text(w: &[u8], i: &mut usize) -> std::string::String {
    std::string::String::from_utf8(bytes(w, i).to_vec()).unwrap()
}
/// The payloads of the WASM module's sections with id `id`.
fn sections(wasm: &[u8], id: u8) -> std::vec::Vec<&[u8]> {
    let (mut i, mut out) = (8, std::vec::Vec::new());
    while i < wasm.len() {
        let section = wasm[i];
        i += 1;
        let payload = bytes(wasm, &mut i);
        if section == id {
            out.push(payload);
        }
    }
    out
}
/// (module, field) of every entry of the WASM import section.
pub fn wasm_imports(wasm: &[u8]) -> std::vec::Vec<(std::string::String, std::string::String)> {
    let mut out = std::vec::Vec::new();
    for s in sections(wasm, 2) {
        let mut i = 0;
        for _ in 0..leb(s, &mut i) {
            let module = text(s, &mut i);
            let field = text(s, &mut i);
            // A contract imports host functions only: kind 0 and a type index.
            assert_eq!(s[i], 0);
            i += 1;
            leb(s, &mut i);
            out.push((module, field));
        }
    }
    out
}
/// The function names of the WASM's `contractspecv0` section, sorted.
pub fn wasm_functions(wasm: &[u8]) -> std::vec::Vec<std::string::String> {
    use soroban_sdk::xdr::{Limited, Limits, ReadXdr, ScSpecEntry};
    let mut out = std::vec::Vec::new();
    for s in sections(wasm, 0) {
        let mut i = 0;
        if bytes(s, &mut i) != b"contractspecv0" {
            continue;
        }
        for entry in ScSpecEntry::read_xdr_iter(&mut Limited::new(&s[i..], Limits::none())) {
            if let ScSpecEntry::FunctionV0(f) = entry.unwrap() {
                out.push(f.name.0.to_utf8_string_lossy());
            }
        }
    }
    out.sort();
    out
}
/// The error a failed `require_auth` yields through a `try_` client call: the host narrows every recoverable
/// non-contract error to this one at the call boundary, so the `Auth` error is seen only in diagnostic events.
pub fn auth_error() -> soroban_sdk::Error {
    soroban_sdk::Error::from_type_and_code(
        soroban_sdk::xdr::ScErrorType::Context,
        soroban_sdk::xdr::ScErrorCode::InvalidAction,
    )
}
/// Asserts that `r` is the error a failed `require_auth` yields and that the host's diagnostic events name `who` as
/// the address whose authorization was missing: `auth_error()` alone is also what other host failures yield.
pub fn refused(e: &Env, r: Result<(), soroban_sdk::Error>, who: &Address) {
    use soroban_sdk::{
        xdr::{ContractEventBody, ScError, ScErrorCode, ScVal},
        TryFromVal,
    };
    assert_eq!(r, Err(auth_error()));
    let who = ScVal::try_from_val(e, &who.to_val()).unwrap();
    assert!(e.host().get_diagnostic_events().unwrap().0.iter().any(|h| {
        let ContractEventBody::V0(body) = &h.event.body;
        body.topics.get(1) == Some(&ScVal::Error(ScError::Auth(ScErrorCode::InvalidAction)))
            && matches!(&body.data, ScVal::Vec(Some(v)) if v.get(1) == Some(&who))
    }));
}
/// The functions of `contract` that the last top-level call invoked, in order, each with its argument (its arguments
/// as one `ScVal::Vec` when there are several): read from the host's diagnostic `fn_call` events.
pub fn invoked(
    e: &Env,
    contract: &Address,
) -> std::vec::Vec<(std::string::String, soroban_sdk::xdr::ScVal)> {
    use soroban_sdk::{
        xdr::{ContractEventBody, ScAddress, ScVal},
        TryFromVal,
    };
    let ScVal::Address(ScAddress::Contract(id)) =
        ScVal::try_from_val(e, &contract.to_val()).unwrap()
    else {
        panic!("not a contract address");
    };
    let mut out = std::vec::Vec::new();
    for h in e.host().get_diagnostic_events().unwrap().0.iter() {
        let ContractEventBody::V0(body) = &h.event.body;
        if let (Some(ScVal::Symbol(kind)), Some(ScVal::Bytes(called)), Some(ScVal::Symbol(name))) =
            (body.topics.first(), body.topics.get(1), body.topics.get(2))
        {
            if kind.0.as_slice() == b"fn_call" && called.as_slice() == id.0 .0.as_slice() {
                out.push((name.0.to_utf8_string_lossy(), body.data.clone()));
            }
        }
    }
    out
}

/// Test code: the pinned Blend v2 binaries of `fixtures/wasm/`, with their interfaces read from the binaries.
#[allow(clippy::too_many_arguments)]
pub mod pinned {
    pub mod pool {
        soroban_sdk::contractimport!(file = "../../fixtures/wasm/blend_pool_a41fc53d.wasm");
    }
    pub mod factory {
        soroban_sdk::contractimport!(file = "../../fixtures/wasm/blend_pool_factory_31328050.wasm");
    }
    pub mod backstop {
        soroban_sdk::contractimport!(file = "../../fixtures/wasm/blend_backstop_c1f4502a.wasm");
    }
    pub mod comet {
        soroban_sdk::contractimport!(file = "../../fixtures/wasm/comet_pool_d735c339.wasm");
    }
}
/// The Blend accounts and contracts of `Fixture::blend` besides the pool, which is `Fixture::pool`.
pub struct BlendStack {
    /// The pool's admin: `set_status`, `update_pool`.
    pub admin: Address,
    /// The third account: XLM supplied as collateral, so that the vault can borrow it; it can borrow USDC.
    pub lender: Address,
    pub backstop: Address,
    pub factory: Address,
    pub comet: Address,
    pub blnd: Address,
}
/// Test code. The fact sheet's mainnet Blend pool (doc/evidence d7-19 mainnet fact sheet, 04-blend-pool.json, as
/// `tools/d7-01-harness/stack.py` carries it): backstop take rate, maximum positions, and the XLM (index 0) and USDC
/// (index 1) reserve configurations. `min_collateral` is the fact sheet's 50,000,000 at the mainnet oracle's 7 decimals
/// (5 USD), here at the 12 decimals of `OracleFixture`.
pub const BLEND_BSTOP_RATE: u32 = 2_000_000;
pub const BLEND_MAX_POSITIONS: u32 = 6;
pub const BLEND_MIN_COLLATERAL: i128 = 50_000_000 * 100_000;
/// The fact sheet's lender XLM supply on mainnet, whole tokens: what the third account supplies.
pub const BLEND_LENDER_XLM: i128 = 2_778_069 * 10_000_000;
fn reserve_config(index: u32, usdc: bool) -> pinned::pool::ReserveConfig {
    let (c, util, max_util, r_base, r_one, r_two, reactivity, cap) = if usdc {
        (
            9_500_000,
            8_000_000,
            9_000_000,
            300_000,
            400_000,
            1_200_000,
            20,
            10i128.pow(16),
        )
    } else {
        (
            7_500_000,
            4_000_000,
            7_000_000,
            100_000,
            300_000,
            3_000_000,
            50,
            10i128.pow(17),
        )
    };
    pinned::pool::ReserveConfig {
        index,
        decimals: 7,
        c_factor: c,
        l_factor: c,
        util,
        max_util,
        r_base,
        r_one,
        r_two,
        r_three: 50_000_000,
        reactivity,
        supply_cap: cap,
        enabled: true,
    }
}
/// Asserts that `wasm` is the binary `name` of `fixtures/wasm/SHA256SUMS`.
pub fn pinned_wasm(e: &Env, name: &str, wasm: &[u8]) {
    let sums = include_str!("../../../fixtures/wasm/SHA256SUMS");
    let hash: std::string::String = e
        .crypto()
        .sha256(&soroban_sdk::Bytes::from_slice(e, wasm))
        .to_array()
        .iter()
        .map(|b| std::format!("{b:02x}"))
        .collect();
    assert!(
        sums.lines().any(|l| l == std::format!("{hash}  {name}")),
        "{name}"
    );
}
/// Test code. The pinned Blend stack on `e`, as `deploy_core` of `tools/d7-01-harness/stack.py` builds it, every
/// authorization mocked (set-up only). Each binary is checked against `fixtures/wasm/SHA256SUMS`.
///
/// 1. The Comet pool `comet_pool_d735c339`, BLND:USDC 80:20 with a fee of 0.3%, at the fact sheet's balances of the
///    mainnet Comet (7,635,972 BLND, 7,469 USDC): the backstop token.
/// 2. The backstop `blend_backstop_c1f4502a` and the pool factory `blend_pool_factory_31328050`, which name each other:
///    both addresses are generated first and the contracts registered at them, as Blend's own test fixture does
///    (test-suites/src/test_fixture.rs:94-123). No drop list; the emitter is a plain account (only `drop` and
///    `distribute` call it, and nothing here does).
/// 3. The pool `blend_pool_a41fc53d`, created by the factory's `deploy` (pool-factory/src/pool_factory.rs:61-116) with
///    `oracle` as its oracle. It starts in status 6, where `queue_set_reserve` has no timelock
///    (pool/src/pool/config.rs:78-82); XLM then USDC get indices 0 and 1 (config.rs:136).
/// 4. Every LP token goes to the pool's backstop (backstop/src/backstop/deposit.rs:8-33), which puts the pool above the
///    threshold of pool/src/pool/status.rs:129-148; the admin's `set_status(0)` (status.rs:80-90) then makes it active.
/// 5. The third account supplies the fact sheet's lender XLM as collateral.
fn blend_stack(
    e: &Env,
    usdc: &Address,
    xlm: &Address,
    oracle: &Address,
    token_admin: &Address,
) -> (Address, BlendStack) {
    use pinned::*;
    for (name, wasm) in [
        ("blend_pool_a41fc53d.wasm", pool::WASM),
        ("blend_pool_factory_31328050.wasm", factory::WASM),
        ("blend_backstop_c1f4502a.wasm", backstop::WASM),
        ("comet_pool_d735c339.wasm", comet::WASM),
    ] {
        pinned_wasm(e, name, wasm);
    }
    let admin = Address::generate(e);
    let lender = Address::generate(e);
    let blnd = e
        .register_stellar_asset_contract_v2(token_admin.clone())
        .address();
    let (blnd_amount, usdc_amount) = (7_635_972 * 10_000_000, 7_469 * 10_000_000);
    StellarAssetClient::new(e, &blnd).mint(&admin, &blnd_amount);
    StellarAssetClient::new(e, usdc).mint(&admin, &usdc_amount);
    let comet = e.register(comet::WASM, ());
    comet::Client::new(e, &comet).init(
        &admin,
        &vec![e, blnd.clone(), usdc.clone()],
        &vec![e, 8_000_000, 2_000_000],
        &vec![e, blnd_amount, usdc_amount],
        &30_000,
    );
    let backstop = Address::generate(e);
    let factory = Address::generate(e);
    e.register_at(
        &backstop,
        backstop::WASM,
        (
            comet.clone(),
            Address::generate(e),
            blnd.clone(),
            usdc.clone(),
            factory.clone(),
            Vec::<(Address, i128)>::new(e),
        ),
    );
    let pool_hash = e.deployer().upload_contract_wasm(pool::WASM);
    e.register_at(
        &factory,
        factory::WASM,
        (factory::PoolInitMeta {
            backstop: backstop.clone(),
            blnd_id: blnd.clone(),
            pool_hash,
        },),
    );
    let pool = factory::Client::new(e, &factory).deploy(
        &admin,
        &soroban_sdk::String::from_str(e, "Fixed v2.1"),
        &soroban_sdk::BytesN::from_array(e, &[7; 32]),
        oracle,
        &BLEND_BSTOP_RATE,
        &BLEND_MAX_POSITIONS,
        &BLEND_MIN_COLLATERAL,
    );
    let p = pool::Client::new(e, &pool);
    for (i, asset) in [xlm, usdc].into_iter().enumerate() {
        p.queue_set_reserve(asset, &reserve_config(i as u32, asset == usdc));
        assert_eq!(p.set_reserve(asset), i as u32);
    }
    let lp = comet::Client::new(e, &comet).balance(&admin);
    backstop::Client::new(e, &backstop).deposit(&admin, &pool, &lp);
    p.set_status(&0);
    assert_eq!(p.get_config().status, 0);
    StellarAssetClient::new(e, xlm).mint(&lender, &BLEND_LENDER_XLM);
    p.submit(
        &lender,
        &lender,
        &lender,
        &vec![
            e,
            pool::Request {
                request_type: 2,
                address: xlm.clone(),
                amount: BLEND_LENDER_XLM,
            },
        ],
    );
    (
        pool,
        BlendStack {
            admin,
            lender,
            backstop,
            factory,
            comet,
            blnd,
        },
    )
}

pub struct Fixture {
    pub e: Env,
    /// The pinned Blend stack of `Fixture::blend`, whose pool is `pool`; `None` on the pool double.
    pub blend: Option<BlendStack>,
    pub vault: Address,
    pub admin: Address,
    pub user: Address,
    pub executor: Address,
    pub guardian: Address,
    pub recipient: Address,
    pub usdc: Address,
    pub xlm: Address,
    pub reserve: Address,
    pub risk: Address,
    pub oracle: Address,
    pub router: Address,
    pub pair: Address,
    pub pool: Address,
}
pub fn router_venue(e: &Env, _: &Address, tokens: &[Address]) -> (Address, Vec<Address>) {
    let router = e.register(RouterFixture, ());
    for t in tokens {
        StellarAssetClient::new(e, t).mint(&router, &(SEED_ASSETS * 1000));
    }
    (router, vec![e, Address::generate(e)])
}
impl Fixture {
    pub fn new(pool: bool, borrowing: bool) -> Self {
        let e = Env::default();
        e.cost_estimate().budget().reset_unlimited();
        Self::with_venue(e, pool, borrowing, router_venue)
    }
    /// Test code. The fixture of `new(true, true)` with the pool double replaced by the pinned Blend stack
    /// (`blend_stack`): the vault's `pool` is the pinned pool, with USDC and XLM as `pool_assets`, and the pool's oracle
    /// is the vault's `OracleFixture`, so `mark` moves the vault's marks, the pool's prices and the vault's health read
    /// together. No token is minted to the pool.
    pub fn blend() -> Self {
        let e = Env::default();
        e.cost_estimate().budget().reset_unlimited();
        Self::build(e, true, true, router_venue, None, true)
    }
    /// Test code. `Fixture::blend` around the swap venue `venue`, as `with_venue` takes it, on `e` as given (its
    /// budget is not reset here).
    pub fn blend_with_venue(
        e: Env,
        venue: impl FnOnce(&Env, &Address, &[Address]) -> (Address, Vec<Address>),
    ) -> Self {
        Self::build(e, true, true, venue, None, true)
    }
    /// The fixture of `new` around a vault registered from a WASM build instead of the native code.
    pub fn from_wasm(wasm: &[u8], pool: bool, borrowing: bool) -> Self {
        let e = Env::default();
        e.cost_estimate().budget().reset_unlimited();
        Self::build(e, pool, borrowing, router_venue, Some(wasm), false)
    }
    /// Builds the fixture around a swap venue. `venue` gets the admin and the four tokens and
    /// returns the aggregator and the pairs a hop may name; `pair` is the first of them.
    pub fn with_venue(
        e: Env,
        pool: bool,
        borrowing: bool,
        venue: impl FnOnce(&Env, &Address, &[Address]) -> (Address, Vec<Address>),
    ) -> Self {
        Self::build(e, pool, borrowing, venue, None, false)
    }
    fn build(
        e: Env,
        pool: bool,
        borrowing: bool,
        venue: impl FnOnce(&Env, &Address, &[Address]) -> (Address, Vec<Address>),
        wasm: Option<&[u8]>,
        blend: bool,
    ) -> Self {
        e.ledger().with_mut(|l| {
            l.timestamp = 1_000_000;
            l.sequence_number = 100;
            l.max_entry_ttl = 3_110_400;
            l.min_persistent_entry_ttl = 3_000_000;
        });
        e.mock_all_auths();
        let admin = Address::generate(&e);
        let user = Address::generate(&e);
        let executor = Address::generate(&e);
        let guardian = Address::generate(&e);
        let recipient = Address::generate(&e);
        let usdc = e
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        let xlm = e
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        let reserve = e
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        let risk = e
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        let oracle = e.register(OracleFixture, ());
        let (router, route_contracts) = venue(
            &e,
            &admin,
            &[usdc.clone(), xlm.clone(), reserve.clone(), risk.clone()],
        );
        let pair = route_contracts.get(0).unwrap();
        let (pool_addr, stack) = if blend {
            let (pool, stack) = blend_stack(&e, &usdc, &xlm, &oracle, &admin);
            (pool, Some(stack))
        } else {
            let pool = e.register(
                PoolFixture,
                (
                    vec![&e, usdc.clone(), xlm.clone(), risk.clone()],
                    oracle.clone(),
                ),
            );
            (pool, None)
        };
        let mut assets = std::vec![
            Asset {
                address: usdc.clone(),
                decimals: 7,
                kind: AssetKind::Settlement
            },
            Asset {
                address: xlm.clone(),
                decimals: 7,
                kind: AssetKind::Xlm
            },
            Asset {
                address: reserve.clone(),
                decimals: 7,
                kind: AssetKind::Reserve
            },
            Asset {
                address: risk.clone(),
                decimals: 7,
                kind: AssetKind::Risk
            }
        ];
        assets.sort_by(|a, b| a.address.cmp(&b.address));
        let assets = Vec::from_slice(&e, &assets);
        for a in assets.iter() {
            let t = StellarAssetClient::new(&e, &a.address);
            t.mint(&admin, &(SEED_ASSETS * 1000));
            t.mint(&user, &(SEED_ASSETS * 1000));
            if !blend {
                t.mint(&pool_addr, &(SEED_ASSETS * 1000));
            }
        }
        let config = Config {
            assets,
            usdc: usdc.clone(),
            oracle: oracle.clone(),
            router: router.clone(),
            route_contracts,
            aqua_pools: vec![&e],
            pool: if pool { Some(pool_addr.clone()) } else { None },
            pool_assets: if blend {
                vec![&e, usdc.clone(), xlm.clone()]
            } else if pool {
                vec![&e, usdc.clone(), xlm.clone(), risk.clone()]
            } else {
                vec![&e]
            },
            admin: admin.clone(),
            executor: executor.clone(),
            guardian: guardian.clone(),
            fees: Fees {
                management_bps: 100,
                performance_bps: 1000,
                recipient: recipient.clone(),
            },
            borrowing,
            max_price_age: 300,
            max_slippage_bps: 100,
            max_leg_bps: 2000,
            max_turnover_bps: 10000,
            max_loss_bps: 200,
            cooldown: 1,
            max_debt_bps: if borrowing { 5000 } else { 0 },
            min_health_bps: 12500,
            max_health_bps: 30_000,
        };
        let vault = match wasm {
            Some(w) => {
                // A WASM constructor runs below the host's create-contract call: its auths are not root auths.
                e.mock_all_auths_allowing_non_root_auth();
                e.register(w, (config, admin.clone()))
            }
            None => e.register(Vault, (config, admin.clone())),
        };
        e.mock_auths(&[]);
        Self {
            e,
            blend: stack,
            vault,
            admin,
            user,
            executor,
            guardian,
            recipient,
            usdc,
            xlm,
            reserve,
            risk,
            oracle,
            router,
            pair,
            pool: pool_addr,
        }
    }
    pub fn client(&self) -> VaultClient<'_> {
        VaultClient::new(&self.e, &self.vault)
    }
    pub fn auth(&self, who: &Address, function: &str, args: Vec<soroban_sdk::Val>) {
        self.e.mock_auths(&[MockAuth {
            address: who,
            invoke: &MockAuthInvoke {
                contract: &self.vault,
                fn_name: function,
                args,
                sub_invokes: &[],
            },
        }]);
    }
    /// What `e.auths()` holds after a call that `who`'s exact entry for `function(args)` authorized.
    pub fn authorized(
        &self,
        who: &Address,
        function: &str,
        args: Vec<soroban_sdk::Val>,
    ) -> std::vec::Vec<(Address, AuthorizedInvocation)> {
        std::vec![(
            who.clone(),
            AuthorizedInvocation {
                function: AuthorizedFunction::Contract((
                    self.vault.clone(),
                    Symbol::new(&self.e, function),
                    args,
                )),
                sub_invocations: std::vec![],
            },
        )]
    }
    pub fn deposit(&self, amount: i128) -> i128 {
        self.e.mock_all_auths();
        let s = self
            .client()
            .deposit(&amount, &self.user, &self.user, &self.user);
        self.e.mock_auths(&[]);
        s
    }
    pub fn donate(&self, asset: &Address, amount: i128) {
        self.e.mock_all_auths();
        StellarAssetClient::new(&self.e, asset).mint(&self.vault, &amount);
        self.e.mock_auths(&[]);
    }
    pub fn mark(&self, asset: &Address, price: i128, valid: bool) {
        self.e.as_contract(&self.oracle, || {
            self.e.storage().instance().set(
                asset,
                &Mark {
                    price,
                    // An invalid mark is stale.
                    timestamp: if valid {
                        self.e.ledger().timestamp()
                    } else {
                        0
                    },
                },
            )
        });
    }
    /// Test code: `OracleFixture::lastprice` answers `None` for `asset` from now on; `mark` is unchanged.
    pub fn no_lastprice(&self, asset: &Address) {
        self.e.as_contract(&self.oracle, || {
            self.e
                .storage()
                .instance()
                .set(&(symbol_short!("nolast"), asset.clone()), &true)
        });
    }
    pub fn advance(&self, seconds: u64, ledgers: u32) {
        self.e.ledger().with_mut(|l| {
            l.timestamp += seconds;
            l.sequence_number += ledgers;
        });
    }
    pub fn target(&self, yield_bps: u32) -> Target {
        let e = &self.e;
        let c = self.client();
        let assets = c.config().assets;
        let y = 9500 * yield_bps as i32 / 10000;
        let mut addresses = Vec::new(e);
        let mut weights = Vec::new(e);
        for a in assets.iter() {
            addresses.push_back(a.address);
            weights.push_back(match a.kind {
                AssetKind::Settlement => 250 + y,
                AssetKind::Xlm => 250,
                AssetKind::Reserve => 9500 - y,
                _ => 0,
            });
        }
        Target {
            network: e.ledger().network_id(),
            vault: self.vault.clone(),
            epoch: 1,
            expiry: e.ledger().timestamp() + 300,
            model: soroban_sdk::BytesN::from_array(e, &[1; 32]),
            dataset: soroban_sdk::BytesN::from_array(e, &[2; 32]),
            holdings: c.holdings_hash(),
            assets: addresses,
            weights,
            yield_bps,
            equity: c.total_assets(),
            supply: c.state().supply,
        }
    }
    pub fn swap(&self, input: &Address, output: &Address, amount: i128) -> Swap {
        Swap {
            token_in: input.clone(),
            token_out: output.clone(),
            amount,
            minimum: amount * 99 / 100,
            routes: vec![&self.e, self.route(amount, &[input, output])],
        }
    }
    // One route of Soroswap hops along `path`, each through the configured pair.
    pub fn route(&self, amount_in: i128, path: &[&Address]) -> Route {
        let mut hops = Vec::new(&self.e);
        for pair in path.windows(2) {
            hops.push_back(Hop::Soroswap(SoroswapHop {
                pair: self.pair.clone(),
                token_in: pair[0].clone(),
                token_out: pair[1].clone(),
            }));
        }
        Route { amount_in, hops }
    }
    pub fn plan(&self, actions: Vec<Action>, yield_bps: u32) -> Plan {
        let t = self.target(yield_bps);
        self.auth(
            &self.executor,
            "publish_target",
            (t.clone(),).into_val(&self.e),
        );
        let hash = self.client().publish_target(&t);
        Plan {
            target: hash,
            epoch: t.epoch,
            nonce: self.client().state().nonce,
            version: self.client().state().version,
            deadline: t.expiry,
            actions,
        }
    }
    /// Test code. `actions` as one plan of the executor through the vault's `execute`, with a target of a fresh epoch
    /// published first; each call with the executor's exact authorization. Then one ledger passes, for the cooldown, and
    /// no time.
    pub fn execute(&self, actions: Vec<Action>) {
        let s = self.client().state();
        let mut t = self.target(0);
        t.epoch = s.nonce + 1;
        self.auth(
            &self.executor,
            "publish_target",
            (t.clone(),).into_val(&self.e),
        );
        let hash = self.client().publish_target(&t);
        let plan = Plan {
            target: hash,
            epoch: t.epoch,
            nonce: s.nonce,
            version: s.version,
            deadline: t.expiry,
            actions,
        };
        self.auth(&self.executor, "execute", (plan.clone(),).into_val(&self.e));
        self.client().execute(&plan);
        self.advance(0, 1);
    }
    /// Test code, for `Fixture::blend`. Opens a position through `execute`: `collateral` USDC supplied as collateral and
    /// `debt` XLM borrowed and held, in legs of at most 1,900 tokens, then `swap` USDC into the Reserve asset (a plan
    /// must bring the book nearer the target). One plan: at most eight legs and 100% of equity in turnover.
    pub fn open(&self, collateral: i128, debt: i128, swap: i128) {
        let mut actions = Vec::new(&self.e);
        for (borrow, total) in [(false, collateral), (true, debt)] {
            let mut left = total;
            while left > 0 {
                let leg = left.min(1_900 * 10_000_000);
                actions.push_back(if borrow {
                    Action::Borrow(self.xlm.clone(), leg)
                } else {
                    Action::Collateral(self.usdc.clone(), leg)
                });
                left -= leg;
            }
        }
        if swap > 0 {
            actions.push_back(Action::Swap(self.swap(&self.usdc, &self.reserve, swap)));
        }
        self.execute(actions);
    }
    pub fn positions(&self, supply: i128, collateral: i128, debt: i128) {
        self.e.as_contract(&self.pool, || {
            let mut p = Positions {
                supply: map![&self.e],
                collateral: map![&self.e],
                liabilities: map![&self.e],
            };
            if supply > 0 {
                p.supply.set(0, supply);
            }
            if collateral > 0 {
                p.collateral.set(0, collateral);
            }
            if debt > 0 {
                p.liabilities.set(1, debt);
            }
            self.e.storage().persistent().set(&self.vault, &p);
        });
    }
}
