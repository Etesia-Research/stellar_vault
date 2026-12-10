//! D7-10 on the pinned Blend pool (design-stage-2.md 3.3): the `unwind` exemption (specification 10.2), the
//! auction-deletion request (10.3) and `borrowing` with a position open (design 7.1, option (b)), with the position
//! opened through the vault's own `execute` and the pool, backstop, factory and Comet of `fixtures/wasm/`
//! (`Fixture::blend`). Blend facts cite `blend-contracts-v2` at `c19abee5`, the source of the pinned pool `a41fc53d`.
//!
//! No time passes in these tests but one (the accrual of the buy-back tolerance), so the pool accrues no interest
//! (pool/src/pool/reserve.rs:35-79): b_rate and d_rate stay 10^12 and every pool amount below is exact. Ledgers pass
//! without time where a window or an auction needs it.
//! The router double fills a swap 1:1 in token units unless its `output` is set (`fill`). Every call under test carries
//! the exact authorization of its caller; `mock_all_auths` is used for set-up only: the user's deposit
//! (`Fixture::deposit`) and the pool admin's `set_status`.
extern crate std;
use crate::{
    blend::{PoolClient, Positions},
    configure_tests::call,
    testutils::{invoked, pinned, refused, Fixture},
    types::*,
};
use soroban_sdk::{
    symbol_short,
    testutils::{Events, Ledger},
    token::TokenClient,
    vec,
    xdr::{ContractEventBody, ScVal},
    Address, IntoVal, TryFromVal, Val, Vec,
};

/// One whole token, seven decimals.
const U: i128 = 10_000_000;
/// The pool's errors (pool/src/errors.rs:20-54).
const BAD_REQUEST: u32 = 1200;
const INVALID_HF: u32 = 1205;
const INVALID_POOL_STATUS: u32 = 1206;
const AUCTION_IN_PROGRESS: u32 = 1212;

fn pool_error(code: u32) -> soroban_sdk::Error {
    soroban_sdk::Error::from_contract_error(code)
}
fn pool(f: &Fixture) -> PoolClient<'_> {
    PoolClient::new(&f.e, &f.pool)
}
fn blend(f: &Fixture) -> pinned::pool::Client<'_> {
    pinned::pool::Client::new(&f.e, &f.pool)
}
fn swap(f: &Fixture, input: &Address, output: &Address, amount: i128, minimum: i128) -> Action {
    Action::Swap(Swap {
        token_in: input.clone(),
        token_out: output.clone(),
        amount,
        minimum,
        routes: vec![&f.e, f.route(amount, &[input, output])],
    })
}
/// Sets what the router double pays for every swap (`None`: the input amount, 1:1).
fn fill(f: &Fixture, output: Option<i128>) {
    f.e.as_contract(&f.router, || match output {
        Some(o) => f.e.storage().instance().set(&symbol_short!("output"), &o),
        None => f.e.storage().instance().remove(&symbol_short!("output")),
    });
}
/// `actions` as one plan through `execute`, after the executor publishes a target of a fresh epoch with `yield_bps`;
/// each call with the executor's exact authorization, checked on success. One ledger then passes, for the cooldown.
pub(super) fn execute(
    f: &Fixture,
    actions: Vec<Action>,
    yield_bps: u32,
) -> Result<(), soroban_sdk::Error> {
    submit(f, f.target(yield_bps), actions)
}
/// `execute` against a target of `weights` by asset kind (0 for a kind not named), without yield supply.
pub(super) fn execute_at(
    f: &Fixture,
    weights: &[(AssetKind, i32)],
    actions: Vec<Action>,
) -> Result<(), soroban_sdk::Error> {
    let mut t = f.target(0);
    t.weights = Vec::from_iter(
        &f.e,
        f.client().config().assets.iter().map(|a| {
            weights
                .iter()
                .find(|(k, _)| *k == a.kind)
                .map_or(0, |(_, w)| *w)
        }),
    );
    submit(f, t, actions)
}
fn submit(f: &Fixture, mut t: Target, actions: Vec<Action>) -> Result<(), soroban_sdk::Error> {
    let c = f.client();
    let s = c.state();
    t.epoch = match c.try_target() {
        Ok(Ok(old)) => old.epoch + 1,
        _ => 1,
    };
    f.auth(&f.executor, "publish_target", (t.clone(),).into_val(&f.e));
    let hash = c.publish_target(&t);
    let plan = Plan {
        target: hash,
        epoch: t.epoch,
        nonce: s.nonce,
        version: s.version,
        deadline: t.expiry,
        actions,
    };
    let args: Vec<Val> = (plan,).into_val(&f.e);
    f.auth(&f.executor, "execute", args.clone());
    let r = call(f, "execute", args.clone());
    if r.is_ok() {
        assert_eq!(f.e.auths(), f.authorized(&f.executor, "execute", args));
        f.advance(0, 1);
    }
    r
}
/// The executor's call of `name` with its exact authorization, checked on success.
pub(super) fn executor(f: &Fixture, name: &str, args: Vec<Val>) -> Result<(), soroban_sdk::Error> {
    f.auth(&f.executor, name, args.clone());
    let r = call(f, name, args.clone());
    if r.is_ok() {
        assert_eq!(f.e.auths(), f.authorized(&f.executor, name, args));
    }
    r
}
pub(super) fn unwind(
    f: &Fixture,
    actions: &Vec<Action>,
    deadline: u64,
) -> Result<(), soroban_sdk::Error> {
    let nonce = f.client().state().nonce;
    executor(
        f,
        "unwind",
        (actions.clone(), nonce, deadline).into_val(&f.e),
    )
}
fn repay(f: &Fixture, amount: i128) -> Result<(), soroban_sdk::Error> {
    executor(f, "repay", (f.xlm.clone(), amount).into_val(&f.e))
}
/// The user's withdraw of `amount`, with the user's exact authorization.
fn withdraw(f: &Fixture, amount: i128) -> Result<(), soroban_sdk::Error> {
    let args: Vec<Val> = (amount, &f.user, &f.user, &f.user).into_val(&f.e);
    f.auth(&f.user, "withdraw", args.clone());
    call(f, "withdraw", args)
}
/// The admin's `configure` with its exact authorization.
fn configure(f: &Fixture, config: &Config) -> Result<(), soroban_sdk::Error> {
    f.auth(&f.admin, "configure", (config.clone(),).into_val(&f.e));
    call(f, "configure", (config.clone(),).into_val(&f.e))
}
/// What the last top-level call did, read right after it (any later call, a view included, replaces it): the data of
/// the vault's `position` and `unwind` events, the requests of each pool `submit`, and the pool functions called.
struct Seen {
    positions: std::vec::Vec<ScVal>,
    unwinds: std::vec::Vec<ScVal>,
    submits: std::vec::Vec<ScVal>,
    pool: std::vec::Vec<std::string::String>,
}
fn seen(f: &Fixture) -> Seen {
    let events = |name: &str| {
        let topic = ScVal::try_from_val(&f.e, &soroban_sdk::Symbol::new(&f.e, name)).unwrap();
        f.e.events()
            .all()
            .filter_by_contract(&f.vault)
            .events()
            .iter()
            .filter_map(|event| {
                let ContractEventBody::V0(body) = &event.body;
                (body.topics.first() == Some(&topic)).then(|| body.data.clone())
            })
            .collect()
    };
    let calls = invoked(&f.e, &f.pool);
    Seen {
        positions: events("position"),
        unwinds: events("unwind"),
        submits: calls
            .iter()
            .filter(|(name, _)| name == "submit")
            .map(|(_, args)| match args {
                ScVal::Vec(Some(v)) => v[3].clone(),
                _ => panic!("submit takes four arguments"),
            })
            .collect(),
        pool: calls.into_iter().map(|(name, _)| name).collect(),
    }
}
fn position(f: &Fixture, kind: u32, asset: &Address, amount: i128, before: &Positions) -> ScVal {
    let after = pool(f).get_positions(&f.vault);
    let data: Val = (kind, asset.clone(), amount, before.clone(), after).into_val(&f.e);
    ScVal::try_from_val(&f.e, &data).unwrap()
}
fn requests(f: &Fixture, list: &[(u32, &Address, i128)]) -> ScVal {
    let mut v = Vec::<Val>::new(&f.e);
    for (kind, asset, amount) in list {
        v.push_back(
            pinned::pool::Request {
                request_type: *kind,
                address: (*asset).clone(),
                amount: *amount,
            }
            .into_val(&f.e),
        );
    }
    ScVal::try_from_val(&f.e, &v.to_val()).unwrap()
}
fn health(f: &Fixture) -> (i128, i128) {
    f.e.as_contract(&f.vault, || crate::blend::health(&f.e))
}
fn has_auction(f: &Fixture) -> bool {
    blend(f).try_get_auction(&0, &f.vault).is_ok()
}
/// The pool's own errors in the last top-level call: the `Error(Contract, code)` topics of the host's diagnostic events
/// from the pool's frames. A vault that maps the pool's refusal to `Liquidity` returns only that; this shows which
/// refusal it was.
fn pool_errors(f: &Fixture) -> std::vec::Vec<u32> {
    use soroban_sdk::xdr::{ScAddress, ScError};
    let ScVal::Address(ScAddress::Contract(id)) =
        ScVal::try_from_val(&f.e, &f.pool.to_val()).unwrap()
    else {
        panic!("not a contract address");
    };
    let mut out = std::vec::Vec::new();
    for h in f.e.host().get_diagnostic_events().unwrap().0.iter() {
        let ContractEventBody::V0(body) = &h.event.body;
        if h.event.contract_id.as_ref() == Some(&id) {
            for t in body.topics.iter() {
                if let ScVal::Error(ScError::Contract(code)) = t {
                    if !out.contains(code) {
                        out.push(*code);
                    }
                }
            }
        }
    }
    out
}

