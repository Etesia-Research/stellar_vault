//! D7-09 on the pinned DeFindex vault (design-stage-2.md section 1): a stale mark, a pending reward and a pool position
//! outside `pool_assets`, against the five DeFindex calls that reach the adapter. The Etesia vault is on the pool double
//! (`PoolFixture`), which has the pending-reward and foreign-position states.
use super::*;
use etesia_vault::{
    blend::Positions,
    testutils::{invoked, ReserveEmissionData, UserEmissionData},
};

const U: i128 = 10_000_000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Condition {
    Stale,
    Reward,
    Foreign,
    Insolvent,
}
/// The adapter and its DeFindex vault over an Etesia vault with a pool position on the double (USDC supply and
/// collateral, XLM debt, the borrowed XLM held), 9,000 USDC of the user's invested in the adapter and 100 idle in the
/// DeFindex vault; then `condition`.
fn book(condition: Condition) -> (Fixture, Address, Address) {
    let f = Fixture::new(true, true);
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
    assert_eq!(deposit(&f, &dfx, 100 * U, false), Ok(()));
    f.positions(100 * U, 500 * U, 100 * U);
    f.donate(&f.xlm, 100 * U);
    let e = &f.e;
    match condition {
        // The XLM mark (held and owed) is stale.
        Condition::Stale => f.mark(&f.xlm, PRICE_SCALE, false),
        // BLND accrued and accruing on the vault's USDC b-tokens (reserve token 1) and XLM d-tokens (reserve token 2).
        Condition::Reward => e.as_contract(&f.pool, || {
            for id in [1u32, 2] {
                e.storage().instance().set(
                    &(symbol_short!("emission"), id),
                    &ReserveEmissionData {
                        expiration: e.ledger().timestamp() + 100,
                        eps: 100_000_000,
                        index: 1_000_000_000_000_000,
                        last_time: e.ledger().timestamp() - 1,
                    },
                );
                e.storage().persistent().set(
                    &(f.vault.clone(), id),
                    &UserEmissionData {
                        index: 0,
                        accrued: 1,
                    },
                );
            }
        }),
        // One b-token of collateral on reserve 3, which the double lists and `pool_assets` does not.
        Condition::Foreign => e.as_contract(&f.pool, || {
            let mut p: Positions = e.storage().persistent().get(&f.vault).unwrap();
            p.collateral.set(3, 1);
            e.storage().persistent().set(&f.vault, &p);
        }),
        // The XLM debt raised from 100 to 20,000, at one USD per XLM: equity 10,000 + 600 - 19,900 < 0.
        Condition::Insolvent => f.positions(100 * U, 500 * U, 20_000 * U),
    }
    (f, a, dfx)
}
/// USDC, Etesia shares and DeFindex shares of the user, the adapter, the DeFindex vault and the Etesia vault.
fn balances(f: &Fixture, a: &Address, dfx: &Address) -> std::vec::Vec<i128> {
    let shares = defindex::Client::new(&f.e, dfx);
    let mut out = std::vec::Vec::new();
    for id in [&f.user, a, dfx, &f.vault] {
        out.push(usdc(f, id));
        out.push(f.client().balance(id));
        out.push(shares.balance(id));
    }
    out
}
/// The five calls, in an order in which each has what it needs when all pass: the user's deposit with `invest` (the
/// funds already invested make DeFindex invest it in the adapter), `Invest` of the 100 idle, the user's withdraw of a
/// tenth of their shares (more than the idle left), `Unwind` of 100, the emergency manager's `rescue`. Each with its
/// exact authorization. Returns, for each, its result and the adapter functions it called.
type Called = (
    Result<(), soroban_sdk::Error>,
    std::vec::Vec<std::string::String>,
);
fn five(f: &Fixture, a: &Address, dfx: &Address) -> std::vec::Vec<(&'static str, Called)> {
    let names = || {
        invoked(&f.e, a)
            .into_iter()
            .map(|(n, _)| n)
            .collect::<std::vec::Vec<_>>()
    };
    let mut out = std::vec::Vec::new();
    let r = deposit(f, dfx, 100 * U, true);
    out.push(("deposit", (r, names())));
    let r = rebalance(f, dfx, defindex::Instruction::Invest(a.clone(), 100 * U));
    out.push(("invest", (r, names())));
    let shares = defindex::Client::new(&f.e, dfx).balance(&f.user) / 10;
    let r = withdraw(f, dfx, shares);
    out.push(("withdraw", (r, names())));
    let r = rebalance(f, dfx, defindex::Instruction::Unwind(a.clone(), 100 * U));
    out.push(("unwind", (r, names())));
    let args: Vec<Val> = (a, &f.guardian).into_val(&f.e);
    let r = run(f, &f.guardian, dfx, "rescue", args, &[]);
    out.push(("rescue", (r, names())));
    out
}

