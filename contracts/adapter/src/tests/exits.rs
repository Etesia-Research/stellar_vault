//! D7-08 through the adapter (design-stage-2.md 2.4, last row; revision specification 12.5, "The rescue"): the pinned
//! DeFindex vault over an Etesia vault on the pinned Blend stack (`Fixture::blend`), with debt open through the vault's
//! own `execute`. Every call under test carries exact authorization entries; `mock_all_auths` is used only inside the
//! fixture's set-up (token minting, the Blend stack) and `Fixture::deposit`/`donate`, which these tests do not call.
use super::*;
use etesia_vault::{
    blend::{PoolClient, Positions},
    testutils::invoked,
    types::Action,
};
use soroban_sdk::{testutils::ContractEvents, xdr::ScVal};

/// One whole token, seven decimals.
const U: i128 = 10_000_000;
/// The pinned DeFindex vault's `StrategyWithdrawError` (vendor/defindex/vault/src/error.rs:54), which its
/// `unwind_from_strategy` returns for any failure of the strategy's `withdraw` (strategies.rs:128-140).
const STRATEGY_WITHDRAW_ERROR: u32 = 142;

/// The pinned Blend stack, the adapter and its DeFindex vault (`stack`), 9,000 USDC of the user's deposited in DeFindex
/// and invested in the adapter (the Etesia vault's equity is then 10,000 USDC, its seed included), then a position
/// opened by the executor through `execute`: `collateral` USDC, `debt` XLM held, `swap` USDC into the Reserve asset.
fn short(collateral: i128, debt: i128, swap: i128) -> (Fixture, Address, Address) {
    short_with_fee(1000, collateral, debt, swap)
}
/// `short`, with the DeFindex vault fee `vault_fee` (`stack_with_fee`).
fn short_with_fee(
    vault_fee: u32,
    collateral: i128,
    debt: i128,
    swap: i128,
) -> (Fixture, Address, Address) {
    let f = Fixture::blend();
    let (a, dfx) = stack_with_fee(&f, vault_fee);
    assert_eq!(deposit(&f, &dfx, 9_000 * U, false), Ok(()));
    assert_eq!(
        rebalance(
            &f,
            &dfx,
            defindex::Instruction::Invest(a.clone(), 9_000 * U)
        ),
        Ok(())
    );
    assert_eq!(f.client().total_assets(), 10_000 * U);
    f.open(collateral, debt, swap);
    let p = positions(&f);
    assert_eq!(p.collateral.get(1).unwrap_or(0), collateral);
    assert_eq!(p.liabilities.get(0).unwrap_or(0), debt);
    (f, a, dfx)
}
fn positions(f: &Fixture) -> Positions {
    PoolClient::new(&f.e, &f.pool).get_positions(&f.vault)
}
/// The `position` events among `events`.
fn released(f: &Fixture, events: &ContractEvents) -> usize {
    let position = ScVal::try_from_val(&f.e, &symbol_short!("position")).unwrap();
    events
        .events()
        .iter()
        .filter(|event| {
            let soroban_sdk::xdr::ContractEventBody::V0(body) = &event.body;
            body.topics.first() == Some(&position)
        })
        .count()
}
/// USDC, Etesia shares and DeFindex shares of the user, the adapter, the DeFindex vault and the Etesia vault, and the
/// Etesia vault's pool position.
fn balances(f: &Fixture, a: &Address, dfx: &Address) -> (std::vec::Vec<i128>, Positions) {
    let shares = defindex::Client::new(&f.e, dfx);
    let mut out = std::vec::Vec::new();
    for id in [&f.user, a, dfx, &f.vault] {
        out.push(usdc(f, id));
        out.push(f.client().balance(id));
        out.push(shares.balance(id));
    }
    (out, positions(f))
}
/// `short(6_000, 2_000, 100)`, inside the health ceiling, then the executor's `repay` of 1,900 XLM from the XLM held:
/// collateral 6,000 USDC, debt 100 XLM, 100 XLM and 3,900 USDC held.
fn thinned() -> (Fixture, Address, Address) {
    thinned_with_fee(1000)
}
/// `thinned`, with the DeFindex vault fee `vault_fee`.
fn thinned_with_fee(vault_fee: u32) -> (Fixture, Address, Address) {
    let (f, a, dfx) = short_with_fee(vault_fee, 6_000 * U, 2_000 * U, 100 * U);
    let amount = 1_900 * U;
    f.auth(&f.executor, "repay", (f.xlm.clone(), amount).into_val(&f.e));
    f.client().repay(&f.xlm, &amount);
    let p = positions(&f);
    assert_eq!(p.collateral.get(1).unwrap(), 6_000 * U);
    assert_eq!(p.liabilities.get(0).unwrap(), 100 * U);
    assert_eq!(TokenClient::new(&f.e, &f.xlm).balance(&f.vault), 100 * U);
    assert_eq!(f.client().liquid_assets(), 3_900 * U);
    (f, a, dfx)
}
/// The emergency manager's (role 0, `f.guardian`) `rescue` of the adapter, with its exact authorization.
fn rescue(f: &Fixture, a: &Address, dfx: &Address) -> Result<(), soroban_sdk::Error> {
    let args: Vec<Val> = (a, &f.guardian).into_val(&f.e);
    let r = run(f, &f.guardian, dfx, "rescue", args.clone(), &[]);
    if r.is_ok() {
        assert_eq!(f.e.auths(), authorized(f, &f.guardian, dfx, "rescue", args));
    }
    r
}
/// Whether the DeFindex vault lists its only strategy, the adapter, as paused (a rescue pauses it).
fn paused(f: &Fixture, dfx: &Address) -> bool {
    let assets = defindex::Client::new(&f.e, dfx).get_assets();
    assets.get(0).unwrap().strategies.get(0).unwrap().paused
}
/// The user's DeFindex withdraw of `shares`: the USDC paid and the Etesia vault's events of the call.
fn withdrawn(f: &Fixture, dfx: &Address, shares: i128) -> (i128, ContractEvents) {
    let before = usdc(f, &f.user);
    assert_eq!(withdraw(f, dfx, shares), Ok(()));
    let events = f.e.events().all().filter_by_contract(&f.vault);
    let args = (shares, vec![&f.e, 0i128], &f.user).into_val(&f.e);
    assert_eq!(f.e.auths(), authorized(f, &f.user, dfx, "withdraw", args));
    (usdc(f, &f.user) - before, events)
}