/// The vault on the pinned pool with equity 10,000 USDC (the seed and 9,000 of the user's), and the turnover and loss
/// windows used up by two counted `execute`s, then exceeded by a withdraw of 1,000 USDC, which lowers the window's
/// equity to 9,000 (9.1) and so both limits below what the window holds:
///
/// 1. the short: 4,500 USDC of collateral, 2,400 XLM borrowed and sold for the Reserve asset at the mark, and 1 USDC
///    into the Reserve asset (a plan must bring the book nearer the target): turnover 9,301;
/// 2. after the admin sets `max_loss_bps` to 3 (3 USDC on this equity): `supply` USDC supplied to the pool (with a
///    target whose `yield_bps` allows it) and 699 - `supply` USDC into the Reserve asset filled 3 USDC short: turnover
///    699 and loss 3.
fn used_up(supply: i128) -> Fixture {
    let f = Fixture::blend();
    let c = f.client();
    f.deposit(SEED_ASSETS * 9);
    assert_eq!(c.total_assets(), 10_000 * U);
    let (usdc, xlm, reserve) = (&f.usdc, &f.xlm, &f.reserve);
    let mut open = vec![&f.e];
    for _ in 0..3 {
        open.push_back(Action::Collateral(usdc.clone(), 1_500 * U));
    }
    for _ in 0..2 {
        open.push_back(Action::Borrow(xlm.clone(), 1_200 * U));
    }
    for _ in 0..2 {
        open.push_back(swap(&f, xlm, reserve, 1_200 * U, 1_188 * U));
    }
    open.push_back(swap(&f, usdc, reserve, U, U * 99 / 100));
    execute(&f, open, 0).unwrap();
    let mut config = c.config();
    config.max_loss_bps = 3;
    configure(&f, &config).unwrap();
    let mut second = vec![&f.e];
    if supply > 0 {
        second.push_back(Action::Supply(usdc.clone(), supply));
    }
    let amount = 699 * U - supply;
    second.push_back(swap(&f, usdc, reserve, amount, amount * 99 / 100));
    fill(&f, Some(amount - 3 * U));
    execute(&f, second, if supply > 0 { 120 } else { 0 }).unwrap();
    fill(&f, None);
    withdraw(&f, 1_000 * U).unwrap();
    let s = c.state();
    assert_eq!(
        (s.turnover, s.loss, s.window_equity),
        (10_000 * U, 3 * U, 9_000 * U)
    );
    let p = pool(&f).get_positions(&f.vault);
    assert_eq!(p.collateral.get(1), Some(4_500 * U));
    assert_eq!(p.liabilities.get(0), Some(2_400 * U));
    assert_eq!(p.supply.get(1), (supply > 0).then_some(supply));
    // Both limits are now below what the window holds: a counted call that adds nothing would still be refused.
    let base = s.window_equity.min(c.total_assets());
    assert!(s.turnover > base * i128::from(c.config().max_turnover_bps) / BPS);
    assert!(s.loss > base * 3 / BPS);
    f
}
/// A close of the short: a buy-back of `xlm` XLM for as much USDC at the mark, its Repay, and a Release of `release`
/// USDC of collateral.
fn close(f: &Fixture, xlm: i128, release: i128) -> Vec<Action> {
    vec![
        &f.e,
        swap(f, &f.usdc, &f.xlm, xlm, (xlm * 99 + 99) / 100),
        Action::Repay(f.xlm.clone(), xlm),
        Action::Release(f.usdc.clone(), release),
    ]
}

#[test]
fn an_exempt_unwind_flattens_the_short_with_the_window_used_up() {
    let f = used_up(0);
    let c = f.client();
    // A counted call is refused.
    let tiny = vec![&f.e, swap(&f, &f.usdc, &f.reserve, U, U * 99 / 100)];
    assert_eq!(execute(&f, tiny, 0), Err(Error::Limit.into()));
    // `max_leg_bps` (20%) of equity 8,997 bounds each leg at 1,799.4 USDC: the debt of 2,400 is bought back and
    // repaid in two legs of 1,200 each and the collateral of 4,500 released in three of 1,500, in three calls.
    let equity = c.total_assets();
    assert_eq!(equity, 8_997 * U);
    let leg = equity * i128::from(c.config().max_leg_bps) / BPS;
    assert!((1_500 * U..2_400 * U).contains(&leg));
    let plans = [
        close(&f, 1_200 * U, 1_500 * U),
        close(&f, 1_200 * U, 1_500 * U),
        vec![&f.e, Action::Release(f.usdc.clone(), 1_500 * U)],
    ];
    for (i, plan) in plans.iter().enumerate() {
        let before = c.state();
        unwind(&f, plan, u64::MAX).unwrap();
        let data: Val = (before.nonce, equity, equity).into_val(&f.e);
        assert_eq!(
            seen(&f).unwinds,
            std::vec![ScVal::try_from_val(&f.e, &data).unwrap()]
        );
        assert_eq!(
            c.state(),
            State {
                nonce: before.nonce + 1,
                last_execution: f.e.ledger().sequence(),
                ..before.clone()
            },
            "call {i}"
        );
        assert_eq!(c.total_assets(), equity);
        f.advance(0, 1);
    }
    assert!(c
        .holdings()
        .iter()
        .all(|h| h.debt == 0 && h.collateral == 0));
    let p = pool(&f).get_positions(&f.vault);
    assert!(p.collateral.is_empty() && p.liabilities.is_empty());
}

