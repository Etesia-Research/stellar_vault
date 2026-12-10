extern crate std;
use crate::{
    testutils::{invoked, Fixture},
    types::*,
};
use soroban_sdk::{token::TokenClient, vec, Address, TryFromVal, Val};

/// A vault holding the four kinds of the launch list, with the pool positions given (USDC supply and collateral, XLM
/// debt), and every auth mocked.
fn book(supply: i128, collateral: i128, debt: i128) -> Fixture {
    let f = Fixture::new(true, true);
    f.deposit(SEED_ASSETS);
    for a in [&f.xlm, &f.reserve, &f.risk] {
        f.donate(a, SEED_ASSETS / 10);
    }
    f.positions(supply, collateral, debt);
    f.e.mock_all_auths();
    // The donations are a gain: settle its fee, so that a target's supply matches the state.
    f.client().collect_fees();
    f
}
/// The held assets other than USDC, sorted: what a valuation of the whole book marks.
fn held_assets(f: &Fixture) -> std::vec::Vec<Address> {
    let mut held: std::vec::Vec<_> = f
        .client()
        .holdings()
        .iter()
        .filter(|h| h.spot != 0 || h.supply != 0 || h.collateral != 0 || h.debt != 0)
        .map(|h| h.asset)
        .collect();
    held.retain(|a| *a != f.usdc);
    held.sort();
    held
}
/// Asserts that the last top-level call asked the oracle to `mark` each asset of `held` exactly once and no other
/// asset, USDC included.
fn marked_once(f: &Fixture, held: &[Address], call: &str) {
    let mut marked: std::vec::Vec<Address> = invoked(&f.e, &f.oracle)
        .into_iter()
        .filter(|(name, _)| name == "mark")
        .map(|(_, asset)| {
            Address::try_from_val(&f.e, &Val::try_from_val(&f.e, &asset).unwrap()).unwrap()
        })
        .collect();
    marked.sort();
    assert_eq!(marked, held, "{call}");
}
/// Every view that values the book, on the state of `f`.
fn views(f: &Fixture) {
    let c = f.client();
    let held = held_assets(f);
    let amount = SEED_ASSETS / 100;
    c.total_assets();
    marked_once(f, &held, "total_assets");
    c.convert_to_shares(&amount);
    marked_once(f, &held, "convert_to_shares");
    c.convert_to_assets(&amount);
    marked_once(f, &held, "convert_to_assets");
    c.preview_deposit(&amount);
    marked_once(f, &held, "preview_deposit");
    c.preview_mint(&amount);
    marked_once(f, &held, "preview_mint");
    c.preview_withdraw(&amount);
    marked_once(f, &held, "preview_withdraw");
    c.preview_redeem(&amount);
    marked_once(f, &held, "preview_redeem");
    assert!(c.max_deposit(&f.user) > 0);
    marked_once(f, &held, "max_deposit");
    assert!(c.max_mint(&f.user) > 0);
    marked_once(f, &held, "max_mint");
    c.max_withdraw(&f.user);
    marked_once(f, &held, "max_withdraw");
    c.max_redeem(&f.user);
    marked_once(f, &held, "max_redeem");
}