#[test]
fn a_defindex_withdraw_inside_max_withdraw_passes_from_spot_and_with_a_release() {
    // Collateral 6,000, debt 2,000, spot 3,900: the debt bound leaves the adapter 6,000 less the unit.
    let (f, a, dfx) = short(6_000 * U, 2_000 * U, 100 * U);
    let c = f.client();
    let strategy = AdapterClient::new(&f.e, &a);
    assert_eq!(c.max_withdraw(&a), 6_000 * U - 1);
    assert!(strategy.balance(&dfx) > c.max_withdraw(&a));
    let shares = defindex::Client::new(&f.e, &dfx).balance(&f.user);
    // About 1,000 USDC: paid from the Etesia vault's spot, no pool request.
    let max = c.max_withdraw(&a);
    let spot = c.liquid_assets();
    let (paid, events) = withdrawn(&f, &dfx, shares / 9);
    assert!(paid > 900 * U && paid <= max && paid <= spot);
    assert_eq!(released(&f, &events), 0);
    assert_eq!(c.liquid_assets(), spot - paid);
    // About 3,000 USDC, above the 2,900 of spot left: the Etesia vault releases collateral in one pool request.
    let max = c.max_withdraw(&a);
    let spot = c.liquid_assets();
    let collateral = positions(&f).collateral.get(1).unwrap();
    let (paid, events) = withdrawn(&f, &dfx, shares * 3 / 8);
    assert!(paid > spot && paid <= max, "{paid} {spot} {max}");
    assert_eq!(released(&f, &events), 1);
    assert_eq!(c.liquid_assets(), 0);
    assert_eq!(
        positions(&f).collateral.get(1).unwrap(),
        collateral - (paid - spot)
    );
}