#[test]
fn an_unwind_with_a_withdraw_or_a_swap_into_usdc_is_counted_in_full() {
    for case in 0..2 {
        // The withdraw case needs the yield supply: 100 USDC supplied in the second `execute` of `used_up`.
        let f = used_up(if case == 0 { 100 * U } else { 0 });
        let c = f.client();
        let mut plan = close(&f, 1_200 * U, 1_500 * U);
        plan.push_back(if case == 0 {
            Action::Withdraw(f.usdc.clone(), 100 * U)
        } else {
            swap(&f, &f.reserve, &f.usdc, 100 * U, 99 * U)
        });
        let state = c.state();
        let positions = pool(&f).get_positions(&f.vault);
        assert_eq!(unwind(&f, &plan, u64::MAX), Err(Error::Limit.into()));
        assert_eq!(c.state(), state);
        assert_eq!(pool(&f).get_positions(&f.vault), positions);
        // In a fresh window the call passes and counts the turnover of all four legs at the marks (1): 1,200 bought
        // back, 1,200 repaid, 1,500 released and 100 withdrawn or sold.
        f.advance(0, 17_280);
        let equity = c.total_assets();
        unwind(&f, &plan, u64::MAX).unwrap();
        let s = c.state();
        assert_eq!(
            (s.window_ledger, s.window_equity, s.turnover, s.loss),
            (f.e.ledger().sequence(), equity, 4_000 * U, 0)
        );
        assert_eq!(c.total_assets(), equity);
    }
}

#[test]
fn an_exempt_unwind_keeps_the_nonce_deadline_leg_bound_slippage_bound_executor_and_window_roll() {
    let f = used_up(0);
    let c = f.client();
    let state = c.state();
    let positions = pool(&f).get_positions(&f.vault);
    let unchanged = || {
        assert_eq!(c.state(), state);
        assert_eq!(pool(&f).get_positions(&f.vault), positions);
    };
    let plan = close(&f, 1_200 * U, 1_500 * U);
    let nonce = state.nonce;
    // A wrong nonce, and a passed deadline.
    let args: Vec<Val> = (plan.clone(), nonce + 1, u64::MAX).into_val(&f.e);
    assert_eq!(executor(&f, "unwind", args), Err(Error::Replay.into()));
    unchanged();
    let passed = f.e.ledger().timestamp() - 1;
    assert_eq!(unwind(&f, &plan, passed), Err(Error::Expired.into()));
    unchanged();
    // A buy-back one unit above `max_leg_bps` of equity (and within the debt shortfall of 2,400).
    let leg = c.total_assets() * i128::from(c.config().max_leg_bps) / BPS;
    let above = close(&f, leg + 1, 1_500 * U);
    assert_eq!(unwind(&f, &above, u64::MAX), Err(Error::Limit.into()));
    unchanged();
    // A buy-back filled one unit below its minimum, and one whose minimum is one unit below the bound of
    // `max_slippage_bps` (1%) on the marks.
    let mut low = plan.clone();
    let floor = 1_200 * U * 99 / 100;
    fill(&f, Some(floor - 1));
    assert_eq!(unwind(&f, &low, u64::MAX), Err(Error::Slippage.into()));
    unchanged();
    fill(&f, Some(floor));
    low.set(0, swap(&f, &f.usdc, &f.xlm, 1_200 * U, floor - 1));
    assert_eq!(unwind(&f, &low, u64::MAX), Err(Error::Slippage.into()));
    unchanged();
    fill(&f, None);
    // A caller other than the executor.
    let args: Vec<Val> = (plan.clone(), nonce, u64::MAX).into_val(&f.e);
    f.auth(&f.user, "unwind", args.clone());
    refused(&f.e, call(&f, "unwind", args), &f.executor);
    unchanged();
    // After 17,280 ledgers the window rolls as for a counted call (equity at the call, counters at zero), and the
    // exempt call then adds nothing to it. Its buy-back is exactly `max_leg_bps` of equity.
    f.advance(0, 17_280);
    let equity = c.total_assets();
    unwind(&f, &close(&f, leg, 1_500 * U), u64::MAX).unwrap();
    let sequence = f.e.ledger().sequence();
    assert_eq!(
        c.state(),
        State {
            nonce: nonce + 1,
            last_execution: sequence,
            window_ledger: sequence,
            window_equity: equity,
            turnover: 0,
            loss: 0,
            ..state
        }
    );
}

