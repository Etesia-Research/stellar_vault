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
    let f = Fixture::blend();
    f.deposit(SEED_ASSETS * 9);
    assert_eq!(f.client().total_assets(), 10_000 * U);
    f.open(collateral, debt, swap);
    // The pool's position is what the plan asked for (b_rate and d_rate are still 10^12: no time has passed).
    let p = pool(&f).get_positions(&f.vault);
    assert_eq!(p.collateral.get(1).unwrap_or(0), collateral);
    assert_eq!(p.liabilities.get(0).unwrap_or(0), debt);
    assert!(p.supply.is_empty());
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
    // `min_collateral` of the fact sheet (5 USD) keeps 5.27.
    let f = short(1_000 * U, U, 1_500 * U);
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
    // interest accrues and b_rate is above 10^12.
    let state = || {
        let f = short(4_000 * U, 500 * U, 100 * U);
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

#[test]
fn without_debt_the_release_is_bounded_by_the_collateral_and_pool_cash_only() {
    // Collateral 2,000 and no debt; spot 6,100, so that the claim of 9,000 does not bind. Nobody borrows USDC: the
    // pool's cash is the collateral.
    let f = short(2_000 * U, 0, 1_900 * U);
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
    let f = short(2_000 * U, 0, 1_900 * U);
    borrow_to_the_limit(&f);
    let l = limits(&f);
    l.binds(&["cash"]);
    let max = f.client().max_withdraw(&f.user);
    assert_eq!(max, l.spot + l.cash);
    assert!(refused(&f, max + U));
    let paid = withdraw(&f, max).unwrap();
    assert!(!paid.oracle.iter().any(|n| n == "lastprice"));
}