#[test]
fn a_rescue_inside_max_withdraw_returns_all_of_the_strategy_to_the_defindex_vault() {
    // Debt 100 only: the adapter's whole balance is inside `max_withdraw` (its claim binds), and needs a release.
    let (f, a, dfx) = thinned();
    let c = f.client();
    let strategy = AdapterClient::new(&f.e, &a);
    let held = strategy.balance(&dfx);
    assert!(held <= c.max_withdraw(&a));
    assert!(held > c.liquid_assets());
    let before = usdc(&f, &dfx);
    assert_eq!(rescue(&f, &a, &dfx), Ok(()));
    assert_eq!(
        released(&f, &f.e.events().all().filter_by_contract(&f.vault)),
        1
    );
    assert_eq!(usdc(&f, &dfx) - before, held);
    assert_eq!(strategy.balance(&dfx), 0);
    assert!(c.balance(&a) <= 1);
    assert!(paused(&f, &dfx));
}

#[test]
fn a_rescue_above_what_the_vault_pays_reverts_as_a_whole_until_the_executor_frees_usdc() {
    let (f, a, dfx) = short(6_000 * U, 2_000 * U, 100 * U);
    let e = &f.e;
    let c = f.client();
    let strategy = AdapterClient::new(e, &a);
    let held = strategy.balance(&dfx);
    let max = c.max_withdraw(&a);
    assert_eq!(max, 6_000 * U - 1);
    assert!(held > max);
    let before = balances(&f, &a, &dfx);
    // The DeFindex vault's rescue: its `StrategyWithdrawError`, nothing paid in part, the strategy not paused.
    assert_eq!(
        rescue(&f, &a, &dfx),
        Err(soroban_sdk::Error::from_contract_error(
            STRATEGY_WITHDRAW_ERROR
        ))
    );
    assert_eq!(balances(&f, &a, &dfx), before);
    assert!(!paused(&f, &dfx));
    // The adapter itself, called directly by its parent (the DeFindex vault is the invoker, so its `require_auth` holds
    // without any mocked entry; a mocked entry for a contract address would register a mock contract over it):
    // `InsufficientBalance`, nothing paid.
    e.mock_auths(&[]);
    assert_eq!(
        e.as_contract(&dfx, || strategy.try_withdraw(&held, &dfx, &dfx)),
        Err(Ok(StrategyError::InsufficientBalance))
    );
    assert_eq!(balances(&f, &a, &dfx), before);
    assert_eq!(strategy.balance(&dfx), held);
    // The executor repays the XLM debt from the XLM held, in an `unwind` of a new turnover window (17,280 ledgers, no
    // time). Debt closed, the bound goes and the whole balance is payable from spot and collateral.
    f.advance(0, 17_280);
    let actions = vec![
        e,
        Action::Repay(f.xlm.clone(), 1_000 * U),
        Action::Repay(f.xlm.clone(), 1_000 * U),
    ];
    let nonce = c.state().nonce;
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), nonce, u64::MAX).into_val(e),
    );
    c.unwind(&actions, &nonce, &u64::MAX);
    assert!(positions(&f).liabilities.is_empty());
    let held = strategy.balance(&dfx);
    assert!(held <= c.max_withdraw(&a));
    let before = usdc(&f, &dfx);
    assert_eq!(rescue(&f, &a, &dfx), Ok(()));
    assert_eq!(usdc(&f, &dfx) - before, held);
    assert_eq!(strategy.balance(&dfx), 0);
    assert!(paused(&f, &dfx));
}

