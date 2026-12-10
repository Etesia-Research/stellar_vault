// The pinned Soroswap Aggregator v3 ABI has eight parameters.
#![allow(clippy::too_many_arguments)]
use crate::{
    blend::{self, PoolClient, Request},
    fees,
    math::{add, mul_div, positive},
    pricing::{self, Prices},
    storage::{self, Key},
    types::*,
    Vault, VaultArgs, VaultClient,
};
use soroban_sdk::{
    auth::{ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    contractclient, contractimpl, panic_with_error, symbol_short, vec,
    xdr::ToXdr,
    Address, BytesN, Env, IntoVal, Map, Vec,
};

#[allow(dead_code)]
#[contractclient(name = "AggregatorClient")]
pub trait Aggregator {
    fn swap_exact_in(
        e: Env,
        user: Address,
        token_in: Address,
        amount_in: i128,
        token_out: Address,
        min_out: i128,
        routes: Vec<Route>,
        partner: Option<Partner>,
    ) -> i128;
}
#[inline(never)]
fn hash_target(e: &Env, target: &Target) -> BytesN<32> {
    e.crypto()
        .sha256(&(symbol_short!("target_v2"), target.clone()).to_xdr(e))
        .to_bytes()
}
#[inline(never)]
fn holdings_hash(e: &Env) -> BytesN<32> {
    let c = storage::config(e);
    let mut spot = Vec::new(e);
    for asset in c.assets.iter() {
        spot.push_back((asset.address.clone(), pricing::spot(e, &asset.address)));
    }
    let positions = c
        .pool
        .map(|p| PoolClient::new(e, &p).get_positions(&e.current_contract_address()));
    e.crypto().sha256(&(spot, positions).to_xdr(e)).to_bytes()
}

#[inline(never)]
pub(crate) fn mark_value(
    e: &Env,
    prices: &mut Prices,
    address: &Address,
    amount: i128,
    ceil: bool,
) -> i128 {
    if amount == 0 {
        return 0;
    }
    let a = pricing::asset(e, address);
    let p = pricing::price(e, prices, &a).unwrap_or_else(|err| panic_with_error!(e, err));
    pricing::value(e, amount, &a, p, ceil)
}
#[inline(never)]
fn validate_target(e: &Env, prices: &mut Prices, t: &Target) {
    let c = storage::config(e);
    if t.vault != e.current_contract_address()
        || t.network != e.ledger().network_id()
        || t.expiry < e.ledger().timestamp()
        || t.expiry > e.ledger().timestamp() + 86_400
        || t.assets.len() != c.assets.len()
        || t.weights.len() != c.assets.len()
        || t.yield_bps > 1_000
        || t.equity <= 0
        || mul_div(
            e,
            (t.equity - pricing::positive_equity(e, prices)).abs(),
            BPS,
            t.equity,
            true,
        ) > 100
        || t.supply <= 0
        || mul_div(
            e,
            (t.supply - fees::preview(e, t.equity).supply).abs(),
            BPS,
            t.supply,
            true,
        ) > 100
        || t.holdings != holdings_hash(e)
    {
        panic_with_error!(e, Error::Target);
    }
    let mut sum = 0i64;
    let mut settlement = 0i64;
    for (i, a) in c.assets.iter().enumerate() {
        let weight = t.weights.get(i as u32).unwrap();
        // Only XLM can be short, by at most the debt bound while it holds its 250 bps buffer.
        let (low, high) = match a.kind {
            AssetKind::Settlement => {
                settlement = i64::from(weight);
                (250, i32::MAX)
            }
            AssetKind::Xlm if c.borrowing => (250 - c.max_debt_bps as i32, 4_000),
            AssetKind::Xlm => (250, 4_000),
            AssetKind::Risk => (0, 4_000),
            AssetKind::Reserve => (0, i32::MAX),
            AssetKind::Reward => (0, 0),
        };
        if t.assets.get(i as u32).unwrap() != a.address || !(low..=high).contains(&weight) {
            panic_with_error!(e, Error::Target);
        }
        sum += i64::from(weight);
    }
    // The USDC weight covers its floor and the yield share, and may exceed them.
    if sum != 10_000 || settlement - 250 < residual(&c.assets, t) * i64::from(t.yield_bps) / 10_000
    {
        panic_with_error!(e, Error::Target);
    }
    if t.yield_bps > 0 && (c.pool.is_none() || !c.pool_assets.contains(c.usdc)) {
        panic_with_error!(e, Error::Target);
    }
}
/// The residual in bps: the Reserve weights plus the USDC weight, less its 250 bps floor.
pub(crate) fn residual(assets: &Vec<Asset>, t: &Target) -> i64 {
    let mut r = -250;
    for (i, a) in assets.iter().enumerate() {
        if matches!(a.kind, AssetKind::Reserve | AssetKind::Settlement) {
            r += i64::from(t.weights.get(i as u32).unwrap());
        }
    }
    r
}
#[inline(never)]
pub(crate) fn yield_limit(e: &Env, t: &Target, equity: i128) -> i128 {
    mul_div(
        e,
        equity,
        i128::from(residual(&storage::config(e).assets, t)) * i128::from(t.yield_bps),
        BPS * BPS,
        false,
    )
}
/// The desired value of weight `w`: its magnitude is rounded down, so a short rounds toward zero.
pub(crate) fn desired(e: &Env, equity: i128, w: i32) -> i128 {
    let value = mul_div(e, equity, i128::from(w.unsigned_abs()), BPS, false);
    if w < 0 {
        -value
    } else {
        value
    }
}
#[inline(never)]
fn distance(
    e: &Env,
    prices: &mut Prices,
    t: &Target,
    equity: i128,
    holdings: &Vec<Holding>,
) -> i128 {
    let mut sum = 0;
    for (i, h) in holdings.iter().enumerate() {
        let amount = add(e, add(e, h.spot, h.supply), h.collateral);
        let net = mark_value(e, prices, &h.asset, amount, false)
            - mark_value(e, prices, &h.asset, h.debt, true);
        let desired = desired(e, equity, t.weights.get(i as u32).unwrap());
        sum = add(e, sum, (net - desired).abs());
        if h.asset == storage::config(e).usdc {
            sum = add(e, sum, (h.supply - yield_limit(e, t, equity)).abs());
        }
    }
    sum
}

#[inline(never)]
fn swap(e: &Env, prices: &mut Prices, s: &Swap) -> i128 {
    let c = storage::config(e);
    positive(e, s.amount);
    positive(e, s.minimum);
    if s.token_in == s.token_out || s.routes.is_empty() || s.routes.len() > 15 {
        panic_with_error!(e, Error::Invalid);
    }
    pricing::asset(e, &s.token_in);
    if pricing::asset(e, &s.token_out).kind == AssetKind::Reward {
        panic_with_error!(e, Error::Invalid);
    }
    // Price-free route checks. Continuity and route sums are left to v3.
    let mut intermediate = Map::new(e);
    for route in s.routes.iter() {
        if route.hops.is_empty() || route.hops.len() > 4 {
            panic_with_error!(e, Error::Invalid);
        }
        let mut seen = Vec::new(e);
        for (i, hop) in route.hops.iter().enumerate() {
            // A hop's input and outputs, once each pool it names is found listed. An Aqua hop
            // names its pools by token set and pool hash, one step each.
            let mut named = Vec::new(e);
            let (token_in, outputs) = match hop {
                Hop::Soroswap(SoroswapHop {
                    pair: pool,
                    token_in,
                    token_out,
                })
                | Hop::Sushi(SushiHop {
                    pool,
                    token_in,
                    token_out,
                    ..
                })
                | Hop::Comet(CometHop {
                    pool,
                    token_in,
                    token_out,
                }) => {
                    if !c.route_contracts.contains(pool) {
                        panic_with_error!(e, Error::Unauthorized);
                    }
                    (token_in, vec![e, token_out])
                }
                Hop::Aqua(h) => {
                    if h.steps.is_empty() || h.steps.len() > 4 {
                        panic_with_error!(e, Error::Invalid);
                    }
                    let mut outputs = Vec::new(e);
                    for (tokens, hash, token_out) in h.steps.iter() {
                        if !c.aqua_pools.contains((tokens.clone(), hash)) {
                            panic_with_error!(e, Error::Unauthorized);
                        }
                        // Every token of a step's pool is one the route names.
                        named.append(&tokens);
                        outputs.push_back(token_out);
                    }
                    (h.token_in, outputs)
                }
                Hop::Phoenix(_) => panic_with_error!(e, Error::Unauthorized),
            };
            for a in outputs.iter().chain(named.iter()).chain([token_in.clone()]) {
                pricing::asset(e, &a);
                if a != s.token_in && a != s.token_out {
                    intermediate.set(a, 0i128);
                }
            }
            // The route's path is the first input followed by every hop output.
            if i == 0 {
                seen.push_back(token_in);
            }
            for a in outputs.iter() {
                if seen.contains(a.clone()) {
                    panic_with_error!(e, Error::Invalid);
                }
                seen.push_back(a);
            }
        }
    }
    let value = mark_value(e, prices, &s.token_in, s.amount, true);
    if mark_value(e, prices, &s.token_out, s.minimum, false)
        < mul_div(e, value, BPS - i128::from(c.max_slippage_bps), BPS, true)
    {
        panic_with_error!(e, Error::Slippage);
    }
    let mut intermediate_before = Map::new(e);
    for (asset, _) in intermediate.iter() {
        intermediate_before.set(asset.clone(), pricing::spot(e, &asset));
    }
    let before_in = pricing::spot(e, &s.token_in);
    let before_out = pricing::spot(e, &s.token_out);
    let this = e.current_contract_address();
    // The only authorization granted: v3 pulls exactly `amount` of the input.
    e.authorize_as_current_contract(vec![
        e,
        InvokerContractAuthEntry::Contract(SubContractInvocation {
            context: ContractContext {
                contract: s.token_in.clone(),
                fn_name: symbol_short!("transfer"),
                args: (&this, &c.router, s.amount).into_val(e),
            },
            sub_invocations: vec![e],
        }),
    ]);
    AggregatorClient::new(e, &c.router).swap_exact_in(
        &this,
        &s.token_in,
        &s.amount,
        &s.token_out,
        &s.minimum,
        &s.routes,
        &None,
    );
    for (asset, before) in intermediate_before.iter() {
        if pricing::spot(e, &asset) != before {
            panic_with_error!(e, Error::Slippage);
        }
    }
    let received = pricing::spot(e, &s.token_out) - before_out;
    if before_in - pricing::spot(e, &s.token_in) != s.amount || received < s.minimum {
        panic_with_error!(e, Error::Slippage);
    }
    value
}
/// One pool request. In a withdraw (`exit`), a refusal by the pool, for any reason, is `Liquidity` (S10).
#[inline(never)]
pub(crate) fn pool_action(e: &Env, kind: u32, asset: &Address, amount: i128, exit: bool) {
    let c = storage::config(e);
    positive(e, amount);
    if !c.pool_assets.contains(asset.clone()) {
        panic_with_error!(e, Error::Invalid);
    }
    if !c.borrowing && (2..=4).contains(&kind) {
        panic_with_error!(e, Error::BorrowingDisabled);
    }
    // Supply and Collateral name USDC; Borrow names XLM. A reducing leg may name any pool asset, so that a position
    // left by schema 1, which accepted any pool asset, can still be reduced.
    if (matches!(kind, 0 | 2) && *asset != c.usdc)
        || (kind == 4 && pricing::asset(e, asset).kind != AssetKind::Xlm)
    {
        panic_with_error!(e, Error::Invalid);
    }
    let pool = c
        .pool
        .unwrap_or_else(|| panic_with_error!(e, Error::Invalid));
    let this = e.current_contract_address();
    let before = pricing::spot(e, asset);
    let before_positions = PoolClient::new(e, &pool).get_positions(&this);
    let reserve = PoolClient::new(e, &pool).get_reserve(asset);
    let mut expected = before_positions.clone();
    let map = match kind {
        0 | 1 => &mut expected.supply,
        2 | 3 => &mut expected.collateral,
        _ => &mut expected.liabilities,
    };
    let index = reserve.config.index;
    let old = map.get(index).unwrap_or(0);
    let rate = if kind >= 4 {
        reserve.data.d_rate
    } else {
        reserve.data.b_rate
    };
    // Bound the request itself: Blend transfers the requested repayment before refunding excess.
    let amount = if kind == 5 {
        amount.min(mul_div(e, old, rate, PRICE_SCALE, true))
    } else {
        amount
    };
    positive(e, amount);
    let tokens = mul_div(e, amount, PRICE_SCALE, rate, matches!(kind, 1 | 3 | 4));
    let reducing = matches!(kind, 1 | 3 | 5);
    let next = if reducing {
        old - tokens.min(old)
    } else {
        add(e, old, tokens)
    };
    if next == old {
        panic_with_error!(e, Error::Invalid);
    }
    if next == 0 {
        map.remove(index);
    } else {
        map.set(index, next);
    }
    let transferred = if matches!(kind, 1 | 3) && tokens > old {
        mul_div(e, old, rate, PRICE_SCALE, false)
    } else {
        amount
    };
    // An open liquidation auction on the vault fails every submit; request 9 in the Repay's submit deletes it (10.3).
    // The pool's read of an absent auction traps (pool/src/storage.rs:607-616), which a `try_` call returns. Made
    // before the authorization below, which holds for the next call only.
    let auction = kind == 5 && PoolClient::new(e, &pool).try_get_auction(&0, &this).is_ok();
    if kind == 0 || kind == 2 || kind == 5 {
        let transfer = amount;
        e.authorize_as_current_contract(vec![
            e,
            InvokerContractAuthEntry::Contract(SubContractInvocation {
                context: ContractContext {
                    contract: asset.clone(),
                    fn_name: symbol_short!("transfer"),
                    args: (&this, &pool, transfer).into_val(e),
                },
                sub_invocations: vec![e],
            }),
        ]);
    }
    let mut requests = vec![e];
    if auction {
        requests.push_back(Request {
            request_type: 9,
            address: asset.clone(),
            amount: 0,
        });
    }
    requests.push_back(Request {
        request_type: kind,
        address: asset.clone(),
        amount,
    });
    let result = if exit {
        match PoolClient::new(e, &pool).try_submit(&this, &this, &this, &requests) {
            Ok(Ok(p)) => p,
            _ => panic_with_error!(e, Error::Liquidity),
        }
    } else {
        PoolClient::new(e, &pool).submit(&this, &this, &this, &requests)
    };
    let after = pricing::spot(e, asset);
    let delta = if matches!(kind, 0 | 2 | 5) {
        before - after
    } else {
        after - before
    };
    if delta != transferred
        || result != expected
        || PoolClient::new(e, &pool).get_positions(&this) != expected
    {
        panic_with_error!(e, Error::Invalid);
    }
    if auction {
        #[allow(deprecated)]
        e.events().publish(
            (symbol_short!("position"), 1u32),
            (
                9u32,
                asset.clone(),
                0i128,
                before_positions.clone(),
                result.clone(),
            ),
        );
    }
    #[allow(deprecated)]
    e.events().publish(
        (symbol_short!("position"), 1u32),
        (kind, asset.clone(), amount, before_positions, result),
    );
}
#[inline(never)]
fn limits(e: &Env, before: i128, after: i128, turnover: i128, counted: bool) {
    let c = storage::config(e);
    let mut s = storage::state(e);
    if e.ledger().sequence() - s.window_ledger >= 17_280 {
        s.window_ledger = e.ledger().sequence();
        s.window_equity = before;
        s.turnover = 0;
        s.loss = 0;
    }
    if counted {
        s.turnover = add(e, s.turnover, turnover);
        s.loss = add(e, s.loss, (before - after).max(0));
        let base = s.window_equity.min(before);
        if s.turnover > mul_div(e, base, i128::from(c.max_turnover_bps), BPS, false)
            || s.loss > mul_div(e, base, i128::from(c.max_loss_bps), BPS, false)
        {
            panic_with_error!(e, Error::Limit);
        }
    }
    s.last_execution = e.ledger().sequence();
    s.nonce = s
        .nonce
        .checked_add(1)
        .unwrap_or_else(|| panic_with_error!(e, Error::Overflow));
    storage::save(e, &s);
}
#[inline(never)]
fn run(
    e: &Env,
    prices: &mut Prices,
    actions: &Vec<Action>,
    recovery: bool,
    before: i128,
) -> (i128, Map<Address, i128>) {
    let c = storage::config(e);
    if actions.is_empty() || actions.len() > 8 {
        panic_with_error!(e, Error::Limit);
    }
    let mut turnover = 0;
    let mut purchases = Map::new(e);
    for action in actions.iter() {
        let value = match action {
            Action::Swap(s) => {
                let repayment = if recovery && s.token_out != c.usdc {
                    let h = pricing::holdings(e)
                        .iter()
                        .find(|h| h.asset == s.token_out)
                        .unwrap_or_else(|| panic_with_error!(e, Error::Invalid));
                    if h.debt == 0 {
                        panic_with_error!(e, Error::Invalid);
                    }
                    Some((h.spot, (h.debt - h.spot).max(0)))
                } else {
                    None
                };
                let value = swap(e, prices, &s);
                if let Some((spot, shortfall)) = repayment {
                    let received = pricing::spot(e, &s.token_out) - spot;
                    let tolerance =
                        mul_div(e, shortfall, i128::from(c.max_slippage_bps), BPS, false);
                    if received > add(e, shortfall, tolerance) {
                        panic_with_error!(e, Error::Limit);
                    }
                    let bought = purchases.get(s.token_out.clone()).unwrap_or(0);
                    purchases.set(s.token_out.clone(), add(e, bought, received));
                }
                value
            }
            other => {
                let (kind, asset, amount) = match other {
                    Action::Supply(a, n) => (0, a, n),
                    Action::Withdraw(a, n) => (1, a, n),
                    Action::Collateral(a, n) => (2, a, n),
                    Action::Release(a, n) => (3, a, n),
                    Action::Borrow(a, n) => (4, a, n),
                    Action::Repay(a, n) => (5, a, n),
                    _ => unreachable!(),
                };
                if recovery && (kind == 0 || kind == 2 || kind == 4) {
                    panic_with_error!(e, Error::Paused);
                }
                let value = mark_value(e, prices, &asset, amount, true);
                pool_action(e, kind, &asset, amount, false);
                value
            }
        };
        if value > mul_div(e, before, i128::from(c.max_leg_bps), BPS, false) {
            panic_with_error!(e, Error::Limit);
        }
        turnover = add(e, turnover, value);
    }
    (turnover, purchases)
}
#[inline(never)]
fn check_positions(
    e: &Env,
    prices: &mut Prices,
    equity: i128,
    t: &Target,
    holdings: &Vec<Holding>,
    supplies: bool,
    withdraw_only: bool,
    collateralizes: bool,
) {
    let c = storage::config(e);
    let mut debt = 0;
    for h in holdings.iter() {
        let a = pricing::asset(e, &h.asset);
        let gross = mark_value(
            e,
            prices,
            &h.asset,
            add(e, add(e, h.spot, h.supply), h.collateral),
            false,
        );
        debt = add(e, debt, mark_value(e, prices, &h.asset, h.debt, true));
        if matches!(a.kind, AssetKind::Risk | AssetKind::Xlm)
            && gross > mul_div(e, equity, 4_000, BPS, false)
        {
            panic_with_error!(e, Error::Limit);
        }
        if h.supply > 0 && h.asset != c.usdc {
            panic_with_error!(e, Error::Limit);
        }
        if h.supply > 0 && h.asset == c.usdc {
            // No execute that supplies may leave the supply above the yield limit. One that does not may leave it
            // above a limit its fills, the marks or flows lowered, by at most the slippage share of the limit, unless
            // it only withdraws (D2: block new supply above the cap, prioritize withdrawals).
            let limit = yield_limit(e, t, equity);
            let over = h.supply - limit;
            if over > 0
                && (supplies
                    || (over > mul_div(e, limit, i128::from(c.max_slippage_bps), BPS, false)
                        && !withdraw_only))
            {
                panic_with_error!(e, Error::Limit);
            }
        }
    }
    if debt > mul_div(e, equity, i128::from(c.max_debt_bps), BPS, false) {
        panic_with_error!(e, Error::Limit);
    }
    // Health is at least the floor while there is debt. A plan that posts collateral must leave debt and health
    // at most the ceiling.
    let (collateral, pool_debt) = blend::health(e);
    if pool_debt > 0 {
        let health = mul_div(e, collateral, BPS, pool_debt, false);
        if health < i128::from(c.min_health_bps)
            || (collateralizes && health > i128::from(c.max_health_bps))
        {
            panic_with_error!(e, Error::Limit);
        }
    } else if collateralizes {
        panic_with_error!(e, Error::Limit);
    }
}

// While limits remain breached, recovery must reduce debt and leverage without worsening
// the pool's risk-weighted health. Compare ratios with checked wide arithmetic.
#[inline(never)]
fn check_recovery(
    e: &Env,
    prices: &mut Prices,
    before: i128,
    after: i128,
    old: &Vec<Holding>,
    new: &Vec<Holding>,
    old_health: (i128, i128),
) {
    let c = storage::config(e);
    let mut old_debt = 0;
    let mut new_debt = 0;
    for (previous, h) in old.iter().zip(new.iter()) {
        old_debt = add(
            e,
            old_debt,
            mark_value(e, prices, &previous.asset, previous.debt, true),
        );
        new_debt = add(e, new_debt, mark_value(e, prices, &h.asset, h.debt, true));
    }
    let (collateral, debt) = blend::health(e);
    let outside_limits = new_debt > mul_div(e, after, i128::from(c.max_debt_bps), BPS, false)
        || collateral < mul_div(e, debt, i128::from(c.min_health_bps), BPS, true);
    if outside_limits
        && (new_debt >= old_debt
            || new_debt >= mul_div(e, old_debt, after, before, true)
            || old_health.1 == 0
            || collateral < mul_div(e, old_health.0, debt, old_health.1, true))
    {
        panic_with_error!(e, Error::Limit);
    }
}

#[contractimpl]
impl Vault {
    pub fn holdings_hash(e: Env) -> BytesN<32> {
        storage::ready(&e);
        holdings_hash(&e)
    }
    pub fn target_hash(e: Env, target: Target) -> BytesN<32> {
        storage::ready(&e);
        hash_target(&e, &target)
    }
    pub fn target(e: Env) -> Target {
        storage::ready(&e);
        storage::target(&e)
    }
    pub fn publish_target(e: Env, target: Target) -> BytesN<32> {
        storage::enter(&e);
        storage::config(&e).executor.require_auth();
        if storage::state(&e).paused {
            panic_with_error!(&e, Error::Paused);
        }
        validate_target(&e, &mut Prices::new(&e), &target);
        let old: Option<Target> = e.storage().instance().get(&Key::Target);
        if old.map(|t| t.epoch >= target.epoch).unwrap_or(false) {
            panic_with_error!(&e, Error::Replay);
        }
        let hash = hash_target(&e, &target);
        e.storage().instance().set(&Key::Target, &target);
        #[allow(deprecated)]
        e.events()
            .publish((symbol_short!("target"), 2u32), (hash.clone(), target));
        storage::leave(&e);
        hash
    }
    pub fn execute(e: Env, plan: Plan) {
        storage::enter(&e);
        let c = storage::config(&e);
        c.executor.require_auth();
        let mut prices = Prices::new(&e);
        let old = pricing::holdings(&e);
        let before = pricing::equity_of(&e, &mut prices, &old)
            .unwrap_or_else(|err| panic_with_error!(&e, err));
        positive(&e, before);
        let s = fees::settle(&e, Some(before), false);
        let target = storage::target(&e);
        if s.paused {
            panic_with_error!(&e, Error::Paused);
        }
        if plan.nonce != s.nonce || plan.version != s.version {
            panic_with_error!(&e, Error::Replay);
        }
        if plan.deadline < e.ledger().timestamp() || target.expiry < e.ledger().timestamp() {
            panic_with_error!(&e, Error::Expired);
        }
        if plan.epoch != target.epoch
            || plan.target != hash_target(&e, &target)
            || mul_div(
                &e,
                (target.supply - s.supply).abs(),
                BPS,
                target.supply,
                true,
            ) > 100
            || mul_div(&e, (before - target.equity).abs(), BPS, target.equity, true) > 100
        {
            panic_with_error!(&e, Error::Target);
        }
        if e.ledger().sequence()
            < s.last_execution
                .checked_add(c.cooldown)
                .unwrap_or_else(|| panic_with_error!(&e, Error::Limit))
        {
            panic_with_error!(&e, Error::Limit);
        }
        let old_distance = distance(&e, &mut prices, &target, before, &old);
        let (turnover, _) = run(&e, &mut prices, &plan.actions, false, before);
        let new = pricing::holdings(&e);
        let after = pricing::equity_of(&e, &mut prices, &new)
            .unwrap_or_else(|err| panic_with_error!(&e, err));
        positive(&e, after);
        if distance(&e, &mut prices, &target, after, &new) >= old_distance {
            panic_with_error!(&e, Error::Target);
        }
        for (i, h) in new.iter().enumerate() {
            let a = c.assets.get(i as u32).unwrap();
            if matches!(a.kind, AssetKind::Settlement | AssetKind::Xlm) {
                let old_spot = mark_value(
                    &e,
                    &mut prices,
                    &h.asset,
                    old.get(i as u32).unwrap().spot,
                    false,
                );
                let new_spot = mark_value(&e, &mut prices, &h.asset, h.spot, false);
                if new_spot < old_spot.min(mul_div(&e, after, 250, BPS, false)) {
                    panic_with_error!(&e, Error::Limit);
                }
            }
        }
        let supplies = plan.actions.iter().any(|a| matches!(a, Action::Supply(..)));
        let withdraw_only = plan
            .actions
            .iter()
            .all(|a| matches!(a, Action::Withdraw(..)));
        let collateralizes = plan
            .actions
            .iter()
            .any(|a| matches!(a, Action::Collateral(..)));
        check_positions(
            &e,
            &mut prices,
            after,
            &target,
            &new,
            supplies,
            withdraw_only,
            collateralizes,
        );
        limits(&e, before, after, turnover, true);
        #[allow(deprecated)]
        e.events().publish(
            (symbol_short!("plan"), 1u32),
            (plan.nonce, plan.target, before, after, turnover),
        );
        storage::leave(&e);
    }
    pub fn unwind(e: Env, actions: Vec<Action>, nonce: u64, deadline: u64) {
        storage::enter(&e);
        storage::config(&e).executor.require_auth();
        if storage::state(&e).nonce != nonce {
            panic_with_error!(&e, Error::Replay);
        }
        if deadline < e.ledger().timestamp() {
            panic_with_error!(&e, Error::Expired);
        }
        let mut prices = Prices::new(&e);
        let old = pricing::holdings(&e);
        let before = pricing::equity_of(&e, &mut prices, &old)
            .unwrap_or_else(|err| panic_with_error!(&e, err));
        positive(&e, before);
        fees::settle(&e, Some(before), false);
        let cash = pricing::spot(&e, &storage::config(&e).usdc);
        let old_health = blend::health(&e);
        let (turnover, purchases) = run(&e, &mut prices, &actions, true, before);
        let new = pricing::holdings(&e);
        let after = pricing::equity_of(&e, &mut prices, &new)
            .unwrap_or_else(|err| panic_with_error!(&e, err));
        positive(&e, after);
        let mut reduced = pricing::spot(&e, &storage::config(&e).usdc) > cash;
        let slippage = i128::from(storage::config(&e).max_slippage_bps);
        for (i, h) in new.iter().enumerate() {
            let previous = old.get(i as u32).unwrap();
            if h.debt > previous.debt
                || h.collateral > previous.collateral
                || h.supply > previous.supply
            {
                panic_with_error!(&e, Error::Limit);
            }
            let bought = purchases.get(h.asset.clone()).unwrap_or(0);
            let repaid = previous.debt - h.debt;
            // Blend's accrued underlying debt can round by one atom on repayment.
            if bought > 0
                && (repaid == 0 || bought > repaid + mul_div(&e, repaid, slippage, BPS, false) + 1)
            {
                panic_with_error!(&e, Error::Limit);
            }
            reduced |= h.debt < previous.debt || h.supply < previous.supply;
        }
        if !reduced {
            panic_with_error!(&e, Error::Limit);
        }
        check_recovery(&e, &mut prices, before, after, &old, &new, old_health);
        // Only Repay, Release and buy-back legs: outside the window's turnover and loss (10.2).
        let usdc = storage::config(&e).usdc;
        let counted = actions.iter().any(|a| match a {
            Action::Swap(s) => s.token_out == usdc,
            a => !matches!(a, Action::Repay(..) | Action::Release(..)),
        });
        limits(&e, before, after, turnover, counted);
        #[allow(deprecated)]
        e.events()
            .publish((symbol_short!("unwind"), 1u32), (nonce, before, after));
        storage::leave(&e);
    }
    pub fn recover_supply(e: Env, asset: Address, amount: i128) {
        storage::enter(&e);
        storage::config(&e).executor.require_auth();
        // Exact underlying recovery needs no market price and grants no trading authority.
        let before = pricing::holdings(&e);
        pool_action(&e, 1, &asset, amount, false);
        let after = pricing::holdings(&e);
        let i = before.iter().position(|h| h.asset == asset).unwrap() as u32;
        let b = before.get(i).unwrap();
        let a = after.get(i).unwrap();
        if a.spot <= b.spot
            || a.supply >= b.supply
            || a.spot + a.supply + 1 < b.spot + b.supply
            || a.debt != b.debt
            || a.collateral != b.collateral
        {
            panic_with_error!(&e, Error::Limit);
        }
        storage::leave(&e);
    }
    pub fn repay(e: Env, asset: Address, amount: i128) {
        storage::enter(&e);
        storage::config(&e).executor.require_auth();
        let before = pricing::holdings(&e);
        pool_action(&e, 5, &asset, amount, false);
        let after = pricing::holdings(&e);
        let i = before.iter().position(|h| h.asset == asset).unwrap() as u32;
        let b = before.get(i).unwrap();
        let a = after.get(i).unwrap();
        if a.debt >= b.debt || b.spot - a.spot > b.debt - a.debt + 1 || a.collateral != b.collateral
        {
            panic_with_error!(&e, Error::Limit);
        }
        storage::leave(&e);
    }
    pub fn claim_rewards(e: Env) -> i128 {
        storage::enter(&e);
        storage::config(&e).executor.require_auth();
        let c = storage::config(&e);
        let reward = c
            .assets
            .iter()
            .find(|a| a.kind == AssetKind::Reward)
            .unwrap_or_else(|| panic_with_error!(&e, Error::Rewards));
        let pool = PoolClient::new(
            &e,
            &c.pool
                .unwrap_or_else(|| panic_with_error!(&e, Error::Invalid)),
        );
        let before = pricing::spot(&e, &reward.address);
        let mut ids = Vec::new(&e);
        for a in c.pool_assets.iter() {
            let i = pool.get_reserve(&a).config.index;
            ids.push_back(i * 2);
            ids.push_back(i * 2 + 1);
        }
        let amount = pool.claim(
            &e.current_contract_address(),
            &ids,
            &e.current_contract_address(),
        );
        if amount < 0 || pricing::spot(&e, &reward.address) - before != amount {
            panic_with_error!(&e, Error::Rewards);
        }
        #[allow(deprecated)]
        e.events()
            .publish((symbol_short!("rewards"), 1u32), (reward.address, amount));
        storage::leave(&e);
        amount
    }
}
