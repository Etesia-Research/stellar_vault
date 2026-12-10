//! D7-08 on the pinned Blend pool (design-stage-2.md 2.4): the vault's exits while short, with the position opened
//! through the vault's own `execute` and the pool, backstop, factory and Comet of `fixtures/wasm/` (`Fixture::blend`).
//! Blend facts cite `blend-contracts-v2` at `c19abee5`, the source of the pinned pool `a41fc53d`.
//!
//! The pool accrues interest when time passes (pool/src/pool/reserve.rs:35-79). Every `max_withdraw` below is read in
//! the ledger state of the withdraw that follows it: no time passes between the two.
extern crate std;
use crate::{
    blend::{HealthOracleClient, OracleAsset, PoolClient, Positions},
    testutils::{invoked, pinned, Fixture, BLEND_MIN_COLLATERAL},
    types::*,
    unwind_tests::{execute, execute_at, executor, unwind},
};
use soroban_sdk::{
    symbol_short,
    testutils::{ContractEvents, Events},
    token::TokenClient,
    vec,
    xdr::{ContractEventBody, ScVal},
    IntoVal, TryFromVal, Val,
};

/// One whole token, seven decimals.
const U: i128 = 10_000_000;
/// The pool's refusals, pool/src/errors.rs:27-54.
const INVALID_UTIL_RATE: u32 = 1207;

fn ceil_div(a: i128, b: i128) -> i128 {
    (a + b - 1).div_euclid(b)
}
/// The vault on the pinned pool with 9,000 USDC of the user's deposited (equity 10,000 USDC, the seed included) and a
/// position opened through `execute` (`Fixture::open`): `collateral` USDC, `debt` XLM held, `swap` USDC into the
/// Reserve asset. Marks and pool prices are all 1.
fn short(collateral: i128, debt: i128, swap: i128) -> Fixture {
    thinned(collateral, debt, debt, swap)
}
/// The state of `short(collateral, debt, swap)` where that open is refused because a plan that posts collateral must
/// leave debt, and health at most `max_health_bps` (`check_positions`): opened through `execute` with `opened` XLM
/// borrowed and held, inside the ceiling, then thinned to `debt` (zero included) by the executor's `repay` of
/// `opened - debt` from the XLM held, with its exact authorization. No time passes, so the pool's rates stay 10^12 and
/// the state left is the one `short` describes: `collateral` USDC, `debt` XLM of debt and as much XLM held.
fn thinned(collateral: i128, opened: i128, debt: i128, swap: i128) -> Fixture {
    let f = Fixture::blend();
    f.deposit(SEED_ASSETS * 9);
    assert_eq!(f.client().total_assets(), 10_000 * U);
    f.open(collateral, opened, swap);
    if opened > debt {
        let args: soroban_sdk::Vec<Val> = (f.xlm.clone(), opened - debt).into_val(&f.e);
        f.auth(&f.executor, "repay", args.clone());
        f.client().repay(&f.xlm, &(opened - debt));
        assert_eq!(f.e.auths(), f.authorized(&f.executor, "repay", args));
    }
    // The pool's position is what the plan asked for (b_rate and d_rate are still 10^12: no time has passed).
    let p = pool(&f).get_positions(&f.vault);
    assert_eq!(p.collateral.get(1).unwrap_or(0), collateral);
    assert_eq!(p.liabilities.get(0).unwrap_or(0), debt);
    assert!(p.supply.is_empty());
    let xlm = f
        .client()
        .holdings()
        .iter()
        .find(|h| h.asset == f.xlm)
        .unwrap();
    assert_eq!((xlm.spot, xlm.debt), (debt, debt));
    assert_eq!(f.client().total_assets(), 10_000 * U);
    f
}
fn pool(f: &Fixture) -> PoolClient<'_> {
    PoolClient::new(&f.e, &f.pool)
}
fn usdc(f: &Fixture, id: &soroban_sdk::Address) -> i128 {
    TokenClient::new(&f.e, &f.usdc).balance(id)
}
/// The third account's pool request, its authorization mocked (set-up, not under test).
fn lender(f: &Fixture, kind: u32, asset: &soroban_sdk::Address, amount: i128) -> Result<(), u32> {
    let lender = &f.blend.as_ref().unwrap().lender;
    f.e.mock_all_auths();
    let r = pinned::pool::Client::new(&f.e, &f.pool).try_submit(
        lender,
        lender,
        lender,
        &vec![
            &f.e,
            pinned::pool::Request {
                request_type: kind,
                address: asset.clone(),
                amount,
            },
        ],
    );
    f.e.mock_auths(&[]);
    match r {
        Ok(_) => Ok(()),
        Err(Ok(err)) => Err(err.get_code()),
        Err(Err(_)) => Err(u32::MAX),
    }
}
/// The third account borrows the USDC reserve up to its `max_util` (pool/src/pool/actions.rs:398-407,
/// reserve.rs:126-130): one unit more is refused with `InvalidUtilRate`. Returns the amount borrowed.
fn borrow_to_the_limit(f: &Fixture) -> i128 {
    let r = pool(f).get_reserve(&f.usdc);
    let supply = r.data.b_supply * r.data.b_rate / PRICE_SCALE;
    let liabilities = ceil_div(r.data.d_supply * r.data.d_rate, PRICE_SCALE);
    let amount = supply * i128::from(r.config.max_util) / 10_000_000 - liabilities;
    assert_eq!(lender(f, 4, &f.usdc, amount + 1), Err(INVALID_UTIL_RATE));
    assert_eq!(lender(f, 4, &f.usdc, amount), Ok(()));
    amount
}