/// The functions of the adapter and of the Etesia vault that the last top-level call invoked, in order.
fn record(
    f: &Fixture,
    a: &Address,
) -> (
    std::vec::Vec<std::string::String>,
    std::vec::Vec<std::string::String>,
) {
    let names = |id: &Address| invoked(&f.e, id).into_iter().map(|(n, _)| n).collect();
    (names(a), names(&f.vault))
}
fn count(calls: &[std::string::String], name: &str) -> usize {
    calls.iter().filter(|n| *n == name).count()
}

/// The executor's (the DeFindex rebalance manager's) `Unwind` of `amount` from the adapter, with its exact authorization
/// checked when it passes.
fn unwind(f: &Fixture, a: &Address, dfx: &Address, amount: i128) -> Result<(), soroban_sdk::Error> {
    let r = rebalance(f, dfx, defindex::Instruction::Unwind(a.clone(), amount));
    if r.is_ok() {
        let args = (
            &f.executor,
            vec![&f.e, defindex::Instruction::Unwind(a.clone(), amount)],
        );
        let args = args.into_val(&f.e);
        assert_eq!(
            f.e.auths(),
            authorized(f, &f.executor, dfx, "rebalance", args)
        );
    }
    r
}
/// The adapter's `WithdrawEvent`s of the last call, each `(amount, from the DeFindex vault)`.
fn withdrawals(
    f: &Fixture,
    a: &Address,
    dfx: &Address,
    amounts: &[i128],
) -> Vec<(Address, Vec<Val>, Val)> {
    let expected: std::vec::Vec<(&str, Val)> = amounts
        .iter()
        .map(|amount| {
            let event = WithdrawEvent {
                amount: *amount,
                from: dfx.clone(),
            };
            ("withdraw", event.into_val(&f.e))
        })
        .collect();
    events(f, a, &expected)
}

/// The largest amount the Etesia vault's `withdraw` pays the adapter's parent in the state `made` builds, asked of the
/// vault itself (as the adapter, owner and operator) on one copy of that state: `max_withdraw` is conservative by at
/// most one unit, so two units more are refused (a refusal moves nothing) and the vault pays `max_withdraw` or one unit
/// more.
fn most_paid(made: impl Fn() -> (Fixture, Address, Address)) -> i128 {
    let (f, a, dfx) = made();
    let max = f.client().max_withdraw(&a);
    f.e.mock_auths(&[]);
    let pays = |amount: i128| {
        let r =
            f.e.as_contract(&a, || f.client().try_withdraw(&amount, &dfx, &a, &a));
        matches!(r, Ok(Ok(_)))
    };
    assert!(!pays(max + 2));
    if pays(max + 1) {
        max + 1
    } else {
        max
    }
}