#[test]
fn a_compromised_executor_loses_at_most_the_slippage_bound_per_exempt_close_until_each_of_two_windows_stops_the_reopen(
) {
    let f = Fixture::blend();
    let c = f.client();
    f.deposit(SEED_ASSETS * 9);
    let start = c.total_assets();
    assert_eq!(start, 10_000 * U);
    let config = c.config();
    let slippage = i128::from(config.max_slippage_bps);
    // The short: 3,000 USDC of collateral, 1,485 XLM borrowed and sold for the Reserve asset: turnover 5,971.
    let debt = 1_485 * U;
    let reopen = |collateral: bool| {
        let mut actions = vec![&f.e];
        if collateral {
            actions.push_back(Action::Collateral(f.usdc.clone(), 1_500 * U));
            actions.push_back(Action::Collateral(f.usdc.clone(), 1_500 * U));
        }
        actions.push_back(Action::Borrow(f.xlm.clone(), debt));
        actions.push_back(swap(&f, &f.xlm, &f.reserve, debt, debt * 99 / 100));
        actions.push_back(swap(&f, &f.usdc, &f.reserve, U, U * 99 / 100));
        actions
    };
    execute(&f, reopen(true), 0).unwrap();
    assert_eq!(c.state().turnover, 5_971 * U);
    // Each close buys the whole debt back at the worst fill the bound accepts: 1,500 USDC paid for 1,485 XLM worth
    // 1,485 at the mark (1% of what is paid), then repays it. It keeps the collateral: a re-open then costs the least
    // turnover (2,971: the borrow, its sale and 1 USDC), which is the executor's cheapest loop.
    let paid = 1_500 * U;
    let worst = paid * (BPS - slippage) / BPS;
    assert_eq!(worst, debt);
    let buy_back = |minimum: i128| {
        vec![
            &f.e,
            swap(&f, &f.usdc, &f.xlm, paid, minimum),
            Action::Repay(f.xlm.clone(), debt),
        ]
    };
    let mut closes = std::vec::Vec::new();
    for window in 0..2 {
        if window == 1 {
            // Each close pays 1,500 USDC from spot and the re-opens sell into the Reserve asset, so spot falls by 1,501
            // a cycle: 3,998 is left, which runs out (the token's `BalanceError`) before the second window does. A user
            // deposits 1,000 USDC. The next window: the re-open is counted again from zero, and the loop resumes.
            assert_eq!(c.liquid_assets(), 3_998 * U);
            f.deposit(1_000 * U);
            f.advance(0, 17_280);
            let equity = c.total_assets();
            execute(&f, reopen(false), 0).unwrap();
            let s = c.state();
            assert_eq!(
                (s.window_equity, s.turnover, s.loss),
                (equity, 2_971 * U, 0)
            );
        }
        let mut n = 0;
        loop {
            let state = c.state();
            // A fill one unit worse, and a minimum one unit below the bound, revert.
            fill(&f, Some(worst - 1));
            assert_eq!(
                unwind(&f, &buy_back(worst), u64::MAX),
                Err(Error::Slippage.into())
            );
            fill(&f, Some(worst));
            assert_eq!(
                unwind(&f, &buy_back(worst - 1), u64::MAX),
                Err(Error::Slippage.into())
            );
            assert_eq!(c.state(), state);
            let before = c.total_assets();
            unwind(&f, &buy_back(worst), u64::MAX).unwrap();
            n += 1;
            let lost = before - c.total_assets();
            // The equity lost is at most `max_slippage_bps` of the USDC paid, plus one unit of rounding; measured on the
            // value bought back (the XLM at the mark), the same loss is slippage / (1 - slippage) of it, here above 1%.
            assert!(lost <= paid * slippage / BPS + 1);
            assert_eq!(lost, paid - worst);
            assert!(lost * BPS > worst * slippage);
            let s = c.state();
            assert_eq!((s.turnover, s.loss), (state.turnover, state.loss));
            assert!(c.holdings().iter().all(|h| h.debt == 0));
            f.advance(0, 1);
            fill(&f, None);
            // The re-open is counted, and refused once the window cannot take its turnover.
            let state = c.state();
            match execute(&f, reopen(false), 0) {
                Ok(()) => assert_eq!(c.state().turnover, state.turnover + 2_971 * U),
                Err(err) => {
                    assert_eq!(err, Error::Limit.into());
                    assert_eq!(c.state(), state);
                    break;
                }
            }
        }
        closes.push(n);
        if window == 0 {
            assert_eq!(start - c.total_assets(), 30 * U);
        }
    }
    // Two closes in the first window (30 USDC, 30 bps of the starting equity) and three in the second, where the
    // window starts with the re-open: 75 USDC in all, none of it in the loss window. Across windows only the turnover
    // window, the debt cycle and the USDC held bound the loss.
    assert_eq!(closes, [2, 3]);
    assert_eq!(start + 1_000 * U - c.total_assets(), 75 * U);
    assert_eq!(c.state().loss, 0);
}

/// Equity 10,000 USDC; a short opened by `execute`: 3,800 USDC of collateral, 1,500 XLM borrowed, 1,000 of it sold
/// for the Reserve asset and 500 held. Then the XLM price of the oracle (the vault's mark and the pool's price) moves
/// from 1 to 1.9: the pool's collateral base 0.95 x 3,800 = 3,610 is below its liability base 1,500 x 1.9 / 0.75 =
/// 3,800, so the position may be liquidated (pool/src/auctions/user_liquidation_auction.rs:51-53). The third account
/// opens a liquidation auction of 50% of the XLM debt against the USDC collateral through the pool's `new_auction`,
/// which needs no authorization (pool/src/contract.rs:564-578): 50% leaves the health factor the pool estimates
/// between the 1.03 and 1.15 it requires (user_liquidation_auction.rs:192-201).
fn under_water() -> Fixture {
    let f = Fixture::blend();
    f.deposit(SEED_ASSETS * 9);
    let (usdc, xlm) = (&f.usdc, &f.xlm);
    let open = vec![
        &f.e,
        Action::Collateral(usdc.clone(), 1_900 * U),
        Action::Collateral(usdc.clone(), 1_900 * U),
        Action::Borrow(xlm.clone(), 1_500 * U),
        swap(&f, xlm, &f.reserve, 1_000 * U, 990 * U),
        swap(&f, usdc, &f.reserve, U, U * 99 / 100),
    ];
    execute(&f, open, 0).unwrap();
    f.mark(xlm, PRICE_SCALE * 19 / 10, true);
    let (collateral, debt) = health(&f);
    assert_eq!(collateral, 3_610 * PRICE_SCALE);
    assert_eq!(debt, 3_800 * PRICE_SCALE);
    assert!(!has_auction(&f));
    let auction = blend(&f).new_auction(
        &0,
        &f.vault,
        &vec![&f.e, xlm.clone()],
        &vec![&f.e, usdc.clone()],
        &50,
    );
    assert_eq!(auction.block, f.e.ledger().sequence() + 1);
    // Bid: 50% of the 1,500 XLM d-tokens. Lot: the share of the USDC b-tokens worth that debt at 1.9 with the incentive
    // 1 + (1 - 0.95 / (1 / 0.75)) / 2 = 1.14375 (user_liquidation_auction.rs:119-139): 750 x 1.9 x 1.14375 = 1,629.84375.
    assert_eq!(auction.bid.get(xlm.clone()), Some(750 * U));
    assert_eq!(auction.lot.get(usdc.clone()), Some(16_298_437_500));
    assert!(has_auction(&f));
    f
}

