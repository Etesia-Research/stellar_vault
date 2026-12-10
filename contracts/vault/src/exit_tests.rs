//! D7-08, exits while short (design-stage-2.md 2), on the pool double (`PoolFixture`), every auth mocked.
//!
//! Storage written directly, not reached through the vault: `short` writes the vault's positions into the pool double
//! and burns spot USDC; `set` and `set_min_collateral` write the double's reserve values and `min_collateral`. Two
//! tests write the vault's own `Config`: `max_debt_bps` 0 with debt open, a state `configure` can also reach; and
//! `borrowing` off with collateral or debt open, which `configure` and `migrate` refuse (`upgrade.rs` `rewrite`), kept
//! as a state that storage written by earlier code can hold.
extern crate std;
use crate::{
    blend::{PoolClient, Positions},
    testutils::{invoked, Fixture, OracleFixture},
    types::*,
};
use soroban_sdk::{
    map, symbol_short,
    testutils::{ContractEvents, Events},
    token::TokenClient,
    xdr::{ContractEventBody, ScVal},
    Address, IntoVal, Symbol, TryFromVal, Val,
};

/// A vault with a pool and borrowing: 9,000 USDC deposited by the user, the pool positions given in pool tokens
/// (`collateral` by reserve index, XLM debt), the borrowed XLM held, `reserve` of the Reserve asset donated, and spot
/// USDC burnt down to `spot`. Every auth is mocked.
fn short(collateral: &[(u32, i128)], debt: i128, reserve: i128, spot: i128) -> Fixture {
    let f = Fixture::new(true, true);
    f.deposit(SEED_ASSETS * 9);
    let mut p = Positions {
        supply: map![&f.e],
        collateral: map![&f.e],
        liabilities: map![&f.e],
    };
    for (i, b) in collateral {
        p.collateral.set(*i, *b);
    }
    if debt > 0 {
        p.liabilities.set(1, debt);
        f.donate(&f.xlm, debt);
    }
    if reserve > 0 {
        f.donate(&f.reserve, reserve);
    }
    f.e.as_contract(&f.pool, || f.e.storage().persistent().set(&f.vault, &p));
    f.e.mock_all_auths();
    let burn = f.client().liquid_assets() - spot;
    if burn > 0 {
        TokenClient::new(&f.e, &f.usdc).burn(&f.vault, &burn);
    }
    f
}
/// Sets a value that the pool double reads: a reserve's `brate`, `cfactor`, `bsupply` or `dsupply`.
fn set(f: &Fixture, key: &str, asset: &Address, value: i128) {
    f.e.as_contract(&f.pool, || {
        f.e.storage()
            .instance()
            .set(&(Symbol::new(&f.e, key), asset.clone()), &value)
    });
}
fn set_min_collateral(f: &Fixture, value: i128) {
    f.e.as_contract(&f.pool, || {
        f.e.storage()
            .instance()
            .set(&symbol_short!("mincoll"), &value)
    });
}
fn holding(f: &Fixture, asset: &Address) -> Holding {
    let h = f.client().holdings();
    h.iter().find(|h| h.asset == *asset).unwrap()
}
fn ceil_div(a: i128, b: i128) -> i128 {
    (a + b - 1) / b
}
/// `max_withdraw` while short under the debt bound: equity - 2 x debt (5,000 bps, all marks 1) - ceil(b_rate / 10^12).
fn debt_bound(f: &Fixture, rate: i128) -> i128 {
    f.client().total_assets() - 2 * holding(f, &f.xlm).debt - ceil_div(rate, PRICE_SCALE)
}
/// The pool double's risk-weighted debt, oracle prices 1, as the pool and `blend::health` compute it.
fn weighted_debt(debt: i128) -> i128 {
    ceil_div(debt * 10_000_000, 8_000_000) * PRICE_SCALE / 10_000_000
}
/// The largest release from `b` USDC collateral b-tokens after which the leg's risk-weighted value, recomputed as the
/// pool computes it after burning ceil(r x 10^12 / rate) b-tokens, is at least `keep`.
fn largest_release(b: i128, rate: i128, c_factor: i128, price: i128, keep: i128) -> i128 {
    let value = |r: i128| {
        let left = b - ceil_div(r * PRICE_SCALE, rate);
        left * rate / PRICE_SCALE * c_factor / 10_000_000 * price / 10_000_000
    };
    let (mut lo, mut hi) = (0, b * rate / PRICE_SCALE);
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if value(mid) >= keep {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}
fn positions(f: &Fixture) -> Positions {
    PoolClient::new(&f.e, &f.pool).get_positions(&f.vault)
}
/// The data of the events in `events` whose first topic is `position`.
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
/// Asserts that one unit above `max_withdraw` reverts with `Liquidity` and moves nothing, that exactly `max_withdraw`
/// is paid, and that it is `expected`. Returns the vault's events of the withdraw.
fn exact(f: &Fixture, expected: i128) -> ContractEvents {
    let c = f.client();
    let max = c.max_withdraw(&f.user);
    let (state, held) = (c.state(), c.holdings());
    assert_eq!(
        c.try_withdraw(&(max + 1), &f.user, &f.user, &f.user),
        Err(Ok(Error::Liquidity.into()))
    );
    assert_eq!((c.state(), c.holdings()), (state, held));
    let paid = TokenClient::new(&f.e, &f.usdc).balance(&f.user);
    c.withdraw(&max, &f.user, &f.user, &f.user);
    let events = f.e.events().all().filter_by_contract(&f.vault);
    assert_eq!(TokenClient::new(&f.e, &f.usdc).balance(&f.user) - paid, max);
    assert_eq!(max, expected);
    events
}

#[test]
fn a_withdraw_from_spot_while_short_keeps_the_debt_bound() {
    // Health 1.2672 against a floor of 1.25; the debt bound leaves 9,960 USDC payable, below spot.
    let f = short(&[(0, 39_600_000_000)], SEED_ASSETS * 2, 0, SEED_ASSETS * 10);
    let c = f.client();
    let bound = c.total_assets() - 2 * holding(&f, &f.xlm).debt;
    assert!(bound < c.liquid_assets());
    // The bound counts the rounding unit of a release even when the payout is from spot alone.
    assert_eq!(c.max_withdraw(&f.user), bound - 1);
    let (state, before) = (c.state(), positions(&f));
    assert_eq!(
        c.try_withdraw(&(bound + 1), &f.user, &f.user, &f.user),
        Err(Ok(Error::Liquidity.into()))
    );
    assert_eq!(c.state(), state);
    c.withdraw(&bound, &f.user, &f.user, &f.user);
    let events = f.e.events().all().filter_by_contract(&f.vault);
    assert!(position_events(&f, &events).is_empty());
    assert_eq!(positions(&f), before);
    let xlm = holding(&f, &f.xlm);
    assert_eq!(xlm.debt * 2, c.total_assets());
}

#[test]
fn a_release_at_max_withdraw_under_the_debt_bound() {
    // A b_rate just under 2 x 10^12, so that the burn rounded up costs the release a whole unit of 2.
    let rate = 1_999_999_999_999;
    let state = || {
        let f = short(&[(0, 15_000_000_001)], 9_999_999_800, 0, SEED_ASSETS);
        set(&f, "brate", &f.usdc, rate);
        f
    };
    let f = state();
    let c = f.client();
    let expected = debt_bound(&f, rate);
    let (equity, spot) = (c.total_assets(), c.liquid_assets());
    let collateral = holding(&f, &f.usdc).collateral;
    // Above spot plus collateral: refused before any pool request.
    assert_eq!(
        c.try_withdraw(&(spot + collateral + 1), &f.user, &f.user, &f.user),
        Err(Ok(Error::Liquidity.into()))
    );
    assert!(!invoked(&f.e, &f.pool).iter().any(|(n, _)| n == "submit"));
    let (turnover, before) = (c.state().turnover, positions(&f));
    let events = exact(&f, expected);
    let release = expected - spot;
    // A release is not a plan leg: above `max_leg_bps` of equity, and no turnover.
    assert!(release > equity * i128::from(c.config().max_leg_bps) / BPS);
    assert_eq!(c.state().turnover, turnover);
    assert_eq!(
        position_events(&f, &events),
        std::vec![ScVal::try_from_val(
            &f.e,
            &IntoVal::<_, Val>::into_val(
                &(3u32, f.usdc.clone(), release, before, positions(&f)),
                &f.e
            )
        )
        .unwrap()]
    );
    // The burn rounded up took one unit of the margin here; at `max + 1` it took both.
    assert_eq!(c.total_assets(), 2 * holding(&f, &f.xlm).debt + 1);
    // `max_redeem` follows: its shares are paid on the same state.
    let f = state();
    let c = f.client();
    let max = c.max_withdraw(&f.user);
    let assets = c.redeem(&c.max_redeem(&f.user), &f.user, &f.user, &f.user);
    assert!(assets <= max && assets > max - 2);
}

#[test]
fn the_health_floor_bounds_the_release() {
    // An uneven b_rate and pool price of USDC; 10,000 of the Reserve asset keep the debt bound slack.
    let rate = 1_234_567_890_123;
    let price = 999_300_000_000;
    let b = 24_300_000_219;
    let debt = SEED_ASSETS;
    let f = short(&[(0, b)], debt, SEED_ASSETS * 10, SEED_ASSETS);
    set(&f, "brate", &f.usdc, rate);
    f.mark(&f.usdc, price, true);
    let c = f.client();
    let floor = ceil_div(weighted_debt(debt) * 12_500, 10_000);
    let release = largest_release(b, rate, 8_000_000, price, floor);
    let spot = c.liquid_assets();
    assert!(release + 1 < holding(&f, &f.usdc).collateral);
    assert!(spot + release + 1 < debt_bound(&f, rate));
    exact(&f, spot + release);
}

#[test]
fn the_pool_min_collateral_bounds_the_release() {
    let debt = SEED_ASSETS;
    let f = short(&[(0, SEED_ASSETS * 3)], debt, SEED_ASSETS * 10, SEED_ASSETS);
    // 2,000 USDC of risk-weighted collateral, in the pool oracle's units, above the health floor of 1,562.5.
    let minimum = 2_000 * 10_000_000 * PRICE_SCALE / 10_000_000;
    set_min_collateral(&f, minimum);
    assert!(minimum > ceil_div(weighted_debt(debt) * 12_500, 10_000));
    let c = f.client();
    let release = largest_release(
        SEED_ASSETS * 3,
        PRICE_SCALE,
        8_000_000,
        PRICE_SCALE,
        minimum,
    );
    let spot = c.liquid_assets();
    assert!(spot + release + 1 < debt_bound(&f, PRICE_SCALE));
    // One unit more is refused by the pool (`MinCollateralNotMet`), which the vault maps to `Liquidity`.
    exact(&f, spot + release);
}

#[test]
fn pool_cash_bounds_the_release() {
    // Utilisation: another account has borrowed the reserve's USDC up to 3,333.32 short of its supply.
    let rate = 1_999_999_999_999;
    let f = short(
        &[(0, SEED_ASSETS / 2)],
        SEED_ASSETS / 5,
        SEED_ASSETS * 10,
        SEED_ASSETS,
    );
    set(&f, "brate", &f.usdc, rate);
    set(&f, "bsupply", &f.usdc, 50_000_000_000);
    set(&f, "dsupply", &f.usdc, 96_666_666_667);
    let supply = 50_000_000_000 * rate / PRICE_SCALE;
    let release = supply - ceil_div(96_666_666_667 * 10_000_000, 9_999_999) - 2;
    let c = f.client();
    assert!(release + 1 < holding(&f, &f.usdc).collateral);
    // One unit more is refused by the pool (`InvalidUtilRate`), which the vault maps to `Liquidity`.
    exact(&f, c.liquid_assets() + release);

    // The pool's token balance.
    let f = short(
        &[(0, SEED_ASSETS)],
        SEED_ASSETS / 5,
        SEED_ASSETS * 10,
        SEED_ASSETS,
    );
    let cash = SEED_ASSETS / 5;
    let pool = TokenClient::new(&f.e, &f.usdc);
    pool.burn(&f.pool, &(pool.balance(&f.pool) - cash));
    exact(&f, f.client().liquid_assets() + cash);
}

#[test]
fn without_debt_the_release_is_bounded_by_the_collateral_and_pool_cash_only() {
    let f = short(&[(0, SEED_ASSETS / 2)], 0, SEED_ASSETS * 10, SEED_ASSETS);
    set(&f, "brate", &f.usdc, 1_500_000_000_001);
    let c = f.client();
    let collateral = holding(&f, &f.usdc).collateral;
    exact(&f, c.liquid_assets() + collateral);
    assert_eq!(holding(&f, &f.usdc).collateral, 0);
}

#[test]
fn health_below_the_floor_refuses_every_withdraw() {
    let f = short(&[(0, 39_600_000_000)], SEED_ASSETS * 2, 0, SEED_ASSETS * 10);
    let c = f.client();
    assert!(c.max_withdraw(&f.user) > 0);
    // The pool oracle's XLM price rises 2%: health 1.2424.
    f.mark(&f.xlm, PRICE_SCALE * 102 / 100, true);
    assert_eq!(c.max_withdraw(&f.user), 0);
    assert_eq!(c.max_redeem(&f.user), 0);
    assert_eq!(
        c.try_withdraw(&1, &f.user, &f.user, &f.user),
        Err(Ok(Error::Liquidity.into()))
    );
    assert_eq!(
        c.try_redeem(&SHARE_MULTIPLIER, &f.user, &f.user, &f.user),
        Err(Ok(Error::Liquidity.into()))
    );
}

#[test]
fn a_refusal_by_the_pool_for_any_reason_is_liquidity() {
    let f = short(&[(0, SEED_ASSETS)], 0, 0, SEED_ASSETS);
    let c = f.client();
    let max = c.max_withdraw(&f.user);
    assert!(max > c.liquid_assets());
    f.e.as_contract(&f.pool, || {
        f.e.storage()
            .instance()
            .set(&symbol_short!("frozen"), &true)
    });
    assert_eq!(
        c.try_withdraw(&max, &f.user, &f.user, &f.user),
        Err(Ok(Error::Liquidity.into()))
    );
    assert!(invoked(&f.e, &f.pool).iter().any(|(n, _)| n == "submit"));
}

#[test]
fn max_withdraw_is_zero_without_reverting_at_the_edges() {
    let state = || short(&[(0, SEED_ASSETS * 3)], SEED_ASSETS, 0, SEED_ASSETS);
    let f = state();
    let c = f.client();
    assert!(c.max_withdraw(&f.user) > 0);
    assert_eq!(c.max_withdraw(&f.vault), 0);
    assert_eq!(c.max_redeem(&f.vault), 0);
    // A stale mark: equity cannot be computed.
    f.mark(&f.xlm, PRICE_SCALE, false);
    assert_eq!(c.max_withdraw(&f.user), 0);
    f.mark(&f.xlm, PRICE_SCALE, true);
    // `max_debt_bps` 0 with debt open.
    f.e.as_contract(&f.vault, || {
        let mut config = crate::storage::config(&f.e);
        config.max_debt_bps = 0;
        f.e.storage()
            .instance()
            .set(&crate::storage::Key::Config, &config);
    });
    assert_eq!(c.max_withdraw(&f.user), 0);
    assert_eq!(c.max_redeem(&f.user), 0);
    assert_eq!(
        c.try_withdraw(&1, &f.user, &f.user, &f.user),
        Err(Ok(Error::Liquidity.into()))
    );
    // `borrowing` off with debt open: the health read refuses, as before. Written to storage: `configure` and `migrate`
    // now refuse `borrowing` off while the pool reports collateral or debt for the vault (`upgrade.rs` `rewrite`).
    let f = state();
    let c = f.client();
    f.e.as_contract(&f.vault, || {
        let mut config = crate::storage::config(&f.e);
        config.borrowing = false;
        f.e.storage()
            .instance()
            .set(&crate::storage::Key::Config, &config);
    });
    assert_eq!(c.max_withdraw(&f.user), 0);
    assert_eq!(c.max_redeem(&f.user), 0);
    assert_eq!(
        c.try_withdraw(&1, &f.user, &f.user, &f.user),
        Err(Ok(Error::BorrowingDisabled.into()))
    );
    // The pool's oracle unusable while debt is open (design 8.5, the user's decision): stale (one second older than
    // min(`max_price_age`, 86,400)), future-dated, zero or negative for the XLM debt, or no price at all. For the first
    // four the pool double is pointed at an oracle of its own, so that the vault's marks stay fresh and equity is
    // computed. `max_withdraw` and `max_redeem` are 0; a withdraw, even of one unit from spot, still reverts with
    // `Pricing` at its health check.
    let f = state();
    let (e, c) = (&f.e, f.client());
    let pool_oracle = e.register(OracleFixture, ());
    e.as_contract(&f.pool, || {
        e.storage()
            .instance()
            .set(&symbol_short!("oracle"), &pool_oracle)
    });
    let max = c.max_withdraw(&f.user);
    assert!(max > 0);
    let now = e.ledger().timestamp();
    let age = c.config().max_price_age.min(86_400);
    let pool_mark = |price: i128, timestamp: u64| {
        e.as_contract(&pool_oracle, || {
            e.storage()
                .instance()
                .set(&f.xlm, &Mark { price, timestamp })
        })
    };
    // At the age limit the price is still used.
    pool_mark(PRICE_SCALE, now - age);
    assert_eq!(c.max_withdraw(&f.user), max);
    for (price, timestamp) in [
        (PRICE_SCALE, now - age - 1),
        (PRICE_SCALE, now + 1),
        (0, now),
        (-PRICE_SCALE, now),
    ] {
        pool_mark(price, timestamp);
        assert!(c.total_assets() > 0);
        assert_eq!(
            c.try_max_withdraw(&f.user),
            Ok(Ok(0)),
            "{price} at {timestamp}"
        );
        assert_eq!(
            c.try_max_redeem(&f.user),
            Ok(Ok(0)),
            "{price} at {timestamp}"
        );
        assert_eq!(
            c.try_withdraw(&1, &f.user, &f.user, &f.user),
            Err(Ok(Error::Pricing.into())),
            "{price} at {timestamp}"
        );
    }
    // The pool's oracle has no price for the XLM debt; the vault's marks are unchanged.
    let f = state();
    let c = f.client();
    f.no_lastprice(&f.xlm);
    assert!(c.total_assets() > 0);
    assert_eq!(c.try_max_withdraw(&f.user), Ok(Ok(0)));
    assert_eq!(c.try_max_redeem(&f.user), Ok(Ok(0)));
    assert_eq!(
        c.try_withdraw(&1, &f.user, &f.user, &f.user),
        Err(Ok(Error::Pricing.into()))
    );
    // Non-positive equity.
    let f = short(&[], SEED_ASSETS * 30, 0, 0);
    let c = f.client();
    TokenClient::new(&f.e, &f.xlm).burn(&f.vault, &(SEED_ASSETS * 30));
    assert!(c.total_assets() < 0);
    assert_eq!(c.max_withdraw(&f.user), 0);
    assert_eq!(c.max_redeem(&f.user), 0);
}

#[test]
fn without_borrowing_the_collateral_is_not_releasable() {
    let f = short(&[(0, SEED_ASSETS)], 0, 0, SEED_ASSETS);
    // Written to storage: `configure` and `migrate` now refuse `borrowing` off while the pool reports collateral for
    // the vault (`upgrade.rs` `rewrite`).
    f.e.as_contract(&f.vault, || {
        let mut config = crate::storage::config(&f.e);
        config.borrowing = false;
        f.e.storage()
            .instance()
            .set(&crate::storage::Key::Config, &config);
    });
    let c = f.client();
    let spot = c.liquid_assets();
    assert_eq!(c.max_withdraw(&f.user), spot);
    assert_eq!(
        c.try_withdraw(&(spot + 1), &f.user, &f.user, &f.user),
        Err(Ok(Error::BorrowingDisabled.into()))
    );
    c.withdraw(&spot, &f.user, &f.user, &f.user);
}

#[test]
fn no_usdc_collateral_and_a_zero_c_factor() {
    // XLM debt against collateral on the Risk reserve (index 2) only: no release, no rounding unit.
    let debt = SEED_ASSETS * 152 / 100;
    let f = short(&[(2, SEED_ASSETS * 3)], debt, 0, SEED_ASSETS * 10);
    let c = f.client();
    let bound = c.total_assets() - 2 * holding(&f, &f.xlm).debt;
    assert!(bound < c.liquid_assets());
    exact(&f, bound);

    // A USDC c_factor of 0: the USDC collateral counts for nothing in health, so all of it can be released.
    let state = || {
        let f = short(
            &[(0, SEED_ASSETS), (2, SEED_ASSETS * 3)],
            SEED_ASSETS,
            0,
            SEED_ASSETS,
        );
        set(&f, "cfactor", &f.usdc, 0);
        f
    };
    let f = state();
    let c = f.client();
    exact(&f, c.liquid_assets() + SEED_ASSETS);
    // With the pool's `min_collateral` just above the collateral, none of it can.
    let f = state();
    let c = f.client();
    set_min_collateral(&f, 2_400 * 10_000_000 * PRICE_SCALE / 10_000_000 + 1);
    exact(&f, c.liquid_assets());
}