#[test]
fn above_what_the_vault_pays_a_defindex_withdraw_and_an_unwind_revert_and_an_unwind_of_the_most_it_pays_passes(
) {
    let made = || short(6_000 * U, 2_000 * U, 100 * U);
    let most = most_paid(made);
    let (f, a, dfx) = made();
    let e = &f.e;
    let c = f.client();
    let strategy = AdapterClient::new(e, &a);
    let held = strategy.balance(&dfx);
    let max = c.max_withdraw(&a);
    // The debt bound binds: 2,000 XLM of debt at one USD needs 4,000 USDC of equity left out of 10,000. The vault pays
    // one unit more than `max_withdraw`, which keeps a unit for the rounding of the release's b-token burn.
    assert_eq!((held, max, most), (9_000 * U, 6_000 * U - 1, 6_000 * U));
    let before = balances(&f, &a, &dfx);
    let refused = Err(soroban_sdk::Error::from_contract_error(
        STRATEGY_WITHDRAW_ERROR,
    ));
    // Every reached call stops at the Etesia vault's `withdraw`, which refuses.
    let stopped = (
        std::vec!["balance".into(), "withdraw".into()],
        std::vec![
            "balance".into(),
            "convert_to_assets".into(),
            "withdraw".into()
        ],
    );
    // The user's withdraw of all their DeFindex shares: about 9,000 USDC, none idle, all asked of the adapter.
    let shares = defindex::Client::new(e, &dfx).balance(&f.user);
    assert_eq!(withdraw(&f, &dfx, shares), refused);
    assert_eq!(record(&f, &a), stopped);
    assert_eq!(balances(&f, &a, &dfx), before);
    // The rebalance manager's `Unwind` of one unit above what the vault pays.
    assert_eq!(unwind(&f, &a, &dfx, most + 1), refused);
    assert_eq!(record(&f, &a), stopped);
    assert_eq!(balances(&f, &a, &dfx), before);
    // What the vault and the adapter answer to it, the adapter called by its parent: the vault's `Liquidity`, the
    // adapter's `InsufficientBalance`.
    refused_by_the_vault(&f, &a, &dfx, most + 1, Error::Liquidity);
    assert_eq!(balances(&f, &a, &dfx), before);
    // The emergency manager's rescue is refused as a whole ...
    assert_eq!(rescue(&f, &a, &dfx), refused);
    assert_eq!(balances(&f, &a, &dfx), before);
    assert!(!paused(&f, &dfx));
    // ... and the fallback, an `Unwind` of the most the vault pays, passes: no fee is locked (no gain since `Invest`).
    let idle = usdc(&f, &dfx);
    assert_eq!(unwind(&f, &a, &dfx, most), Ok(()));
    assert_eq!(
        e.events().all().filter_by_contract(&a),
        withdrawals(&f, &a, &dfx, &[most])
    );
    assert_eq!(usdc(&f, &dfx) - idle, most);
    assert_eq!(strategy.balance(&dfx), held - most);
    assert!(!paused(&f, &dfx));
}

/// The DeFindex vault's fee-distribution events of the last call: topics ("DeFindexVault", `dfees`)
/// (vendor/defindex/vault/src/events.rs:210).
fn distributed(f: &Fixture, dfx: &Address) -> usize {
    let dfees = ScVal::try_from_val(&f.e, &symbol_short!("dfees")).unwrap();
    f.e.events()
        .all()
        .filter_by_contract(dfx)
        .events()
        .iter()
        .filter(|event| {
            let soroban_sdk::xdr::ContractEventBody::V0(body) = &event.body;
            body.topics.get(1) == Some(&dfees)
        })
        .count()
}