#[test]
fn an_open_auction_refuses_a_release_health_refuses_a_spot_exit_and_a_repay_with_request_9_deletes_it(
) {
    let f = under_water();
    let c = f.client();
    let auction = blend(&f).get_auction(&0, &f.vault);
    let spot = c.liquid_assets();
    // A withdraw that needs a release: the auction refuses it. The vault sends the submit, the pool refuses it with
    // `AuctionInProgress` (pool/src/pool/submit.rs:170-177), and the vault maps that to `Liquidity`.
    assert_eq!(withdraw(&f, spot + 100 * U), Err(Error::Liquidity.into()));
    assert_eq!(
        seen(&f).submits,
        std::vec![requests(&f, &[(3, &f.usdc, 100 * U)])]
    );
    assert_eq!(pool_errors(&f), [AUCTION_IN_PROGRESS]);
    // A withdraw from spot: health refuses it, not the auction. No pool request is sent, so the pool refuses nothing;
    // the vault's health check after the payout (step 4 of design 2.1) finds 3,610 / 3,800 below its floor of 1.25,
    // and the debt bound would not refuse it (debt 2,850 of equity 9,000 left).
    assert_eq!(withdraw(&f, 100 * U), Err(Error::Liquidity.into()));
    assert!(seen(&f).submits.is_empty());
    assert!(pool_errors(&f).is_empty());
    let (collateral, debt) = health(&f);
    assert!(collateral * BPS < debt * i128::from(c.config().min_health_bps));
    assert!(c.total_assets() - 100 * U > 2 * 2_850 * U);
    assert_eq!(c.max_withdraw(&f.user), 0);
    // With the price back at 1 and the auction still open, health is 3,610 / 2,000, above the floor: the same withdraw
    // from spot passes, and the one that needs a release is still refused by the auction. The price then moves back.
    f.mark(&f.xlm, PRICE_SCALE, true);
    assert!(has_auction(&f));
    withdraw(&f, 100 * U).unwrap();
    assert!(seen(&f).submits.is_empty());
    let spot = c.liquid_assets();
    assert_eq!(withdraw(&f, spot + 100 * U), Err(Error::Liquidity.into()));
    assert_eq!(pool_errors(&f), [AUCTION_IN_PROGRESS]);
    f.mark(&f.xlm, PRICE_SCALE * 19 / 10, true);
    // An `execute` with a pool leg reverts with the pool's error.
    let leg = vec![
        &f.e,
        Action::Collateral(f.usdc.clone(), 100 * U),
        swap(&f, &f.usdc, &f.reserve, U, U * 99 / 100),
    ];
    assert_eq!(execute(&f, leg, 0), Err(pool_error(AUCTION_IN_PROGRESS)));
    // A Repay too small to bring the health factor to 1.0000100 (submit.rs:186-195): 50 XLM leaves 3,610 against
    // 1,450 x 1.9 / 0.75 = 3,673.3. The request 9 is sent and the pool refuses the whole submit; the auction stays.
    assert_eq!(repay(&f, 50 * U), Err(pool_error(INVALID_HF)));
    assert_eq!(blend(&f).get_auction(&0, &f.vault), auction);
    // With the pool on ice (the admin's `set_status(2)`, pool/src/pool/status.rs:91-97, open while less than 75% of
    // the backstop is queued) the pool refuses request 9 (pool/src/pool/pool.rs:75-82); back to active
    // (status.rs:80-90) the same Repay passes.
    f.e.mock_all_auths();
    blend(&f).set_status(&2);
    assert_eq!(blend(&f).get_config().status, 2);
    assert_eq!(repay(&f, 500 * U), Err(pool_error(INVALID_POOL_STATUS)));
    assert_eq!(blend(&f).get_auction(&0, &f.vault), auction);
    f.e.mock_all_auths();
    blend(&f).set_status(&0);
    assert_eq!(blend(&f).get_config().status, 0);
    // The Repay of the 500 XLM held: one submit with request 9, then the Repay, and two `position` events with the
    // positions before and after that submit. The health factor is then 3,610 / (1,000 x 1.9 / 0.75) = 1.425, above
    // the vault's floor of 1.25 too.
    let before = pool(&f).get_positions(&f.vault);
    repay(&f, 500 * U).unwrap();
    let got = seen(&f);
    assert_eq!(
        got.submits,
        std::vec![requests(&f, &[(9, &f.xlm, 0), (5, &f.xlm, 500 * U)])]
    );
    assert_eq!(
        got.positions,
        std::vec![
            position(&f, 9, &f.xlm, 0, &before),
            position(&f, 5, &f.xlm, 500 * U, &before)
        ]
    );
    assert_eq!(
        pool(&f).get_positions(&f.vault).liabilities.get(0),
        Some(1_000 * U)
    );
    assert!(!has_auction(&f));
    let (collateral, debt) = health(&f);
    assert!(collateral * BPS / debt > 14_240);
    // The vault's exits work again.
    withdraw(&f, 100 * U).unwrap();
}

/// `under_water` with the price put back at 1 (design-stage-2.md 8.3): the auction opened under water stays open,
/// and the vault's health is 0.95 x 3,800 / (1,500 / 0.75) = 1.805, above its floor of 1.25. Equity 10,000; spot USDC
/// 6,199 (10,000 less 3,800 of collateral and 1 into the Reserve asset), below the user's claim of 9,000.
fn recovered() -> Fixture {
    let f = under_water();
    f.mark(&f.xlm, PRICE_SCALE, true);
    assert!(has_auction(&f));
    assert_eq!(health(&f), (3_610 * PRICE_SCALE, 2_000 * PRICE_SCALE));
    let c = f.client();
    assert_eq!(
        (c.total_assets(), c.liquid_assets()),
        (10_000 * U, 6_199 * U)
    );
    f
}

#[test]
fn max_withdraw_counts_no_release_while_an_auction_stays_open_after_health_recovers() {
    let f = recovered();
    let c = f.client();
    let spot = c.liquid_assets();
    // Without the auction the debt bound would bind: 10,000 - 1,500 x 10,000 / 5,000 - 1 unit (b_rate is 10^12), above
    // spot; the health floor would allow a release of (3,610 - 2,500) / 0.95 = 1,168.4 USDC.
    let debt_bound = 10_000 * U - 1_500 * U * BPS / i128::from(c.config().max_debt_bps) - 1;
    assert_eq!(debt_bound, 7_000 * U - 1);
    // With it, no collateral can be released: `max_withdraw` is what spot allows, and the vault read the auction.
    let max = c.max_withdraw(&f.user);
    let read = invoked(&f.e, &f.pool)
        .iter()
        .any(|(name, _)| name == "get_auction");
    // The returned amount passes, from spot alone.
    withdraw(&f, max).unwrap();
    assert!(seen(&f).submits.is_empty());
    assert_eq!(max, spot);
    assert!(read);
    assert!(has_auction(&f));
    // One unit more needs a release of one unit, which the pool refuses while the auction is open.
    let g = recovered();
    assert_eq!(withdraw(&g, spot + 1), Err(Error::Liquidity.into()));
    assert_eq!(
        seen(&g).submits,
        std::vec![requests(&g, &[(3, &g.usdc, 1)])]
    );
    assert_eq!(pool_errors(&g), [AUCTION_IN_PROGRESS]);
    // Once a third account deletes the auction after 500 ledgers (pool/src/contract.rs:584-590), the release counts
    // again and the debt bound binds.
    let block = blend(&g).get_auction(&0, &g.vault).block;
    g.e.ledger().set_sequence_number(block + 500);
    blend(&g).del_auction(&0, &g.vault);
    assert_eq!(g.client().max_withdraw(&g.user), debt_bound);
    withdraw(&g, debt_bound).unwrap();
    assert_eq!(
        seen(&g).submits,
        std::vec![requests(&g, &[(3, &g.usdc, debt_bound - spot)])]
    );
}

#[test]
fn an_open_auction_is_deleted_by_an_unwind_that_buys_back_from_spot_repays_and_then_releases() {
    let f = under_water();
    let c = f.client();
    // The buy-back is paid from spot USDC: 950 USDC for 500 XLM, at the mark of 1.9. The debt shortfall is 1,500 less
    // the 500 held. The Repay of 900 XLM (1,710 USDC at the mark, below `max_leg_bps` of equity 9,100) carries request
    // 9; the Release after it runs once the auction is gone.
    fill(&f, Some(500 * U));
    let plan = vec![
        &f.e,
        swap(&f, &f.usdc, &f.xlm, 950 * U, 500 * U),
        Action::Repay(f.xlm.clone(), 900 * U),
        Action::Release(f.usdc.clone(), 300 * U),
    ];
    let state = c.state();
    let p0 = pool(&f).get_positions(&f.vault);
    let mut p1 = p0.clone();
    p1.liabilities.set(0, 600 * U);
    unwind(&f, &plan, u64::MAX).unwrap();
    let got = seen(&f);
    assert_eq!(got.unwinds.len(), 1);
    assert_eq!(
        got.submits,
        std::vec![
            requests(&f, &[(9, &f.xlm, 0), (5, &f.xlm, 900 * U)]),
            requests(&f, &[(3, &f.usdc, 300 * U)])
        ]
    );
    let first: Val = (9u32, f.xlm.clone(), 0i128, p0.clone(), p1.clone()).into_val(&f.e);
    let second: Val = (5u32, f.xlm.clone(), 900 * U, p0.clone(), p1.clone()).into_val(&f.e);
    assert_eq!(
        got.positions,
        std::vec![
            ScVal::try_from_val(&f.e, &first).unwrap(),
            ScVal::try_from_val(&f.e, &second).unwrap(),
            position(&f, 3, &f.usdc, 300 * U, &p1)
        ]
    );
    assert!(!has_auction(&f));
    let p = pool(&f).get_positions(&f.vault);
    assert_eq!(
        (p.liabilities.get(0), p.collateral.get(1)),
        (Some(600 * U), Some(3_500 * U))
    );
    let (collateral, debt) = health(&f);
    assert!(collateral * BPS / debt >= 12_500);
    // Exempt: the window's counters are unchanged.
    let s = c.state();
    assert_eq!((s.turnover, s.loss), (state.turnover, state.loss));
    assert_eq!(s.nonce, state.nonce + 1);
}

