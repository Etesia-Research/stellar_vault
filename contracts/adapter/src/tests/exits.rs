//! D7-08 through the adapter (design-stage-2.md 2.4, last row; revision specification 12.5, "The rescue"): the pinned
//! DeFindex vault over an Etesia vault on the pinned Blend stack (`Fixture::blend`), with debt open through the vault's
//! own `execute`. Every call under test carries exact authorization entries; `mock_all_auths` is used only inside the
//! fixture's set-up (token minting, the Blend stack) and `Fixture::deposit`/`donate`, which these tests do not call.
use super::*;
use etesia_vault::{
    blend::{PoolClient, Positions},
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
    let f = Fixture::blend();
    let (a, dfx) = stack(&f);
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
    let (f, a, dfx) = short(6_000 * U, 100 * U, 100 * U);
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
fn a_rescue_above_max_withdraw_reverts_as_a_whole_until_the_executor_frees_usdc() {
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