/// Every limit of design 2.3, computed here from the pool's raw state and Blend's own arithmetic, not from the vault's
/// code: payout limits (`claim`, `debt_bound`) in USDC, release limits (`collateral`, `health`, `cash`, `minimum`) in
/// USDC of collateral released.
#[derive(Debug)]
struct Limits {
    claim: i128,
    spot: i128,
    /// Limit 1: equity - ceil(debt x 10,000 / max_debt_bps) - unit, on the whole payout.
    debt_bound: i128,
    /// Limit 0: the USDC collateral held, in underlying.
    collateral: i128,
    /// Limit 2: the largest release after which the vault's health is at least `min_health_bps`.
    health: i128,
    /// Limit 3, the rule of 2.3: min(pool balance, supply - ceil(liabilities x 10^7 / 9,999,999) - unit).
    cash: i128,
    /// The largest release the pool's utilisation rule really takes (reserve.rs:113-140 after the burn of
    /// actions.rs:372): what one unit above the rule does.
    cash_exact: i128,
    /// Limit 4: the largest release after which risk-weighted collateral is at least the pool's `min_collateral`.
    minimum: i128,
    unit: i128,
    debt: bool,
}
impl Limits {
    fn max(&self) -> i128 {
        let release = self.collateral.min(self.cash).min(if self.debt {
            self.health.min(self.minimum)
        } else {
            i128::MAX
        });
        let mut max = self.claim.min(self.spot + release);
        if self.debt {
            max = max.min(self.debt_bound);
        }
        max.max(0)
    }
    /// The payout each limit allows, by name.
    fn payouts(&self) -> std::vec::Vec<(&'static str, i128)> {
        let mut out = std::vec![
            ("claim", self.claim),
            ("collateral", self.spot + self.collateral),
            ("cash", self.spot + self.cash),
        ];
        if self.debt {
            out.push(("debt_bound", self.debt_bound));
            out.push(("health", self.spot + self.health));
            out.push(("minimum", self.spot + self.minimum));
        }
        out
    }
    /// Asserts that the limits of `names` bind: their payout is `max` and every other limit's is larger.
    fn binds(&self, names: &[&str]) {
        let max = self.max();
        for (other, payout) in self.payouts() {
            if names.contains(&other) {
                assert_eq!(payout, max, "{other} binds: {self:?}");
            } else {
                assert!(payout > max, "{other} is above {names:?}: {self:?}");
            }
        }
    }
}
/// The largest `r` in [0, hi] for which `ok(r)`, `ok` true at 0 and monotone.
fn largest(hi: i128, ok: impl Fn(i128) -> bool) -> i128 {
    let (mut lo, mut hi) = (0, hi);
    while lo < hi {
        let mid = lo + (hi - lo + 1) / 2;
        if ok(mid) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}
fn limits(f: &Fixture) -> Limits {
    let c = f.client();
    let config = c.config();
    let p: Positions = pool(f).get_positions(&f.vault);
    let oracle = HealthOracleClient::new(&f.e, &pool(f).get_config().oracle);
    let price = |a: &soroban_sdk::Address| {
        oracle
            .lastprice(&OracleAsset::Stellar(a.clone()))
            .unwrap()
            .price
    };
    let (u, x) = (pool(f).get_reserve(&f.usdc), pool(f).get_reserve(&f.xlm));
    let b = p.collateral.get(u.config.index).unwrap_or(0);
    let d = p.liabilities.get(x.config.index).unwrap_or(0);
    let rate = u.data.b_rate;
    // Blend's conversions: health_factor.rs:44-66 with reserve.rs:174-204, the oracle's price over the reserve scalar.
    let leg = |b: i128| {
        let amount = b * rate / PRICE_SCALE;
        amount * i128::from(u.config.c_factor) / 10_000_000 * price(&f.usdc) / u.scalar
    };
    let d_amount = ceil_div(d * x.data.d_rate, PRICE_SCALE);
    let weighted = ceil_div(
        ceil_div(d_amount * 10_000_000, i128::from(x.config.l_factor)) * price(&f.xlm),
        x.scalar,
    );
    let collateral = b * rate / PRICE_SCALE;
    let after = |r: i128| b - ceil_div(r * PRICE_SCALE, rate);
    let floor = ceil_div(weighted * i128::from(config.min_health_bps), BPS);
    let minimum = pool(f).get_config().min_collateral;
    let unit = ceil_div(rate, PRICE_SCALE);
    let balance = usdc(f, &f.pool);
    let liabilities = ceil_div(u.data.d_supply * u.data.d_rate, PRICE_SCALE);
    let supply = u.data.b_supply * rate / PRICE_SCALE;
    let cash = if liabilities > 0 {
        balance.min(supply - ceil_div(liabilities * 10_000_000, 9_999_999) - unit)
    } else {
        balance
    };
    let cash_exact = largest(collateral.min(balance), |r| {
        let left = (u.data.b_supply - ceil_div(r * PRICE_SCALE, rate)) * rate / PRICE_SCALE;
        liabilities == 0
            || (liabilities < left && ceil_div(liabilities * 10_000_000, left) < 10_000_000)
    });
    // The vault's marks: XLM debt at the mark, rounded up (pricing.rs `value`).
    let mark = crate::pricing::OracleClient::new(&f.e, &f.oracle)
        .mark(&f.xlm)
        .price;
    let debt = ceil_div(d_amount * mark, PRICE_SCALE);
    let equity = c.total_assets();
    let shares = c.balance(&f.user);
    let supply_after_fees = c.convert_to_shares(&equity);
    Limits {
        claim: shares * equity / supply_after_fees,
        spot: c.liquid_assets(),
        debt_bound: equity
            - ceil_div(debt * BPS, i128::from(config.max_debt_bps))
            - if b > 0 { unit } else { 0 },
        collateral,
        health: largest(collateral, |r| leg(after(r)) >= floor),
        cash,
        cash_exact,
        minimum: largest(collateral, |r| leg(after(r)) >= minimum),
        unit,
        debt: d > 0,
    }
}
fn position_events(f: &Fixture, events: &ContractEvents) -> std::vec::Vec<ScVal> {
    let position = ScVal::try_from_val(&f.e, &symbol_short!("position")).unwrap();
    events
        .events()
        .iter()
        .filter_map(|event| {
            let ContractEventBody::V0(body) = &event.body;
            (body.topics.first() == Some(&position)).then(|| body.data.clone())
        })
        .collect()
}
/// What a withdraw did: the vault's events, and the functions it called on the pool and on the oracle, read right
/// after the call (`invoked` sees the last top-level call only).
#[derive(Debug)]
struct Outcome {
    events: ContractEvents,
    pool: std::vec::Vec<std::string::String>,
    oracle: std::vec::Vec<std::string::String>,
}
impl Outcome {
    fn submitted(&self) -> bool {
        self.pool.iter().any(|n| n == "submit")
    }
}
/// The user's withdraw of `amount`, with the user's exact authorization. On success, after checking the authorization
/// used and that the user was paid `amount`. On failure, the error and whether the pool's `submit` was reached,
/// after checking that nothing moved.
fn withdraw(f: &Fixture, amount: i128) -> Result<Outcome, (soroban_sdk::Error, bool)> {
    let c = f.client();
    let snapshot = || {
        (
            c.state(),
            c.holdings(),
            pool(f).get_positions(&f.vault),
            usdc(f, &f.user),
            usdc(f, &f.pool),
        )
    };
    let before = snapshot();
    let args = (amount, &f.user, &f.user, &f.user);
    f.auth(&f.user, "withdraw", args.into_val(&f.e));
    let result = c.try_withdraw(&amount, &f.user, &f.user, &f.user);
    let names = |contract| {
        invoked(&f.e, contract)
            .into_iter()
            .map(|(n, _)| n)
            .collect::<std::vec::Vec<_>>()
    };
    let outcome = Outcome {
        events: f.e.events().all().filter_by_contract(&f.vault),
        pool: names(&f.pool),
        oracle: names(&f.oracle),
    };
    match result {
        Ok(_) => {
            assert_eq!(
                f.e.auths(),
                f.authorized(&f.user, "withdraw", args.into_val(&f.e))
            );
            assert_eq!(usdc(f, &f.user) - before.3, amount);
            Ok(outcome)
        }
        Err(err) => {
            assert_eq!(snapshot(), before);
            Err((err.unwrap(), outcome.submitted()))
        }
    }
}
/// Asserts that a withdraw of `amount` reverts with `Liquidity` and moves nothing; whether it reached the pool's
/// `submit`.
fn refused(f: &Fixture, amount: i128) -> bool {
    match withdraw(f, amount) {
        Ok(_) => panic!("{amount} was paid"),
        Err((err, submitted)) => {
            assert_eq!(err, Error::Liquidity.into(), "{amount}");
            submitted
        }
    }
}

#[test]
fn the_pinned_stack_is_active_and_the_vault_opens_debt_through_execute() {
    let f = short(6_000 * U, 2_000 * U, 100 * U);
    let stack = f.blend.as_ref().unwrap();
    let c = f.client();
    assert_eq!(pool(&f).get_config().status, 0);
    assert_eq!(pool(&f).get_config().min_collateral, BLEND_MIN_COLLATERAL);
    assert!(pinned::factory::Client::new(&f.e, &stack.factory).is_pool(&f.pool));
    // The backstop's share of the pool is above the threshold of status.rs:129-148, and none of it is queued.
    let data = pinned::backstop::Client::new(&f.e, &stack.backstop).pool_data(&f.pool);
    let (blnd, usdc) = (data.blnd / U, data.usdc / U);
    assert!(blnd.pow(4).saturating_mul(usdc).saturating_mul(U) / 10i128.pow(25) >= U);
    assert_eq!(data.q4w_pct, 0);
    assert_eq!(c.state().nonce, 1);
    let xlm = c.holdings().iter().find(|h| h.asset == f.xlm).unwrap();
    assert_eq!((xlm.spot, xlm.debt), (2_000 * U, 2_000 * U));
    let (collateral, debt) = f.e.as_contract(&f.vault, || crate::blend::health(&f.e));
    // Risk-weighted: 0.95 x 6,000 over 2,000 / 0.75, at the oracle's 12 decimals.
    assert_eq!(collateral, 5_700 * PRICE_SCALE);
    assert_eq!(
        debt,
        ceil_div(2_000 * U * 10_000_000, 7_500_000) * PRICE_SCALE / U
    );
}

#[test]
fn a_withdraw_from_spot_alone_inside_the_bound_publishes_no_position() {
    let f = short(6_000 * U, 2_000 * U, 100 * U);
    let before = pool(&f).get_positions(&f.vault);
    let paid = withdraw(&f, 1_000 * U).unwrap();
    assert!(position_events(&f, &paid.events).is_empty());
    assert!(!paid.submitted());
    assert_eq!(pool(&f).get_positions(&f.vault), before);
}

#[test]
fn a_withdraw_from_spot_alone_beyond_the_debt_bound_is_liquidity() {
    // Debt 3,000 of equity 10,000; spot 4,600 above what the bound leaves payable, 4,000 less the unit.
    let f = short(5_300 * U, 3_000 * U, 100 * U);
    let l = limits(&f);
    assert_eq!(l.spot, 4_600 * U);
    assert_eq!(l.debt_bound, 4_000 * U - 1);
    l.binds(&["debt_bound"]);
    assert_eq!(f.client().max_withdraw(&f.user), l.max());
    // 4,100 from spot: equity 5,900 left, debt 3,000 above its half. Refused in step 4, after a payout from spot alone.
    assert!(!refused(&f, 4_100 * U));
    let paid = withdraw(&f, l.max()).unwrap();
    assert!(position_events(&f, &paid.events).is_empty());
    assert!(!paid.submitted());
}

#[test]
fn the_debt_bound_binds_a_release_at_max_withdraw() {
    // Collateral 6,000, debt 2,000, spot 3,900: the bound leaves 6,000 less the unit, the health floor 6,391.
    let state = || short(6_000 * U, 2_000 * U, 100 * U);
    let f = state();
    let c = f.client();
    let l = limits(&f);
    l.binds(&["debt_bound"]);
    let max = c.max_withdraw(&f.user);
    assert_eq!(max, l.max());
    assert_eq!((max, l.unit), (6_000 * U - 1, 1));
    // Above spot plus collateral: refused before any pool request.
    assert!(!refused(&f, l.spot + l.collateral + 1));
    // A clearly larger amount, 1 USDC above: the pool releases it, step 4 refuses the debt bound.
    assert!(refused(&f, max + U));
    // One unit above passes: at b_rate 10^12 the burn costs no rounding, so the margin of one unit is not used (design
    // 2.3, "as built"); equity left is exactly twice the debt. Recorded on a copy of the state; two units above fail.
    let g = state();
    withdraw(&g, max + 1).unwrap();
    let xlm = g
        .client()
        .holdings()
        .iter()
        .find(|h| h.asset == g.xlm)
        .unwrap();
    assert_eq!(g.client().total_assets(), 2 * xlm.debt);
    assert!(refused(&state(), max + 2));
    // The returned amount.
    let (equity, turnover) = (c.total_assets(), c.state().turnover);
    let before = pool(&f).get_positions(&f.vault);
    let paid = withdraw(&f, max).unwrap();
    let release = max - l.spot;
    // Not a plan leg: above `max_leg_bps` of equity, and no turnover.
    assert!(release > equity * i128::from(c.config().max_leg_bps) / BPS);
    assert_eq!(c.state().turnover, turnover);
    assert_eq!(
        position_events(&f, &paid.events),
        std::vec![ScVal::try_from_val(
            &f.e,
            &IntoVal::<_, Val>::into_val(
                &(
                    3u32,
                    f.usdc.clone(),
                    release,
                    before,
                    pool(&f).get_positions(&f.vault)
                ),
                &f.e
            )
        )
        .unwrap()]
    );
    let xlm = c.holdings().iter().find(|h| h.asset == f.xlm).unwrap();
    assert_eq!(c.total_assets(), 2 * xlm.debt + 1);
}

#[test]
fn the_health_floor_binds_and_one_unit_more_is_liquidity() {
    // Collateral 6,000, debt 2,800, spot 3,000: the health floor leaves a release of 1,087.7, the bound 4,400.
    let f = short(6_000 * U, 2_800 * U, 1_000 * U);
    let l = limits(&f);
    l.binds(&["health"]);
    let max = f.client().max_withdraw(&f.user);
    assert_eq!(max, l.max());
    // One unit more: the pool releases it (its own floor is 1.00001), the vault's step 4 refuses health below 1.25.
    assert!(refused(&f, max + 1));
    assert!(refused(&f, max + U));
    let paid = withdraw(&f, max).unwrap();
    assert_eq!(position_events(&f, &paid.events).len(), 1);
    let (collateral, debt) = f.e.as_contract(&f.vault, || crate::blend::health(&f.e));
    assert!(collateral * BPS / debt >= 12_500);
}

#[test]
fn the_pool_min_collateral_binds_and_one_unit_more_is_liquidity() {
    // Collateral 1,000 against 1 XLM of debt: the health floor keeps 1.75 USDC of collateral, the pool's
    // `min_collateral` of the fact sheet (5 USD) keeps 5.27. Opened with 400 XLM (health 950 / 533.3, inside the
    // ceiling of 3), then thinned to 1 XLM by `repay`.
    let f = thinned(1_000 * U, 400 * U, U, 1_500 * U);
    let l = limits(&f);
    l.binds(&["minimum"]);
    let max = f.client().max_withdraw(&f.user);
    assert_eq!(max, l.max());
    // One unit more: the pool refuses with `MinCollateralNotMet` (submit.rs:186-195), which the vault maps to
    // `Liquidity`.
    assert!(refused(&f, max + 1));
    assert!(refused(&f, max + U));
    withdraw(&f, max).unwrap();
    let (collateral, _) = f.e.as_contract(&f.vault, || crate::blend::health(&f.e));
    assert!(collateral >= BLEND_MIN_COLLATERAL);
    assert!(collateral < BLEND_MIN_COLLATERAL + 2 * PRICE_SCALE / U);
}

#[test]
fn pool_cash_short_binds_after_the_third_account_borrows_to_its_limit() {
    // Collateral 4,000 is the reserve's whole supply; the third account borrows 90% of it, then a day passes, so that
    // interest accrues and b_rate is above 10^12. Opened with 1,000 XLM (health 3,800 / 1,333.3, inside the ceiling
    // of 3), then thinned to 500 XLM by `repay`, before the third account borrows.
    let state = || {
        let f = thinned(4_000 * U, 1_000 * U, 500 * U, 100 * U);
        assert_eq!(borrow_to_the_limit(&f), 3_600 * U);
        f.advance(86_400, 17_280);
        f
    };
    let f = state();
    let l = limits(&f);
    assert_eq!(l.unit, 2);
    l.binds(&["cash"]);
    // The utilisation term is stricter than the pool's token balance.
    assert!(l.cash < usdc(&f, &f.pool));
    let max = f.client().max_withdraw(&f.user);
    assert_eq!(max, l.spot + l.cash);
    // A clearly larger amount, 1 USDC above: the pool refuses (`InvalidUtilRate`, actions.rs:379), the vault maps it.
    assert!(refused(&f, max + U));
    // One unit above the rule, on a copy of the state: the pool's exact limit computed above decides it.
    let one_more = withdraw(&state(), max + 1).map(|_| ()).map_err(|e| e.0);
    let margin = l.cash_exact - l.cash;
    assert!((0..=l.unit).contains(&margin));
    assert_eq!(one_more.is_ok(), margin >= 1, "margin {margin}");
    // Above the pool's exact limit, the pool refuses.
    assert!(refused(&state(), l.spot + l.cash_exact + 1));
    let paid = withdraw(&f, max).unwrap();
    assert_eq!(position_events(&f, &paid.events).len(), 1);
}

#[test]
fn health_below_the_floor_refuses_every_withdraw() {
    // Collateral 5,300 against 3,000: health 1.2587, just above the floor of 1.25; spot 3,900.
    let f = short(5_300 * U, 3_000 * U, 800 * U);
    let c = f.client();
    assert!(c.max_withdraw(&f.user) > 0);
    // The XLM price of the pool's oracle (and the vault's mark) rises 1%: health 1.2463, the pool's own factor is above
    // 1, and the debt bound still leaves more than spot plus one USDC.
    f.mark(&f.xlm, PRICE_SCALE * 101 / 100, true);
    let (collateral, debt) = f.e.as_contract(&f.vault, || crate::blend::health(&f.e));
    assert!(collateral * BPS / debt < 12_500);
    let l = limits(&f);
    assert!(l.debt_bound > l.spot + U);
    assert_eq!(c.max_withdraw(&f.user), 0);
    assert_eq!(c.max_redeem(&f.user), 0);
    // A withdraw from spot alone, and one that needs a release.
    assert!(!refused(&f, U));
    assert!(refused(&f, l.spot + U));
    f.auth(
        &f.user,
        "redeem",
        (SHARE_MULTIPLIER, &f.user, &f.user, &f.user).into_val(&f.e),
    );
    assert_eq!(
        c.try_redeem(&SHARE_MULTIPLIER, &f.user, &f.user, &f.user),
        Err(Ok(Error::Liquidity.into()))
    );
}

/// Makes the USDC price of the pool's oracle (`lastprice`) unusable in one of the four ways `blend.rs` refuses (design
/// 8.5): 0 no price, 1 a price that is not positive, 2 one dated one second in the future, 3 one older than the smaller
/// of `max_price_age` and one day by one second. The vault values USDC at par without reading its mark (pricing.rs
/// `price`), so the vault's equity still answers; the health read of the USDC collateral does not.
fn unusable_usdc_price(f: &Fixture, case: u32) {
    let now = f.e.ledger().timestamp();
    let age = f.client().config().max_price_age.min(86_400);
    let (price, timestamp) = match case {
        0 => return f.no_lastprice(&f.usdc),
        1 => (0, now),
        2 => (PRICE_SCALE, now + 1),
        _ => (PRICE_SCALE, now - age - 1),
    };
    f.e.as_contract(&f.oracle, || {
        f.e.storage()
            .instance()
            .set(&f.usdc, &Mark { price, timestamp })
    });
}

#[test]
fn with_debt_open_an_unusable_pool_oracle_price_makes_max_withdraw_and_max_redeem_zero_and_a_withdraw_pricing(
) {
    for case in 0..4 {
        let f = short(6_000 * U, 2_000 * U, 100 * U);
        let c = f.client();
        assert!(c.max_withdraw(&f.user) > 0);
        unusable_usdc_price(&f, case);
        assert_eq!(c.total_assets(), 10_000 * U, "case {case}");
        assert_eq!(c.try_max_withdraw(&f.user), Ok(Ok(0)), "case {case}");
        assert_eq!(c.try_max_redeem(&f.user), Ok(Ok(0)), "case {case}");
        // The other readers of the pool's oracle still revert: a withdraw from spot in its health check after the
        // payout, and an `unwind` in its health read before any leg.
        assert_eq!(
            withdraw(&f, U).map(|_| ()).map_err(|e| e.0),
            Err(Error::Pricing.into()),
            "case {case}"
        );
        let repay = vec![&f.e, Action::Repay(f.xlm.clone(), 100 * U)];
        assert_eq!(
            unwind(&f, &repay, u64::MAX),
            Err(Error::Pricing.into()),
            "case {case}"
        );
    }
    // Without debt the pool's oracle is not read, and `max_withdraw` is what it was.
    for case in 0..4 {
        let f = thinned(2_000 * U, 700 * U, 0, 1_900 * U);
        let c = f.client();
        let before = c.max_withdraw(&f.user);
        assert_eq!(before, limits(&f).max());
        unusable_usdc_price(&f, case);
        assert_eq!(c.max_withdraw(&f.user), before, "case {case}");
        assert!(!invoked(&f.e, &f.oracle)
            .iter()
            .any(|(name, _)| name == "lastprice"));
    }
}

#[test]
fn with_debt_open_and_fresh_marks_an_unusable_pool_oracle_price_makes_execute_pricing() {
    for case in 0..4 {
        let f = short(6_000 * U, 2_000 * U, 100 * U);
        let c = f.client();
        // 1 USDC into the Reserve asset: nearer the target and inside every limit. It makes no pool request, so the
        // pool does not read its oracle; the vault's health read in `check_positions` does.
        let plan = || vec![&f.e, Action::Swap(f.swap(&f.usdc, &f.reserve, U))];
        let snapshot = || {
            (
                c.state(),
                pool(&f).get_positions(&f.vault),
                [&f.usdc, &f.xlm, &f.reserve].map(|a| TokenClient::new(&f.e, a).balance(&f.vault)),
            )
        };
        unusable_usdc_price(&f, case);
        // The vault's own marks are fresh: its equity answers in the same state, so the `Pricing` is not theirs.
        assert_eq!(c.try_total_assets(), Ok(Ok(10_000 * U)), "case {case}");
        let before = snapshot();
        assert_eq!(
            execute(&f, plan(), 0),
            Err(Error::Pricing.into()),
            "case {case}"
        );
        assert_eq!(snapshot(), before, "case {case}");
        // The price usable again (the oracle double's default: 1, dated now): the same plan passes.
        f.e.as_contract(&f.oracle, || {
            let storage = f.e.storage().instance();
            storage.remove(&f.usdc);
            storage.remove(&(symbol_short!("nolast"), f.usdc.clone()));
        });
        execute(&f, plan(), 0).unwrap();
        assert_eq!(c.state().nonce, before.0.nonce + 1, "case {case}");
    }
}

#[test]
fn without_debt_the_release_is_bounded_by_the_collateral_and_pool_cash_only() {
    // Collateral 2,000 and no debt; spot 6,100, so that the claim of 9,000 does not bind. Nobody borrows USDC: the
    // pool's cash is the collateral. A plan cannot leave collateral without debt: opened with 700 XLM (health 1,900 /
    // 933.3, inside the ceiling of 3), then the whole debt repaid by `repay`.
    let f = thinned(2_000 * U, 700 * U, 0, 1_900 * U);
    let l = limits(&f);
    l.binds(&["collateral", "cash"]);
    assert_eq!(f.client().max_withdraw(&f.user), l.spot + l.collateral);
    let paid = withdraw(&f, l.max()).unwrap();
    // No bound check: no health read by the vault (no `get_config`, no `lastprice`), none by the pool.
    assert!(paid.submitted());
    assert!(!paid.pool.iter().any(|n| n == "get_config"));
    assert!(!paid.oracle.iter().any(|n| n == "lastprice"));
    assert!(pool(&f).get_positions(&f.vault).collateral.is_empty());

    // The same with the third account at the reserve's limit: the release is the cash the rule of 2.3 leaves.
    let f = thinned(2_000 * U, 700 * U, 0, 1_900 * U);
    borrow_to_the_limit(&f);
    let l = limits(&f);
    l.binds(&["cash"]);
    let max = f.client().max_withdraw(&f.user);
    assert_eq!(max, l.spot + l.cash);
    assert!(refused(&f, max + U));
    let paid = withdraw(&f, max).unwrap();
    assert!(!paid.oracle.iter().any(|n| n == "lastprice"));
}

#[test]
fn max_withdraw_reads_the_auction_only_with_debt_open_a_release_counted_and_the_claim_above_spot() {
    // What `max_withdraw` returned, and whether it called the pool's `get_auction`.
    let read = |f: &Fixture, owner: &soroban_sdk::Address| {
        let max = f.client().max_withdraw(owner);
        let read = invoked(&f.e, &f.pool)
            .iter()
            .any(|(name, _)| name == "get_auction");
        (max, read)
    };
    // Debt open, a release counted and the user's claim of 9,000 above spot 3,900: the read is made, finds no auction,
    // and the release counts.
    let f = short(6_000 * U, 2_000 * U, 100 * U);
    let l = limits(&f);
    assert!(l.claim > l.spot && l.max() > l.spot);
    assert_eq!(read(&f, &f.user), (l.max(), true));
    // Spot covers the claim: an account holding 100 USDC of the user's shares, transferred with the user's exact
    // authorization.
    let other = <soroban_sdk::Address as soroban_sdk::testutils::Address>::generate(&f.e);
    let shares = f.client().convert_to_shares(&(100 * U));
    let args: soroban_sdk::Vec<Val> = (&f.user, &other, shares).into_val(&f.e);
    f.auth(&f.user, "transfer", args.clone());
    f.client().transfer(&f.user, &other, &shares);
    assert_eq!(f.e.auths(), f.authorized(&f.user, "transfer", args));
    assert_eq!(read(&f, &other), (100 * U, false));
    // Debt open and the claim above spot, but nothing releasable: health at its floor after an exempt Release of the
    // largest amount the floor allows.
    let f = short(6_000 * U, 2_800 * U, 1_000 * U);
    let r = limits(&f).health;
    unwind(
        &f,
        &vec![&f.e, Action::Release(f.usdc.clone(), r)],
        u64::MAX,
    )
    .unwrap();
    let l = limits(&f);
    assert_eq!(l.health, 0);
    assert!(l.claim > l.spot && l.debt_bound > l.spot);
    assert_eq!(read(&f, &f.user), (l.spot, false));
    // No debt: collateral 2,000 and the claim of 9,000 above spot 6,100.
    let f = thinned(2_000 * U, 700 * U, 0, 1_900 * U);
    let l = limits(&f);
    assert!(l.claim > l.spot);
    assert_eq!(read(&f, &f.user), (l.spot + l.collateral, false));
}

#[test]
fn at_the_lowest_xlm_weight_with_debt_at_the_bound_no_exit_passes_until_an_exempt_unwind_repays() {
    let f = Fixture::blend();
    let c = f.client();
    f.deposit(SEED_ASSETS * 9);
    // The signed target's lowest XLM weight, 250 - max_debt_bps: a net short of 4,750 with its 250 buffer held, so a
    // debt of 5,000, half of equity: the debt bound.
    let xlm_weight = 250 - c.config().max_debt_bps as i32;
    assert_eq!(xlm_weight, -4_750);
    let weights = [
        (AssetKind::Settlement, 10_000 - xlm_weight),
        (AssetKind::Xlm, xlm_weight),
    ];
    let (usdc, xlm) = (&f.usdc, &f.xlm);
    // In two windows (turnover is at most 100% of equity in each), each plan nearer the target, its health between
    // the floor and the ceiling: 5,700 of collateral, 1,900 XLM borrowed and sold for USDC (health 5,415 / 2,533.3);
    // then 3,100 more collateral, 3,100 XLM more borrowed and 2,850 of it sold (health 8,360 / 6,666.7 = 1.254).
    let collateral = |n| Action::Collateral(usdc.clone(), n * U);
    let borrow = |n| Action::Borrow(xlm.clone(), n * U);
    let sell = |n| Action::Swap(f.swap(xlm, usdc, n * U));
    execute_at(
        &f,
        &weights,
        vec![
            &f.e,
            collateral(1_900),
            collateral(1_900),
            collateral(1_900),
            borrow(1_900),
            sell(1_900),
        ],
    )
    .unwrap();
    f.advance(0, 17_280);
    execute_at(
        &f,
        &weights,
        vec![
            &f.e,
            collateral(1_900),
            collateral(1_200),
            borrow(1_900),
            borrow(1_200),
            sell(1_900),
            sell(950),
        ],
    )
    .unwrap();
    let held = |a: &soroban_sdk::Address| c.holdings().iter().find(|h| h.asset == *a).unwrap();
    assert_eq!((held(xlm).spot, held(xlm).debt), (250 * U, 5_000 * U));
    assert_eq!(
        (held(usdc).spot, held(usdc).collateral),
        (5_950 * U, 8_800 * U)
    );
    assert_eq!(c.total_assets(), 10_000 * U);
    // At the bound, the bound leaves no payout: 10,000 - 5,000 x 10,000 / 5,000 - 1 unit.
    let l = limits(&f);
    assert_eq!(l.debt_bound, -1);
    assert_eq!(c.max_withdraw(&f.user), 0);
    assert_eq!(l.max(), 0);
    // A withdraw of one unit, from spot: refused after the payout by the debt bound, with no pool request.
    assert!(!refused(&f, 1));
    assert_eq!(c.max_redeem(&f.user), 0);
    // A withdraw of all spot USDC, the same.
    let spot = held(usdc).spot;
    assert!(!refused(&f, spot));
    // A withdraw of 1 USDC above spot: the release is asked of the pool, and the withdraw is refused.
    assert!(refused(&f, spot + U));
    // A redeem of `shares` with the user's exact authorization: its error and whether the pool's `submit` was reached,
    // after checking that nothing moved.
    let redeem = |shares: i128| {
        let snapshot = || {
            (
                c.state(),
                c.holdings(),
                pool(&f).get_positions(&f.vault),
                c.balance(&f.user),
                TokenClient::new(&f.e, usdc).balance(&f.user),
                TokenClient::new(&f.e, usdc).balance(&f.pool),
            )
        };
        let before = snapshot();
        let args = (shares, &f.user, &f.user, &f.user);
        f.auth(&f.user, "redeem", args.into_val(&f.e));
        let err = c.try_redeem(&shares, &f.user, &f.user, &f.user);
        let submitted = invoked(&f.e, &f.pool).iter().any(|(n, _)| n == "submit");
        assert_eq!(snapshot(), before);
        (err.unwrap_err().unwrap(), submitted)
    };
    // All the user's shares, a claim of 9,000: the release of 3,050 it needs is asked of the pool, and the redeem is
    // refused.
    let shares = c.balance(&f.user);
    assert_eq!(c.convert_to_assets(&shares), 9_000 * U);
    assert_eq!(redeem(shares), (Error::Liquidity.into(), true));
    // The shares of 1 USDC, paid from spot: refused after the payout by the debt bound, with no pool request.
    let shares = c.convert_to_shares(&U);
    assert_eq!(c.convert_to_assets(&shares), U);
    assert_eq!(redeem(shares), (Error::Liquidity.into(), false));
    // An exempt `unwind` repays the 250 XLM held: debt 4,750, and the window's counters do not move.
    let state = c.state();
    unwind(
        &f,
        &vec![&f.e, Action::Repay(xlm.clone(), 250 * U)],
        u64::MAX,
    )
    .unwrap();
    let s = c.state();
    assert_eq!((s.turnover, s.loss), (state.turnover, state.loss));
    // Exits pass again, up to the debt bound: 10,000 - 4,750 x 10,000 / 5,000 - 1 unit.
    let l = limits(&f);
    l.binds(&["debt_bound"]);
    let max = c.max_withdraw(&f.user);
    assert_eq!(max, l.max());
    assert_eq!(max, 500 * U - 1);
    let paid = withdraw(&f, max).unwrap();
    assert!(!paid.submitted());
}

#[test]
fn the_four_health_floor_checks_agree_at_the_floor_and_one_unit_under_it() {
    // One state, rebuilt for each call: collateral 6,000, debt 2,800, spot 3,000 (as `the_health_floor_binds…`), the
    // turnover window rolled (no time passes) so that a counted call is limited by its own legs only.
    let state = || {
        let f = short(6_000 * U, 2_800 * U, 1_000 * U);
        f.advance(0, 17_280);
        f
    };
    let f = state();
    let l = limits(&f);
    l.binds(&["health"]);
    // r: the largest release after which the risk-weighted collateral is still at least ceil(debt x 1.25), from the
    // pool's raw state and Blend's arithmetic. One unit (one stroop of USDC) more crosses the floor.
    let (spot, r) = (l.spot, l.health);
    assert!(r > 0 && r < l.collateral);
    // At the floor: risk-weighted collateral is within one step of the floor. A stroop of USDC weighs 0.95 x 10^5 at
    // the oracle's 12 decimals, floored: the leg moves by 0 or 10^5 per stroop.
    let at_floor = |g: &Fixture| {
        let (collateral, debt) = g.e.as_contract(&g.vault, || crate::blend::health(&g.e));
        let floor = ceil_div(debt * 12_500, BPS);
        assert!(collateral >= floor && collateral - floor < 100_000);
    };
    // `releasable`, through `max_withdraw`.
    assert_eq!(f.client().max_withdraw(&f.user), spot + r);
    // `exit`, through a withdraw: the pool releases both amounts (its floor is 1.00001); the vault's check after the
    // payout refuses the second.
    let g = state();
    withdraw(&g, spot + r).unwrap();
    at_floor(&g);
    assert!(refused(&state(), spot + r + 1));
    // `check_positions`, through `execute`: the Release, with 1 USDC into the Reserve asset so that the plan brings the
    // book nearer the target. `check_recovery`, through an exempt `unwind` of the Release alone.
    for (release, expected) in [(r, Ok(())), (r + 1, Err(Error::Limit.into()))] {
        let g = state();
        let positions = pool(&g).get_positions(&g.vault);
        let plan = vec![
            &g.e,
            Action::Release(g.usdc.clone(), release),
            Action::Swap(g.swap(&g.usdc, &g.reserve, U)),
        ];
        assert_eq!(execute(&g, plan, 0), expected, "execute {release}");
        if expected.is_ok() {
            at_floor(&g);
        } else {
            assert_eq!(pool(&g).get_positions(&g.vault), positions);
        }
        let g = state();
        let plan = vec![&g.e, Action::Release(g.usdc.clone(), release)];
        assert_eq!(unwind(&g, &plan, u64::MAX), expected, "unwind {release}");
        if expected.is_ok() {
            at_floor(&g);
        } else {
            assert_eq!(pool(&g).get_positions(&g.vault), positions);
        }
    }
}

/// The vault on the pinned pool with equity 10,000 after one plan under a target with `yield_bps` 1,000 (yield limit
/// 950): 4,000 USDC of collateral, 1,500 XLM borrowed and held, 900 USDC supplied, 100 USDC into the Reserve asset
/// (health 3,800 / 2,000); then the user's withdraw of 6,300, paid from spot 5,000 and a release of 1,300.
fn after_a_large_exit() -> Fixture {
    let f = Fixture::blend();
    f.deposit(SEED_ASSETS * 9);
    let (usdc, xlm) = (&f.usdc, &f.xlm);
    let open = vec![
        &f.e,
        Action::Collateral(usdc.clone(), 1_900 * U),
        Action::Collateral(usdc.clone(), 1_900 * U),
        Action::Collateral(usdc.clone(), 200 * U),
        Action::Borrow(xlm.clone(), 1_500 * U),
        Action::Supply(usdc.clone(), 900 * U),
        Action::Swap(f.swap(usdc, &f.reserve, 100 * U)),
    ];
    execute(&f, open, 1_000).unwrap();
    withdraw(&f, 6_300 * U).unwrap();
    f
}

#[test]
fn after_a_large_exit_while_short_execute_meets_the_gross_cap_and_the_yield_limit_and_recover_supply_passes(
) {
    let f = after_a_large_exit();
    let c = f.client();
    let held = |f: &Fixture, a: &soroban_sdk::Address| {
        f.client()
            .holdings()
            .iter()
            .find(|h| h.asset == *a)
            .unwrap()
    };
    // Equity 3,700: the XLM held, 1,500, is above 40% of it (1,480); debt 1,500 is within half of it; health is
    // 0.95 x 2,700 / 2,000 = 1.2825; the supply of 900 is above the yield limit, 3,700 x 9,500 x 1,000 / 10^8 = 351.5.
    let equity = c.total_assets();
    assert_eq!(equity, 3_700 * U);
    let usdc = held(&f, &f.usdc);
    assert_eq!(
        (usdc.spot, usdc.supply, usdc.collateral),
        (0, 900 * U, 2_700 * U)
    );
    let xlm = held(&f, &f.xlm);
    assert_eq!((xlm.spot, xlm.debt), (1_500 * U, 1_500 * U));
    assert!(xlm.spot > equity * 4_000 / BPS);
    assert!(xlm.debt <= equity * i128::from(c.config().max_debt_bps) / BPS);
    let limit = equity * 9_500 * 1_000 / (BPS * BPS);
    assert_eq!(limit, 3_515_000_000);
    // The exit lowered the window's equity to 3,700 and left its turnover at 6,500: any counted call is refused until
    // the window rolls; exits never bring the supply back.
    let s = c.state();
    assert_eq!((s.turnover, s.window_equity), (6_500 * U, 3_700 * U));
    // The supply comes out in two legs of 450: `max_leg_bps` (20%) of equity 3,700 bounds a leg at 740.
    let half = |g: &Fixture| Action::Withdraw(g.usdc.clone(), 450 * U);
    let withdraw_supply = |g: &Fixture| vec![&g.e, half(g), half(g)];
    assert_eq!(
        execute(&f, withdraw_supply(&f), 1_000),
        Err(Error::Limit.into())
    );
    // In the next window, each case on its own copy of the state.
    let next = || {
        let g = after_a_large_exit();
        g.advance(0, 17_280);
        g
    };
    // A plan that only withdraws the supply: the yield limit no longer binds, the gross cap still refuses.
    let g = next();
    assert_eq!(
        execute(&g, withdraw_supply(&g), 1_000),
        Err(Error::Limit.into())
    );
    // 100 XLM repaid from the XLM held (1,400, inside the cap) and 100 of the supply withdrawn: 800 is left above the
    // limit by more than 1% of it, in a plan that does not only withdraw: the yield limit refuses.
    let g = next();
    let plan = vec![
        &g.e,
        Action::Repay(g.xlm.clone(), 100 * U),
        Action::Withdraw(g.usdc.clone(), 100 * U),
    ];
    assert_eq!(execute(&g, plan, 1_000), Err(Error::Limit.into()));
    // Both cured in one plan: it passes.
    let g = next();
    let plan = vec![
        &g.e,
        Action::Repay(g.xlm.clone(), 100 * U),
        half(&g),
        half(&g),
    ];
    execute(&g, plan, 1_000).unwrap();
    assert_eq!(held(&g, &g.usdc).supply, 0);
    // `recover_supply` in the same window as the exit: the supply comes back as spot, exactly.
    let g = after_a_large_exit();
    executor(
        &g,
        "recover_supply",
        (g.usdc.clone(), 900 * U).into_val(&g.e),
    )
    .unwrap();
    let usdc = held(&g, &g.usdc);
    assert_eq!((usdc.spot, usdc.supply), (900 * U, 0));
    // The gross cap still refuses the next window's plans until the XLM held is reduced.
    g.advance(0, 17_280);
    let swap = |g: &Fixture| Action::Swap(g.swap(&g.usdc, &g.reserve, U));
    assert_eq!(
        execute(&g, vec![&g.e, swap(&g)], 1_000),
        Err(Error::Limit.into())
    );
    execute(
        &g,
        vec![&g.e, Action::Repay(g.xlm.clone(), 100 * U), swap(&g)],
        1_000,
    )
    .unwrap();
}

#[test]
fn a_withdraw_with_a_release_passes_while_paused() {
    let f = short(6_000 * U, 2_000 * U, 100 * U);
    let c = f.client();
    let max = c.max_withdraw(&f.user);
    f.auth(&f.guardian, "pause", ().into_val(&f.e));
    c.pause();
    assert!(c.state().paused);
    // A deposit is refused while paused; `max_withdraw` is unchanged, and its amount, which needs a release, passes.
    f.e.mock_all_auths();
    assert_eq!(
        c.try_deposit(&U, &f.user, &f.user, &f.user),
        Err(Ok(Error::Paused.into()))
    );
    f.e.mock_auths(&[]);
    assert_eq!(c.max_withdraw(&f.user), max);
    let l = limits(&f);
    assert!(max > l.spot);
    let before = pool(&f).get_positions(&f.vault);
    let paid = withdraw(&f, max).unwrap();
    assert_eq!(
        position_events(&f, &paid.events),
        std::vec![ScVal::try_from_val(
            &f.e,
            &IntoVal::<_, Val>::into_val(
                &(
                    3u32,
                    f.usdc.clone(),
                    max - l.spot,
                    before,
                    pool(&f).get_positions(&f.vault)
                ),
                &f.e
            )
        )
        .unwrap()]
    );
}

#[test]
fn a_deposit_then_a_withdraw_with_a_release_in_one_ledger_while_short_gains_nothing() {
    // A day passes on the short, so that the XLM debt accrues interest (d_rate above 10^12) and fees accrue: equity per
    // share is no longer 1. The executor's `collect_fees` settles them first (set-up).
    let f = short(6_000 * U, 2_000 * U, 100 * U);
    let c = f.client();
    f.advance(86_400, 17_280);
    f.auth(&f.executor, "collect_fees", ().into_val(&f.e));
    c.collect_fees();
    let (equity, supply) = (c.total_assets(), c.total_supply());
    assert!(equity < 10_000 * U && supply > 10_000 * U * SHARE_MULTIPLIER);
    let shares = c.balance(&f.user);
    let usdc_before = usdc(&f, &f.user);
    let value_before = shares * equity / supply;
    // The user deposits 1,000.0000003 USDC with the exact authorization of the deposit and its transfer.
    let x = 1_000 * U + 3;
    f.e.mock_auths(&[soroban_sdk::testutils::MockAuth {
        address: &f.user,
        invoke: &soroban_sdk::testutils::MockAuthInvoke {
            contract: &f.vault,
            fn_name: "deposit",
            args: (x, &f.user, &f.user, &f.user).into_val(&f.e),
            sub_invokes: &[soroban_sdk::testutils::MockAuthInvoke {
                contract: &f.usdc,
                fn_name: "transfer",
                args: (&f.user, &f.vault, x).into_val(&f.e),
                sub_invokes: &[],
            }],
        },
    }]);
    let minted = c.deposit(&x, &f.user, &f.user, &f.user);
    assert_eq!(minted, x * supply / equity);
    let (equity1, supply1) = (c.total_assets(), c.total_supply());
    assert_eq!((equity1, supply1), (equity + x, supply + minted));
    // In the same ledger, the largest withdraw, which needs a release.
    let y = c.max_withdraw(&f.user);
    assert!(y > c.liquid_assets());
    let paid = withdraw(&f, y).unwrap();
    assert_eq!(position_events(&f, &paid.events).len(), 1);
    let burned = ceil_div(y * supply1, equity1);
    assert_eq!(c.balance(&f.user), shares + minted - burned);
    let (equity2, supply2) = (c.total_assets(), c.total_supply());
    assert_eq!((equity2, supply2), (equity1 - y, supply1 - burned));
    // No gain: the USDC the user took out net of what it put in, plus what its shares are worth now, is at most what
    // its shares were worth before; and the price of a share did not fall for the other holders.
    let value_after = c.balance(&f.user) * equity2 / supply2;
    assert_eq!(usdc(&f, &f.user) - usdc_before, y - x);
    assert!(value_after + y - x <= value_before);
    assert!(equity2 * supply >= equity * supply2);
}