#[test]
fn a_stale_auction_is_deleted_by_anyone_after_500_ledgers_and_the_vault_works_again() {
    let f = under_water();
    let block = blend(&f).get_auction(&0, &f.vault).block;
    // `del_auction` needs no authorization and refuses an auction younger than 500 ledgers
    // (pool/src/contract.rs:584-590, pool/src/auctions/auction.rs:97-109).
    f.e.ledger().set_sequence_number(block + 499);
    assert_eq!(
        blend(&f).try_del_auction(&0, &f.vault),
        Err(Ok(pool_error(BAD_REQUEST)))
    );
    f.e.ledger().set_sequence_number(block + 500);
    blend(&f).del_auction(&0, &f.vault);
    assert!(!has_auction(&f));
    // The Repay goes alone, and the vault's other calls pass again.
    let before = pool(&f).get_positions(&f.vault);
    repay(&f, 500 * U).unwrap();
    let got = seen(&f);
    assert_eq!(
        got.submits,
        std::vec![requests(&f, &[(5, &f.xlm, 500 * U)])]
    );
    assert_eq!(
        got.positions,
        std::vec![position(&f, 5, &f.xlm, 500 * U, &before)]
    );
    withdraw(&f, 100 * U).unwrap();
    let leg = vec![
        &f.e,
        Action::Collateral(f.usdc.clone(), 100 * U),
        swap(&f, &f.usdc, &f.reserve, U, U * 99 / 100),
    ];
    execute(&f, leg, 0).unwrap();
}

#[test]
fn without_an_auction_a_repay_sends_one_request_after_one_more_pool_call() {
    let f = Fixture::blend();
    f.deposit(SEED_ASSETS * 9);
    f.open(3_000 * U, 1_000 * U, 100 * U);
    let before = pool(&f).get_positions(&f.vault);
    repay(&f, 500 * U).unwrap();
    let got = seen(&f);
    assert_eq!(
        got.submits,
        std::vec![requests(&f, &[(5, &f.xlm, 500 * U)])]
    );
    assert_eq!(
        got.positions,
        std::vec![position(&f, 5, &f.xlm, 500 * U, &before)]
    );
    // The pool calls of `repay`: the auction read is the one call the request adds, and it fails.
    assert_eq!(
        got.pool,
        [
            "get_positions",
            "get_reserve",
            "get_reserve",
            "get_positions",
            "get_reserve",
            "get_auction",
            "submit",
            "get_positions",
            "get_positions",
            "get_reserve",
            "get_reserve",
        ]
    );
    // The same through `unwind`: the Repay of the 500 XLM left.
    let before = pool(&f).get_positions(&f.vault);
    unwind(
        &f,
        &vec![&f.e, Action::Repay(f.xlm.clone(), 500 * U)],
        u64::MAX,
    )
    .unwrap();
    let got = seen(&f);
    assert_eq!(
        got.submits,
        std::vec![requests(&f, &[(5, &f.xlm, 500 * U)])]
    );
    assert_eq!(
        got.positions,
        std::vec![position(&f, 5, &f.xlm, 500 * U, &before)]
    );
}

#[test]
fn borrowing_cannot_be_switched_off_on_the_pinned_pool_while_the_short_is_open() {
    let f = Fixture::blend();
    let c = f.client();
    f.deposit(SEED_ASSETS * 9);
    f.open(3_000 * U, 1_000 * U, 100 * U);
    let on = c.config();
    let mut off = on.clone();
    off.borrowing = false;
    // Collateral and debt, then collateral alone after the debt is repaid from the XLM held.
    assert_eq!(configure(&f, &off), Err(Error::Invalid.into()));
    repay(&f, 1_000 * U).unwrap();
    assert!(pool(&f).get_positions(&f.vault).liabilities.is_empty());
    assert_eq!(configure(&f, &off), Err(Error::Invalid.into()));
    assert_eq!(c.config(), on);
    // `borrowing` true to true reads no position.
    assert_eq!(configure(&f, &on), Ok(()));
    assert!(invoked(&f.e, &f.pool).is_empty());
    let release = vec![
        &f.e,
        Action::Release(f.usdc.clone(), 1_500 * U),
        Action::Release(f.usdc.clone(), 1_500 * U),
    ];
    unwind(&f, &release, u64::MAX).unwrap();
    assert_eq!(configure(&f, &off), Ok(()));
    assert_eq!(c.config(), off);
}

// The buy-back tolerance (design-stage-2.md 3.4): tolerance(x) = floor(x x max_slippage_bps / 10,000). A buy-back may
// receive at most the shortfall plus its tolerance (rule 1); what is bought may exceed the fall of the debt by at most
// that fall's tolerance plus one unit (rule 2).

/// `x`'s tolerance at the stored `max_slippage_bps`.
fn tolerance(f: &Fixture, x: i128) -> i128 {
    x * i128::from(f.client().config().max_slippage_bps) / BPS
}
/// The vault's XLM debt from the pool's raw state: its d-tokens times the reserve's d_rate, rounded up.
fn raw_debt(f: &Fixture) -> i128 {
    let r = pool(f).get_reserve(&f.xlm);
    let d = pool(f)
        .get_positions(&f.vault)
        .liabilities
        .get(r.config.index)
        .unwrap_or(0);
    (d * r.data.d_rate + PRICE_SCALE - 1) / PRICE_SCALE
}
/// The vault's XLM balance, from the token.
fn xlm_held(f: &Fixture) -> i128 {
    TokenClient::new(&f.e, &f.xlm).balance(&f.vault)
}
/// The vault on the pinned pool with equity 10,000 USDC and a short opened by `execute`: 3,000 USDC of collateral and
/// `debt` XLM borrowed and sold for the Reserve asset at the mark, and 1 USDC into the Reserve asset. No XLM is held:
/// the shortfall of a buy-back is the whole debt.
fn sold(debt: i128) -> Fixture {
    let f = Fixture::blend();
    f.deposit(SEED_ASSETS * 9);
    let (usdc, xlm, reserve) = (&f.usdc, &f.xlm, &f.reserve);
    let open = vec![
        &f.e,
        Action::Collateral(usdc.clone(), 1_500 * U),
        Action::Collateral(usdc.clone(), 1_500 * U),
        Action::Borrow(xlm.clone(), debt),
        swap(&f, xlm, reserve, debt, (debt * 99 + 99) / 100),
        swap(&f, usdc, reserve, U, U * 99 / 100),
    ];
    execute(&f, open, 0).unwrap();
    assert_eq!(raw_debt(&f), debt);
    assert_eq!(xlm_held(&f), 0);
    f
}
/// [a buy-back of `paid` USDC for at least `minimum` XLM, a Repay of 1,100 XLM (more than the debt), a Release of the
/// 3,000 USDC of collateral in two legs].
fn flatten(f: &Fixture, paid: i128, minimum: i128) -> Vec<Action> {
    vec![
        &f.e,
        swap(f, &f.usdc, &f.xlm, paid, minimum),
        Action::Repay(f.xlm.clone(), 1_100 * U),
        Action::Release(f.usdc.clone(), 1_500 * U),
        Action::Release(f.usdc.clone(), 1_500 * U),
    ]
}
fn flat(f: &Fixture) -> bool {
    let p = pool(f).get_positions(&f.vault);
    p.liabilities.is_empty()
        && p.collateral.is_empty()
        && f.client()
            .holdings()
            .iter()
            .all(|h| h.debt == 0 && h.collateral == 0)
}