/// (DeFindex vault fee in bps, gain, the adapter's balance before, the fee, the adapter's calls, the Etesia vault's
/// calls, and the counts of `balance` and `withdraw` of the adapter and of `convert_to_assets` and `withdraw` of the
/// vault)
type Case = (
    u32,
    i128,
    i128,
    i128,
    &'static [&'static str],
    &'static [&'static str],
    [usize; 4],
);
/// A rescue on `thinned` (its payout needs a release), without and with a gain of 100 USDC donated to the Etesia vault
/// since DeFindex's last report (`Invest`, 9,000): the rescue's report locks 10% of the adapter's gain (DeFindex's
/// vault fee, 1,000 bps) and `distribute_strategy_fees` withdraws it from the adapter before the rescue's own withdraw.
/// With the DeFindex vault created at a fee of 0, the same gain locks nothing: the calls are those without a gain, no
/// fee is paid, no `dfees` event is published and the whole balance, gain included, reaches the DeFindex vault.
#[test]
fn a_rescue_that_distributes_a_locked_fee_passes_with_one_more_adapter_withdraw_and_two_more_valuations_and_none_at_a_fee_of_0(
) {
    const PLAIN: (&[&str], &[&str], [usize; 4]) = (
        &["balance", "balance", "withdraw"],
        &[
            "balance",
            "convert_to_assets",
            "balance",
            "convert_to_assets",
            "withdraw",
            "balance",
            "convert_to_assets",
        ],
        [2, 1, 3, 1],
    );
    let cases: [Case; 3] = [
        (1000, 0, 9_000 * U, 0, PLAIN.0, PLAIN.1, PLAIN.2),
        // The adapter holds 90% of the shares and the Etesia vault's 10% performance fee takes 10% of the gain:
        // 100 x 0.9 x 0.9 = 81 USDC more for the adapter, of which DeFindex locks 8.1.
        (
            1000,
            100 * U,
            9_081 * U,
            81_000_000,
            &["balance", "withdraw", "balance", "withdraw"],
            &[
                "balance",
                "convert_to_assets",
                "withdraw",
                "balance",
                "convert_to_assets",
                "balance",
                "convert_to_assets",
                "withdraw",
                "balance",
                "convert_to_assets",
            ],
            [2, 2, 4, 2],
        ),
        (0, 100 * U, 9_081 * U, 0, PLAIN.0, PLAIN.1, PLAIN.2),
    ];
    for (vault_fee, gain, held, fee, adapter, vault, counts) in cases {
        let (f, a, dfx) = thinned_with_fee(vault_fee);
        let strategy = AdapterClient::new(&f.e, &a);
        if gain > 0 {
            f.donate(&f.usdc, gain);
        }
        assert_eq!(strategy.balance(&dfx), held);
        assert_eq!(f.client().max_withdraw(&a), held);
        let (idle, fees) = (usdc(&f, &dfx), usdc(&f, &f.recipient));
        assert_eq!(rescue(&f, &a, &dfx), Ok(()));
        let (adapter_calls, vault_calls) = record(&f, &a);
        assert_eq!(adapter_calls, adapter, "{vault_fee} {gain}");
        assert_eq!(vault_calls, vault, "{vault_fee} {gain}");
        assert_eq!(
            [
                count(&adapter_calls, "balance"),
                count(&adapter_calls, "withdraw"),
                count(&vault_calls, "convert_to_assets"),
                count(&vault_calls, "withdraw"),
            ],
            counts,
            "{vault_fee} {gain}"
        );
        // One collateral release, by the rescue's own withdraw.
        assert_eq!(
            released(&f, &f.e.events().all().filter_by_contract(&f.vault)),
            1
        );
        // The rescue's `WithdrawEvent`s: the fee first when there is one, then the rest of the balance.
        let amounts = if fee > 0 {
            std::vec![fee, held - fee]
        } else {
            std::vec![held]
        };
        assert_eq!(
            f.e.events().all().filter_by_contract(&a),
            withdrawals(&f, &a, &dfx, &amounts),
            "{vault_fee} {gain}"
        );
        // The rescue publishes DeFindex's `dfees` event when it distributes a fee, and only then.
        assert_eq!(
            distributed(&f, &dfx),
            usize::from(fee > 0),
            "{vault_fee} {gain}"
        );
        // The fee goes to the vault fee receiver and the DeFindex protocol receiver, both `f.recipient` here.
        assert_eq!(usdc(&f, &f.recipient) - fees, fee);
        assert_eq!(usdc(&f, &dfx) - idle, held - fee);
        assert_eq!(strategy.balance(&dfx), 0);
        assert!(paused(&f, &dfx));
    }
}

