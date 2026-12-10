// Wire types from Blend v2 ba22b487; see docs/interfaces.md.
use soroban_sdk::{contractclient, contracttype, Address, Env, Map, Val, Vec};

#[contracttype]
#[derive(Clone, Debug)]
pub struct PoolConfig {
    pub oracle: Address,      // the contract address of the oracle
    pub min_collateral: i128, // the minimum amount of collateral required to open a liability position
    pub bstop_rate: u32, // the rate the backstop takes on accrued debt interest, expressed in 7 decimals
    pub status: u32,     // the status of the pool
    pub max_positions: u32, // the maximum number of effective positions a single user can hold, and the max assets an auction can contain
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct ReserveConfig {
    pub index: u32,       // the index of the reserve in the list
    pub decimals: u32,    // the decimals used in both the bToken and underlying contract
    pub c_factor: u32,    // the collateral factor for the reserve scaled expressed in 7 decimals
    pub l_factor: u32,    // the liability factor for the reserve scaled expressed in 7 decimals
    pub util: u32,        // the target utilization rate scaled expressed in 7 decimals
    pub max_util: u32,    // the maximum allowed utilization rate scaled expressed in 7 decimals
    pub r_base: u32, // the R0 value (base rate) in the interest rate formula scaled expressed in 7 decimals
    pub r_one: u32,  // the R1 value in the interest rate formula scaled expressed in 7 decimals
    pub r_two: u32,  // the R2 value in the interest rate formula scaled expressed in 7 decimals
    pub r_three: u32, // the R3 value in the interest rate formula scaled expressed in 7 decimals
    pub reactivity: u32, // the reactivity constant for the reserve scaled expressed in 7 decimals
    pub supply_cap: i128, // the total amount of underlying tokens that can be supplied to the reserve
    pub enabled: bool,    // the enabled flag of the reserve
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct ReserveData {
    pub d_rate: i128,   // the conversion rate from dToken to underlying with 12 decimals
    pub b_rate: i128,   // the conversion rate from bToken to underlying with 12 decimals
    pub ir_mod: i128,   // the interest rate curve modifier with 7 decimals
    pub b_supply: i128, // the total supply of b tokens, in the underlying token's decimals
    pub d_supply: i128, // the total supply of d tokens, in the underlying token's decimals
    pub backstop_credit: i128, // the amount of underlying tokens currently owed to the backstop
    pub last_time: u64, // the last block the data was updated
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct Reserve {
    pub asset: Address,
    pub config: ReserveConfig,
    pub data: ReserveData,
    pub scalar: i128,
}
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Positions {
    pub liabilities: Map<u32, i128>,
    pub collateral: Map<u32, i128>,
    pub supply: Map<u32, i128>,
}
#[contracttype]
#[derive(Clone, Debug)]
pub struct Request {
    pub request_type: u32,
    pub address: Address,
    pub amount: i128,
}
#[contractclient(name = "PoolClient")]
pub trait Pool {
    fn get_config(e: Env) -> PoolConfig;
    fn get_reserve_list(e: Env) -> Vec<Address>;
    fn get_reserve(e: Env, asset: Address) -> Reserve;
    fn get_positions(e: Env, address: Address) -> Positions;
    fn submit(
        e: Env,
        from: Address,
        spender: Address,
        to: Address,
        requests: Vec<Request>,
    ) -> Positions;
    fn claim(e: Env, from: Address, reserve_token_ids: Vec<u32>, to: Address) -> i128;
    /// Not decoded: only whether the call succeeds is read.
    fn get_auction(e: Env, auction_type: u32, user: Address) -> Val;
}

#[contracttype]
#[derive(Clone)]
pub enum OracleAsset {
    Stellar(Address),
    Other(soroban_sdk::Symbol),
}
#[contracttype]
#[derive(Clone)]
pub struct PriceData {
    pub price: i128,
    pub timestamp: u64,
}
#[contractclient(name = "HealthOracleClient")]
pub trait HealthOracle {
    fn lastprice(e: Env, asset: OracleAsset) -> Option<PriceData>;
}

/// The USDC collateral leg that `health` counts: the vault's b-tokens, the reserve, the pool oracle's price and the
/// leg's risk-weighted value.
struct Leg {
    b: i128,
    reserve: Reserve,
    price: i128,
    value: i128,
}

pub fn health(e: &Env) -> (i128, i128) {
    let (collateral, debt, _, _) = health_detail(e);
    (collateral, debt)
}

/// `health`, the pool's `min_collateral` and the USDC collateral leg, if the vault has one.
fn health_detail(e: &Env) -> (i128, i128, i128, Option<Leg>) {
    priced_health(e)
        .unwrap_or_else(|| soroban_sdk::panic_with_error!(e, crate::types::Error::Pricing))
}

/// `health_detail`, or `None` where the pool's oracle has no price for a reserve the vault holds, or one that is not
/// positive, is dated in the future or is older than the smaller of `max_price_age` and one day.
fn priced_health(e: &Env) -> Option<(i128, i128, i128, Option<Leg>)> {
    use crate::{
        math::{add, mul_div},
        storage,
        types::Error,
    };
    use soroban_sdk::panic_with_error;
    let c = storage::config(e);
    let Some(address) = c.pool else {
        return Some((0, 0, 0, None));
    };
    let pool = PoolClient::new(e, &address);
    let positions = pool.get_positions(&e.current_contract_address());
    if positions.liabilities.is_empty() {
        return Some((0, 0, 0, None));
    }
    if !c.borrowing {
        panic_with_error!(e, Error::BorrowingDisabled);
    }
    let config = pool.get_config();
    let oracle = HealthOracleClient::new(e, &config.oracle);
    let mut collateral = 0;
    let mut debt = 0;
    let mut leg = None;
    for a in c.pool_assets.iter() {
        let r = pool.get_reserve(&a);
        let b = positions.collateral.get(r.config.index).unwrap_or(0);
        let d = positions.liabilities.get(r.config.index).unwrap_or(0);
        if b == 0 && d == 0 {
            continue;
        }
        let p = oracle.lastprice(&OracleAsset::Stellar(a.clone()))?;
        let now = e.ledger().timestamp();
        if p.price <= 0 || p.timestamp > now || now - p.timestamp > c.max_price_age.min(86_400) {
            return None;
        }
        let b_amount = mul_div(e, b, r.data.b_rate, 1_000_000_000_000, false);
        let d_amount = mul_div(e, d, r.data.d_rate, 1_000_000_000_000, true);
        let effective_b = mul_div(
            e,
            b_amount,
            i128::from(r.config.c_factor),
            10_000_000,
            false,
        );
        let effective_d = mul_div(e, d_amount, 10_000_000, i128::from(r.config.l_factor), true);
        let value = mul_div(e, effective_b, p.price, r.scalar, false);
        collateral = add(e, collateral, value);
        debt = add(e, debt, mul_div(e, effective_d, p.price, r.scalar, true));
        if a == c.usdc && b > 0 {
            leg = Some(Leg {
                b,
                reserve: r,
                price: p.price,
                value,
            });
        }
    }
    Some((collateral, debt, config.min_collateral, leg))
}

/// What one request of type 3 can release from the vault's USDC collateral, `held` in underlying units, in this
/// ledger, and `ceil(b_rate / 10^12)`: what the burn of b-tokens rounded up can take from the collateral beyond the
/// amount released. With `debt` open the release also keeps health at `min_health_bps` and the pool's
/// `min_collateral`, and is `None` if health is already below `min_health_bps` or the pool's oracle cannot be used.
pub fn releasable(e: &Env, held: i128, debt: bool) -> Option<(i128, i128)> {
    use crate::{
        math::mul_div,
        storage,
        types::{BPS, PRICE_SCALE},
    };
    use soroban_sdk::token::TokenClient;
    let c = storage::config(e);
    let (reserve, max) = if debt {
        let (collateral, debt, min_collateral, leg) = priced_health(e)?;
        let floor = mul_div(e, debt, i128::from(c.min_health_bps), BPS, true);
        if collateral < floor {
            return None;
        }
        let Some(l) = leg else {
            return Some((0, 0));
        };
        // The leg's value may fall to `keep`. Inverts the three floors of the leg's value in `health`, then the
        // pool's burn of ceil(r x 10^12 / b_rate) b-tokens for a release of r (pool/src/pool/actions.rs:372).
        let keep = floor.max(min_collateral) - (collateral - l.value);
        let rate = l.reserve.data.b_rate;
        let max = if keep <= 0 {
            held
        } else if l.reserve.config.c_factor == 0 {
            0
        } else {
            let effective = mul_div(e, keep, l.reserve.scalar, l.price, true);
            let c_factor = i128::from(l.reserve.config.c_factor);
            let amount = mul_div(e, effective, 10_000_000, c_factor, true);
            let b = mul_div(e, amount, PRICE_SCALE, rate, true);
            if b >= l.b {
                0
            } else {
                mul_div(e, l.b - b, rate, PRICE_SCALE, false)
            }
        };
        (l.reserve, max)
    } else if held == 0 {
        return Some((0, 0));
    } else {
        (
            PoolClient::new(e, &c.pool.clone().unwrap()).get_reserve(&c.usdc),
            held,
        )
    };
    let rate = reserve.data.b_rate;
    let unit = mul_div(e, 1, rate, PRICE_SCALE, true);
    let mut cash = TokenClient::new(e, &c.usdc).balance(&c.pool.unwrap());
    let liabilities = mul_div(
        e,
        reserve.data.d_supply,
        reserve.data.d_rate,
        PRICE_SCALE,
        true,
    );
    if liabilities > 0 {
        // The pool refuses a release that leaves ceil(liabilities x 10^7 / supply) at 10^7
        // (pool/src/pool/actions.rs:379, reserve.rs:113-140): supply must stay at least
        // ceil(liabilities x 10^7 / 9,999,999), and the burn rounded up takes at most `unit` more supply than the
        // release.
        let supply = mul_div(e, reserve.data.b_supply, rate, PRICE_SCALE, false);
        cash = cash.min(supply - mul_div(e, liabilities, 10_000_000, 9_999_999, true) - unit);
    }
    Some((max.min(cash).max(0), unit))
}