#[test]
fn an_exempt_unwind_flattens_to_zero_in_one_call_when_the_venue_fills_above_the_shortfall_inside_the_tolerance(
) {
    let f = sold(1_000 * U);
    let c = f.client();
    let debt = raw_debt(&f);
    assert_eq!((debt, tolerance(&f, debt)), (1_000 * U, 10 * U));
    // 1,010 USDC paid for at least 1,000 XLM (the slippage bound of 1% on the marks); the venue pays 1,005 XLM.
    let fill_xlm = debt + 5 * U;
    fill(&f, Some(fill_xlm));
    let before = c.state();
    unwind(&f, &flatten(&f, 1_010 * U, 1_000 * U), u64::MAX).unwrap();
    assert!(flat(&f));
    // What is bought beyond the debt stays as spot XLM: 1,005 - 1,000 = 5 XLM.
    assert_eq!(xlm_held(&f), fill_xlm - debt);
    assert_eq!(xlm_held(&f), 5 * U);
    // Exempt: only the nonce and the last execution move.
    assert_eq!(
        c.state(),
        State {
            nonce: before.nonce + 1,
            last_execution: f.e.ledger().sequence(),
            ..before
        }
    );
}

#[test]
fn the_same_flatten_plan_still_flattens_to_zero_after_the_debt_accrues_for_fills_across_the_tolerance(
) {
    // The fill at the bottom, the middle and the top of [debt, debt + tolerance(debt)], the debt read after it accrued.
    for step in 0..3 {
        let f = sold(1_000 * U);
        let c = f.client();
        let plan = flatten(&f, 1_010 * U, 1_000 * U);
        let debt = raw_debt(&f);
        // Thirty days pass (one ledger): the pool's XLM d_rate grows, so the debt read from its raw state does too. The
        // marks of `OracleFixture` are dated at the ledger's time unless set, so they stay fresh.
        f.advance(30 * 86_400, 1);
        let accrued = raw_debt(&f);
        assert!(accrued > debt, "{accrued} > {debt}");
        assert!(pool(&f).get_reserve(&f.xlm).data.d_rate > PRICE_SCALE);
        let fill_xlm = accrued + tolerance(&f, accrued) * step / 2;
        fill(&f, Some(fill_xlm));
        let before = c.state();
        unwind(&f, &plan, u64::MAX).unwrap();
        assert!(flat(&f), "step {step}");
        assert_eq!(xlm_held(&f), fill_xlm - accrued);
        let s = c.state();
        assert_eq!((s.turnover, s.loss), (before.turnover, before.loss));
    }
}

#[test]
fn a_buy_back_filled_at_the_shortfall_plus_its_tolerance_passes_and_one_unit_more_is_limit() {
    // A debt of 1,000 XLM and 99 units: its tolerance is floor(10 XLM + 0.99 unit) = 10 XLM.
    let f = sold(1_000 * U + 99);
    let c = f.client();
    let debt = raw_debt(&f);
    let tol = tolerance(&f, debt);
    assert_eq!(tol, 10 * U);
    assert_ne!(debt * i128::from(c.config().max_slippage_bps) % BPS, 0);
    let plan = flatten(&f, 1_010 * U, 1_000 * U);
    let state = c.state();
    let positions = pool(&f).get_positions(&f.vault);
    // One unit above: rule 2 alone would take it (bought debt + tol + 1, repaid debt), so rule 1 refuses it.
    fill(&f, Some(debt + tol + 1));
    assert_eq!(unwind(&f, &plan, u64::MAX), Err(Error::Limit.into()));
    assert_eq!(c.state(), state);
    assert_eq!(pool(&f).get_positions(&f.vault), positions);
    fill(&f, Some(debt + tol));
    unwind(&f, &plan, u64::MAX).unwrap();
    assert!(flat(&f));
    assert_eq!(xlm_held(&f), tol);
}

#[test]
fn a_partial_close_passes_with_the_purchase_at_the_repayment_plus_its_tolerance_plus_one_and_is_limit_one_unit_above(
) {
    let f = sold(1_000 * U + 99);
    let c = f.client();
    let debt = raw_debt(&f);
    // A Repay of 500 XLM: its tolerance is 5 XLM, so at most 505 XLM and one unit may be bought.
    let repay = 500 * U;
    let bound = repay + tolerance(&f, repay) + 1;
    assert_eq!(bound, 505 * U + 1);
    // Rule 1 takes both fills below (`bound` and `bound + 1`): they are at most the shortfall plus its tolerance.
    assert!(bound < debt + tolerance(&f, debt));
    let plan = vec![
        &f.e,
        swap(&f, &f.usdc, &f.xlm, 510 * U, 505 * U),
        Action::Repay(f.xlm.clone(), repay),
    ];
    let state = c.state();
    let positions = pool(&f).get_positions(&f.vault);
    fill(&f, Some(bound + 1));
    assert_eq!(unwind(&f, &plan, u64::MAX), Err(Error::Limit.into()));
    assert_eq!(c.state(), state);
    assert_eq!(pool(&f).get_positions(&f.vault), positions);
    fill(&f, Some(bound));
    unwind(&f, &plan, u64::MAX).unwrap();
    assert_eq!(raw_debt(&f), debt - repay);
    assert_eq!(xlm_held(&f), bound - repay);
}

#[test]
fn with_the_debt_asset_held_at_or_above_the_debt_a_buy_back_of_any_size_is_limit() {
    let f = Fixture::blend();
    let c = f.client();
    f.deposit(SEED_ASSETS * 9);
    // 1,000 XLM borrowed and held.
    f.open(3_000 * U, 1_000 * U, 100 * U);
    assert_eq!((raw_debt(&f), xlm_held(&f)), (1_000 * U, 1_000 * U));
    for above in [false, true] {
        if above {
            f.donate(&f.xlm, 1);
        }
        // A buy-back of one unit and one of 1,000 USDC, each with the Repay of the whole debt, which rule 2 would take.
        for (paid, minimum) in [(1, 1), (1_000 * U, 990 * U)] {
            let state = c.state();
            let positions = pool(&f).get_positions(&f.vault);
            let plan = vec![
                &f.e,
                swap(&f, &f.usdc, &f.xlm, paid, minimum),
                Action::Repay(f.xlm.clone(), 1_000 * U),
            ];
            assert_eq!(
                unwind(&f, &plan, u64::MAX),
                Err(Error::Limit.into()),
                "above {above}, paid {paid}"
            );
            assert_eq!(c.state(), state);
            assert_eq!(pool(&f).get_positions(&f.vault), positions);
        }
    }
}