/// The adapter functions each call reaches, in order, when it passes: `balance` is read once by the deposit, the
/// withdraw and `Unwind` (`fetch_total_managed_funds` or `fetch_strategy_invested_funds`), twice by `rescue` (that read,
/// then its own `balance` before unwinding it all), and not by `Invest`, which reaches the adapter through `deposit`. The
/// `withdraw` after `Invest`'s `deposit` is DeFindex's fee distribution (`distribute_strategy_fees`): the position set
/// on the double after the investment is a gain, on which the deposit's report locked a fee.
const REACHED: [(&str, &[&str]); 5] = [
    ("deposit", &["balance", "deposit"]),
    ("invest", &["deposit", "withdraw"]),
    ("withdraw", &["balance", "withdraw"]),
    ("unwind", &["balance", "withdraw"]),
    ("rescue", &["balance", "balance", "withdraw"]),
];

#[test]
fn a_pending_reward_leaves_the_five_defindex_calls_passing() {
    let (f, a, dfx) = book(Condition::Reward);
    let calls = five(&f, &a, &dfx);
    for ((name, (r, called)), (expected, reached)) in calls.iter().zip(REACHED) {
        assert_eq!((*name, r), (expected, &Ok(())));
        assert_eq!(called, reached, "{name}");
    }
    // The rescue took everything: the strategy holds nothing.
    assert_eq!(AdapterClient::new(&f.e, &a).balance(&dfx), 0);
}

#[test]
fn a_stale_mark_and_a_foreign_position_revert_the_five_defindex_calls_and_move_nothing() {
    for (condition, error) in [
        (Condition::Stale, Error::Pricing),
        (Condition::Foreign, Error::ExternalClaim),
    ] {
        let (f, a, dfx) = book(condition);
        let before = balances(&f, &a, &dfx);
        let calls = five(&f, &a, &dfx);
        for ((name, (r, called)), (_, reached)) in calls.into_iter().zip(REACHED) {
            // The Etesia vault's error, raised in the first adapter call each one makes.
            assert_eq!(r, Err(error.into()), "{condition:?} {name}");
            assert_eq!(called, reached[..1], "{condition:?} {name}");
            assert_eq!(balances(&f, &a, &dfx), before, "{condition:?} {name}");
        }
    }
}

/// The adapter's `withdraw` called by its parent directly, past DeFindex's `balance` read: the vault's `withdraw` refuses
/// (`Pricing` for a stale mark, `Insolvent` for insolvency) and the adapter answers `InsufficientBalance`, moving nothing.
#[test]
fn a_stale_mark_and_insolvency_make_the_adapter_withdraw_insufficient_balance_and_move_nothing() {
    for (condition, error) in [
        (Condition::Stale, Error::Pricing),
        (Condition::Insolvent, Error::Insolvent),
    ] {
        let (f, a, dfx) = book(condition);
        let before = balances(&f, &a, &dfx);
        refused_by_the_vault(&f, &a, &dfx, U, error);
        assert_eq!(balances(&f, &a, &dfx), before, "{condition:?}");
    }
}

#[test]
fn insolvency_reverts_the_adapter_balance_and_the_five_defindex_calls_and_moves_nothing() {
    let (f, a, dfx) = book(Condition::Insolvent);
    assert_eq!(f.client().total_assets(), -9_300 * U);
    // The adapter's `balance`, called by its parent: the Etesia vault's `convert_to_assets` reverts.
    f.e.mock_auths(&[]);
    assert_eq!(
        call(&f.e, &a, "balance", (&dfx,).into_val(&f.e)),
        Err(Error::Insolvent.into())
    );
    let before = balances(&f, &a, &dfx);
    let calls = five(&f, &a, &dfx);
    for ((name, (r, called)), (_, reached)) in calls.into_iter().zip(REACHED) {
        // The Etesia vault's error, raised in the first adapter call each one makes.
        assert_eq!(r, Err(Error::Insolvent.into()), "{name}");
        assert_eq!(called, reached[..1], "{name}");
        assert_eq!(balances(&f, &a, &dfx), before, "{name}");
    }
}