/// An `Unwind` of 1,000 USDC on `short(6_000, 2_000, 100)` (paid from spot), without and with the same gain, and with
/// the gain at a DeFindex vault fee of 0. The pinned vault's `Unwind` publishes no `dfees` event, even when it
/// distributes a fee (vendor/defindex/vault/src/lib.rs:869).
#[test]
fn an_unwind_that_distributes_a_locked_fee_passes_with_one_more_adapter_withdraw_and_two_more_valuations_and_none_at_a_fee_of_0(
) {
    const PLAIN: (&[&str], &[&str], [usize; 4]) = (
        &["balance", "withdraw"],
        &[
            "balance",
            "convert_to_assets",
            "withdraw",
            "balance",
            "convert_to_assets",
        ],
        [1, 1, 2, 1],
    );
    let cases: [Case; 3] = [
        (1000, 0, 9_000 * U, 0, PLAIN.0, PLAIN.1, PLAIN.2),
        (
            1000,
            100 * U,
            9_081 * U,
            81_000_000,
            &["balance", "withdraw", "withdraw"],
            &[
                "balance",
                "convert_to_assets",
                "withdraw",
                "balance",
                "convert_to_assets",
                "withdraw",
                "balance",
                "convert_to_assets",
            ],
            [1, 2, 3, 2],
        ),
        (0, 100 * U, 9_081 * U, 0, PLAIN.0, PLAIN.1, PLAIN.2),
    ];
    for (vault_fee, gain, held, fee, adapter, vault, counts) in cases {
        let (f, a, dfx) = short_with_fee(vault_fee, 6_000 * U, 2_000 * U, 100 * U);
        let strategy = AdapterClient::new(&f.e, &a);
        if gain > 0 {
            f.donate(&f.usdc, gain);
        }
        assert_eq!(strategy.balance(&dfx), held);
        let (idle, fees) = (usdc(&f, &dfx), usdc(&f, &f.recipient));
        assert_eq!(unwind(&f, &a, &dfx, 1_000 * U), Ok(()));
        let (adapter_calls, vault_calls) = record(&f, &a);
        assert_eq!(adapter_calls, adapter, "{vault_fee} {gain}");
        assert_eq!(vault_calls, vault, "{vault_fee} {gain}");
        assert_eq!(
            [
                count(&adapter_calls, "balance"),
                count(&adapter_calls, "withdraw"),
                count(&vault_calls, "convert_to_assets"),
                count(&vault_calls, "withdraw"),
            ],
            counts,
            "{vault_fee} {gain}"
        );
        assert_eq!(
            released(&f, &f.e.events().all().filter_by_contract(&f.vault)),
            0
        );
        let amounts = if fee > 0 {
            std::vec![fee, 1_000 * U]
        } else {
            std::vec![1_000 * U]
        };
        assert_eq!(
            f.e.events().all().filter_by_contract(&a),
            withdrawals(&f, &a, &dfx, &amounts),
            "{vault_fee} {gain}"
        );
        assert_eq!(distributed(&f, &dfx), 0, "{vault_fee} {gain}");
        assert_eq!(usdc(&f, &f.recipient) - fees, fee);
        assert_eq!(usdc(&f, &dfx) - idle, 1_000 * U);
        assert_eq!(strategy.balance(&dfx), held - fee - 1_000 * U);
        assert!(!paused(&f, &dfx));
    }
}

#[test]
fn with_the_pool_oracle_stale_and_debt_open_withdraw_returns_insufficient_balance_and_a_rescue_reverts_whole(
) {
    let (f, a, dfx) = short(6_000 * U, 2_000 * U, 100 * U);
    let e = &f.e;
    let strategy = AdapterClient::new(e, &a);
    // The USDC price of the pool's oracle is stale. The vault values USDC at par without the oracle, so its own marks
    // still answer: only the health read meets the stale price. `max_withdraw` reads it through its releasable amount
    // and answers 0, but the adapter no longer reads `max_withdraw`: its `InsufficientBalance` comes from the vault's
    // `withdraw`, whose health check after a payout from spot refuses with `Pricing`.
    f.mark(&f.usdc, PRICE_SCALE, false);
    let held = strategy.balance(&dfx);
    assert_eq!(held, 9_000 * U);
    assert_eq!(f.client().max_withdraw(&a), 0);
    let before = balances(&f, &a, &dfx);
    refused_by_the_vault(&f, &a, &dfx, U, Error::Pricing);
    assert_eq!(balances(&f, &a, &dfx), before);
    assert_eq!(
        rescue(&f, &a, &dfx),
        Err(soroban_sdk::Error::from_contract_error(
            STRATEGY_WITHDRAW_ERROR
        ))
    );
    assert_eq!(balances(&f, &a, &dfx), before);
    assert!(!paused(&f, &dfx));
}