#[test]
fn with_max_slippage_bps_zero_a_fill_one_unit_above_the_shortfall_is_limit() {
    let f = sold(1_000 * U);
    let c = f.client();
    let mut config = c.config();
    config.max_slippage_bps = 0;
    configure(&f, &config).unwrap();
    let debt = raw_debt(&f);
    assert_eq!(tolerance(&f, debt), 0);
    // With no slippage the minimum must be worth what is paid: 1,000 USDC for at least 1,000 XLM.
    let plan = flatten(&f, debt, debt);
    let state = c.state();
    let positions = pool(&f).get_positions(&f.vault);
    // One unit above the shortfall: rule 2 alone would take it (debt + 1 bought, debt repaid, one unit allowed).
    fill(&f, Some(debt + 1));
    assert_eq!(unwind(&f, &plan, u64::MAX), Err(Error::Limit.into()));
    assert_eq!(c.state(), state);
    assert_eq!(pool(&f).get_positions(&f.vault), positions);
    // The exact fill passes: the swap itself is possible at zero slippage.
    fill(&f, Some(debt));
    unwind(&f, &plan, u64::MAX).unwrap();
    assert!(flat(&f));
    assert_eq!(xlm_held(&f), 0);
}

#[test]
fn a_buy_back_with_no_debt_repaid_is_limit_even_of_one_unit() {
    let f = sold(1_000 * U);
    let c = f.client();
    let state = c.state();
    let positions = pool(&f).get_positions(&f.vault);
    // One unit bought and a Release, which raises spot USDC: the call reduces, but repays nothing.
    let release = Action::Release(f.usdc.clone(), 100 * U);
    let plan = vec![&f.e, swap(&f, &f.usdc, &f.xlm, 1, 1), release.clone()];
    assert_eq!(unwind(&f, &plan, u64::MAX), Err(Error::Limit.into()));
    assert_eq!(c.state(), state);
    assert_eq!(pool(&f).get_positions(&f.vault), positions);
    // The Release alone passes.
    unwind(&f, &vec![&f.e, release], u64::MAX).unwrap();
}

#[test]
fn an_exempt_buy_back_paid_with_the_reserve_asset_passes_with_the_window_used_up() {
    let f = used_up(0);
    let c = f.client();
    // The Reserve asset held (the XLM and USDC sold into it) pays the buy-back of 1,200 XLM at the mark, at most 1%
    // short. Its output is XLM, not USDC: with a Repay and a Release, every leg is exempt.
    let reserve = || TokenClient::new(&f.e, &f.reserve).balance(&f.vault);
    let (usdc, held) = (c.liquid_assets(), reserve());
    assert!(held >= 1_200 * U);
    let plan = vec![
        &f.e,
        swap(&f, &f.reserve, &f.xlm, 1_200 * U, 1_188 * U),
        Action::Repay(f.xlm.clone(), 1_200 * U),
        Action::Release(f.usdc.clone(), 1_500 * U),
    ];
    let before = c.state();
    unwind(&f, &plan, u64::MAX).unwrap();
    assert_eq!(
        c.state(),
        State {
            nonce: before.nonce + 1,
            last_execution: f.e.ledger().sequence(),
            ..before
        }
    );
    // The buy-back took Reserve and no USDC; the USDC rose by the Release alone.
    assert_eq!(reserve(), held - 1_200 * U);
    assert_eq!(c.liquid_assets(), usdc + 1_500 * U);
    assert_eq!(raw_debt(&f), 1_200 * U);
    assert_eq!(xlm_held(&f), 0);
}

#[test]
fn a_repay_through_execute_carries_request_9_and_deletes_the_auction() {
    let f = under_water();
    let c = f.client();
    // 380 of the 500 XLM held repaid: 120 XLM stay, worth 228 at 1.9, above 2.5% of equity 9,100 (227.5), the XLM spot
    // floor of `execute`; health 3,610 / (1,120 x 1.9 / 0.75) = 1.272, above the floor of 1.25. A swap of 1 USDC into
    // the Reserve asset brings the book nearer the target (the Repay leaves the net XLM unchanged).
    let before = pool(&f).get_positions(&f.vault);
    let state = c.state();
    let plan = vec![
        &f.e,
        Action::Repay(f.xlm.clone(), 380 * U),
        swap(&f, &f.usdc, &f.reserve, U, U * 99 / 100),
    ];
    execute(&f, plan, 0).unwrap();
    let got = seen(&f);
    assert_eq!(
        got.submits,
        std::vec![requests(&f, &[(9, &f.xlm, 0), (5, &f.xlm, 380 * U)])]
    );
    assert_eq!(
        got.positions,
        std::vec![
            position(&f, 9, &f.xlm, 0, &before),
            position(&f, 5, &f.xlm, 380 * U, &before)
        ]
    );
    assert!(!has_auction(&f));
    assert_eq!(raw_debt(&f), 1_120 * U);
    let (collateral, debt) = health(&f);
    assert!(collateral * BPS / debt >= 12_500);
    // Counted: the Repay at the mark of 1.9 (722) and the swap (1).
    assert_eq!(c.state().turnover, state.turnover + 723 * U);
}

#[test]
fn a_donation_of_the_debt_asset_shrinks_the_shortfall_so_a_mid_range_buy_back_is_limit_and_a_resized_one_passes(
) {
    let f = sold(1_000 * U);
    let c = f.client();
    let debt = raw_debt(&f);
    // Sized for the shortfall of 1,000: a fill in the middle of [1,000, 1,010].
    let sized = debt + tolerance(&f, debt) / 2;
    assert_eq!(sized, 1_005 * U);
    // Anyone sends the vault 8 XLM: the shortfall falls to 992, its tolerance to 9.92, so a buy-back may receive at
    // most 1,001.92.
    f.donate(&f.xlm, 8 * U);
    let shortfall = debt - xlm_held(&f);
    assert_eq!(shortfall, 992 * U);
    assert_eq!(shortfall + tolerance(&f, shortfall), 1_001 * U + 9_200_000);
    let state = c.state();
    let positions = pool(&f).get_positions(&f.vault);
    fill(&f, Some(sized));
    assert_eq!(
        unwind(&f, &flatten(&f, 1_010 * U, 1_000 * U), u64::MAX),
        Err(Error::Limit.into())
    );
    assert_eq!(c.state(), state);
    assert_eq!(pool(&f).get_positions(&f.vault), positions);
    // Re-sized to the middle of the new range, 992 + 4.96: 1,000 USDC paid for at least 990.
    let resized = shortfall + tolerance(&f, shortfall) / 2;
    assert_eq!(resized, 996 * U + 9_600_000);
    fill(&f, Some(resized));
    unwind(&f, &flatten(&f, 1_000 * U, 990 * U), u64::MAX).unwrap();
    assert!(flat(&f));
    assert_eq!(xlm_held(&f), 8 * U + resized - debt);
}