#[test]
fn each_asset_is_marked_at_most_once_per_entry_point_call() {
    // Supply, collateral and debt: every entry point, the exits paid from spot.
    let f = book(SEED_ASSETS / 10, SEED_ASSETS / 2, SEED_ASSETS / 10);
    let c = f.client();
    let e = &f.e;
    let held = held_assets(&f);
    assert_eq!(held.len(), 3);
    assert!(c
        .holdings()
        .iter()
        .any(|h| h.supply > 0 && h.collateral > 0));
    assert!(c.holdings().iter().any(|h| h.debt > 0));
    views(&f);
    assert!(c.max_redeem(&f.user) > 0);
    let amount = SEED_ASSETS / 100;
    c.withdraw(&amount, &f.user, &f.user, &f.user);
    marked_once(&f, &held, "withdraw, debt open");
    c.redeem(&amount, &f.user, &f.user, &f.user);
    marked_once(&f, &held, "redeem, debt open");
    c.deposit(&amount, &f.user, &f.user, &f.user);
    marked_once(&f, &held, "deposit");
    c.mint(&amount, &f.user, &f.user, &f.user);
    marked_once(&f, &held, "mint");
    c.burn(&f.user, &amount);
    marked_once(&f, &held, "burn");
    c.approve(&f.user, &f.admin, &amount, &e.ledger().sequence());
    c.burn_from(&f.admin, &f.user, &amount);
    marked_once(&f, &held, "burn_from");
    c.collect_fees();
    marked_once(&f, &held, "collect_fees");
    let hash = c.announce(&Change::Fees(Fees {
        management_bps: 0,
        performance_bps: 0,
        recipient: f.recipient.clone(),
    }));
    f.advance(0, ROLE_DELAY);
    c.apply_change(&hash);
    marked_once(&f, &held, "apply_change(Fees)");
    c.pause();
    let hash = c.announce(&Change::Resume);
    f.advance(0, ROLE_DELAY);
    c.apply_change(&hash);
    marked_once(&f, &held, "apply_change(Resume)");
    c.publish_target(&f.target(0));
    marked_once(&f, &held, "publish_target");

    // Supply only: the exits without debt.
    let f = book(SEED_ASSETS / 10, 0, 0);
    let c = f.client();
    let held = held_assets(&f);
    assert_eq!(held.len(), 3);
    views(&f);
    assert!(c.max_redeem(&f.user) > 0);
    c.withdraw(&amount, &f.user, &f.user, &f.user);
    marked_once(&f, &held, "withdraw");
    c.redeem(&amount, &f.user, &f.user, &f.user);
    marked_once(&f, &held, "redeem");

    // Debt open and spot short of the payout: the exits release collateral.
    let f = book(SEED_ASSETS / 10, SEED_ASSETS / 2, SEED_ASSETS / 10);
    let c = f.client();
    let held = held_assets(&f);
    let collateral = |f: &Fixture| {
        let h = f.client().holdings();
        h.iter().find(|h| h.asset == f.usdc).unwrap().collateral
    };
    let before = collateral(&f);
    TokenClient::new(&f.e, &f.usdc).burn(&f.vault, &(c.liquid_assets() - amount / 2));
    c.withdraw(&amount, &f.user, &f.user, &f.user);
    marked_once(&f, &held, "withdraw with a release");
    assert_eq!(collateral(&f), before - amount / 2);
    c.redeem(&(amount * SHARE_MULTIPLIER), &f.user, &f.user, &f.user);
    marked_once(&f, &held, "redeem with a release");
    assert!(collateral(&f) < before - amount / 2);

    // No position: the in-kind exit.
    let f = book(0, 0, 0);
    let c = f.client();
    let held = held_assets(&f);
    assert_eq!(held.len(), 3);
    c.redeem_in_kind(
        &amount,
        &f.user,
        &f.user,
        &vec![&f.e, 0, 0, 0, 0],
        &f.e.ledger().timestamp(),
    );
    marked_once(&f, &held, "redeem_in_kind");

    // A plan of two pool legs and three swaps into the Reserve asset, then an unwind that buys the XLM debt back and
    // repays it.
    let f = book(0, 0, 0);
    let c = f.client();
    let e = &f.e;
    let held = held_assets(&f);
    let a = SEED_ASSETS / 10;
    let t = f.target(0);
    let target = c.publish_target(&t);
    let plan = Plan {
        target,
        epoch: t.epoch,
        nonce: 0,
        version: c.state().version,
        deadline: t.expiry,
        actions: vec![
            e,
            Action::Collateral(f.usdc.clone(), a * 4),
            Action::Borrow(f.xlm.clone(), a * 2),
            Action::Swap(f.swap(&f.xlm, &f.reserve, a * 2)),
            Action::Swap(f.swap(&f.risk, &f.reserve, a / 4)),
            Action::Swap(f.swap(&f.usdc, &f.reserve, a)),
        ],
    };
    c.execute(&plan);
    marked_once(&f, &held, "execute");
    assert_eq!(c.state().nonce, 1);
    assert_eq!(held_assets(&f), held);
    let xlm = c.holdings().iter().find(|h| h.asset == f.xlm).unwrap();
    assert_eq!(xlm.debt, a * 2);
    let actions = vec![
        e,
        Action::Swap(f.swap(&f.usdc, &f.xlm, xlm.debt - xlm.spot)),
        Action::Repay(f.xlm.clone(), xlm.debt),
    ];
    c.unwind(&actions, &1, &u64::MAX);
    marked_once(&f, &held, "unwind");
    assert!(c.holdings().iter().all(|h| h.debt == 0));
}

#[test]
fn a_pending_reward_leaves_every_valuation_answering_and_the_other_reverts_stay() {
    use crate::{
        blend::Positions,
        testutils::{ReserveEmissionData, UserEmissionData},
    };
    use soroban_sdk::{map, symbol_short};
    let f = book(SEED_ASSETS / 10, SEED_ASSETS / 2, SEED_ASSETS / 10);
    let (e, c) = (&f.e, f.client());
    let amount = SEED_ASSETS / 100;
    let answers = || {
        (
            c.holdings(),
            c.total_assets(),
            c.convert_to_shares(&amount),
            c.convert_to_assets(&amount),
            c.preview_deposit(&amount),
            c.preview_mint(&amount),
            c.preview_withdraw(&amount),
            c.preview_redeem(&amount),
            c.max_deposit(&f.user),
            c.max_mint(&f.user),
            c.max_withdraw(&f.user),
            c.max_redeem(&f.user),
        )
    };
    let before = answers();
    // BLND accrued and accruing on the USDC b-tokens (reserve token 1) and the XLM d-tokens (reserve token 2).
    e.as_contract(&f.pool, || {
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
    });
    assert_eq!(answers(), before);
    // With the reward still pending: a stale mark, a position outside `pool_assets` and non-positive equity revert as
    // before.
    f.mark(&f.xlm, PRICE_SCALE, false);
    assert_eq!(c.try_total_assets(), Err(Ok(Error::Pricing.into())));
    f.mark(&f.xlm, PRICE_SCALE, true);
    let outside = Positions {
        supply: map![e],
        collateral: map![e, (3u32, 1i128)],
        liabilities: map![e],
    };
    e.as_contract(&f.pool, || e.storage().persistent().set(&f.vault, &outside));
    assert_eq!(c.try_holdings(), Err(Ok(Error::ExternalClaim.into())));
    assert_eq!(c.try_total_assets(), Err(Ok(Error::ExternalClaim.into())));
    f.positions(0, 0, SEED_ASSETS * 10);
    assert_eq!(
        c.try_preview_deposit(&amount),
        Err(Ok(Error::Insolvent.into()))
    );
    assert_eq!(c.max_withdraw(&f.user), 0);
}
