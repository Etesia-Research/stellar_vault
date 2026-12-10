//! The configuration writer (`configure`, `migrate`), the schema gate and `lock`, on the native vault; where a pool is
//! configured it is the pool double (`PoolFixture`).
//!
//! Storage written directly, not reached through the vault: the vault's positions in the pool double
//! (`Fixture::positions`), the double's reserve list and its pending-reward (emission) records, which the vault no
//! longer reads; and the vault's stored schema (`set_schema`), to stand for a migration pending.
extern crate std;
use crate::{
    storage::Key,
    testutils::{wasm_functions, Fixture, PoolFixture, VAULT_WASM},
    types::*,
};
use soroban_sdk::{
    symbol_short,
    testutils::{
        storage::{Instance as _, Persistent as _},
        Address as _, Events as _,
    },
    token::TokenClient,
    vec, Address, BytesN, Env, IntoVal, Map, Symbol, Val, Vec,
};

/// Every exported function but `__constructor`, with valid-shaped arguments. `hash` is what `apply_change` and
/// `cancel` name and `wasm` what `upgrade` names.
pub(super) fn calls(
    f: &Fixture,
    hash: &BytesN<32>,
    wasm: &BytesN<32>,
) -> std::vec::Vec<(&'static str, Vec<Val>)> {
    let (e, c, u) = (&f.e, f.client(), &f.user);
    let config = c.config();
    let actions = vec![e, Action::Swap(f.swap(&f.reserve, &f.usdc, 1000))];
    let plan = Plan {
        target: hash.clone(),
        epoch: 1,
        nonce: 0,
        deadline: u64::MAX,
        version: 1,
        actions: actions.clone(),
    };
    let minima = vec![e, 0i128, 0, 0, 0];
    let none = || ().into_val(e);
    std::vec![
        ("deposit", (1i128, u, u, u).into_val(e)),
        (
            "deposit_bounded",
            (1i128, u, u, u, 1i128, u64::MAX).into_val(e)
        ),
        ("mint", (1i128, u, u, u).into_val(e)),
        (
            "mint_bounded",
            (1i128, u, u, u, MAX_AMOUNT, u64::MAX).into_val(e)
        ),
        ("withdraw", (1i128, u, u, u).into_val(e)),
        (
            "withdraw_bounded",
            (1i128, u, u, u, MAX_AMOUNT, u64::MAX).into_val(e)
        ),
        ("redeem", (1_000_000i128, u, u, u).into_val(e)),
        (
            "redeem_bounded",
            (1_000_000i128, u, u, u, 1i128, u64::MAX).into_val(e)
        ),
        (
            "redeem_in_kind",
            (1_000_000i128, u, u, minima, u64::MAX).into_val(e)
        ),
        ("transfer", (u, &f.admin, 1i128).into_val(e)),
        (
            "approve",
            (u, &f.executor, 2i128, e.ledger().sequence() + 100_000).into_val(e)
        ),
        (
            "transfer_from",
            (&f.executor, u, &f.admin, 1i128).into_val(e)
        ),
        ("burn", (u, 1i128).into_val(e)),
        ("burn_from", (&f.executor, u, 1i128).into_val(e)),
        ("config", none()),
        ("state", none()),
        ("holdings", none()),
        ("query_asset", none()),
        ("total_supply", none()),
        ("total_assets", none()),
        ("balance", (u,).into_val(e)),
        ("decimals", none()),
        ("name", none()),
        ("symbol", none()),
        ("allowance", (u, &f.executor).into_val(e)),
        ("convert_to_shares", (1i128,).into_val(e)),
        ("convert_to_assets", (1i128,).into_val(e)),
        ("preview_deposit", (1i128,).into_val(e)),
        ("preview_redeem", (1i128,).into_val(e)),
        ("preview_mint", (1i128,).into_val(e)),
        ("preview_withdraw", (1i128,).into_val(e)),
        ("max_deposit", (u,).into_val(e)),
        ("max_mint", (u,).into_val(e)),
        ("liquid_assets", none()),
        ("max_withdraw", (u,).into_val(e)),
        ("max_redeem", (u,).into_val(e)),
        ("holdings_hash", none()),
        ("target_hash", (f.target(0),).into_val(e)),
        ("target", none()),
        ("pending_change", none()),
        ("locked", none()),
        ("schema_version", none()),
        ("authority", none()),
        ("executor", none()),
        ("publish_target", (f.target(0),).into_val(e)),
        ("execute", (plan,).into_val(e)),
        ("unwind", (actions, 0u64, u64::MAX).into_val(e)),
        ("recover_supply", (&f.usdc, 1i128).into_val(e)),
        ("repay", (&f.xlm, 1i128).into_val(e)),
        ("claim_rewards", none()),
        ("collect_fees", none()),
        ("checkpoint_fees", none()),
        (
            "extend_ttl",
            (vec![e, u.clone()], vec![e, f.executor.clone()]).into_val(e)
        ),
        ("announce", (Change::Resume,).into_val(e)),
        ("apply_change", (hash,).into_val(e)),
        ("upgrade", (wasm,).into_val(e)),
        ("lock", none()),
        ("migrate", (config.clone(),).into_val(e)),
        ("configure", (config,).into_val(e)),
        ("pause", none()),
        ("cancel", (hash,).into_val(e)),
    ]
}
/// The `try_` client's call (`try_invoke_contract` with the function's symbol), with the arguments an auth entry names.
pub(super) fn call(f: &Fixture, name: &str, args: Vec<Val>) -> Result<(), soroban_sdk::Error> {
    match f.e.try_invoke_contract::<Val, soroban_sdk::Error>(
        &f.vault,
        &Symbol::new(&f.e, name),
        args,
    ) {
        Ok(_) => Ok(()),
        Err(err) => Err(err.unwrap()),
    }
}
pub(super) fn set_schema(f: &Fixture, schema: u32) {
    f.e.as_contract(&f.vault, || {
        f.e.storage().instance().set(&Key::Schema, &schema)
    });
}
fn instance(f: &Fixture) -> Map<Val, Val> {
    f.e.as_contract(&f.vault, || f.e.storage().instance().all())
}
fn persistent(f: &Fixture) -> Map<Val, Val> {
    f.e.as_contract(&f.vault, || f.e.storage().persistent().all())
}
/// `map` without the entries of `keys`.
pub(super) fn without(f: &Fixture, mut map: Map<Val, Val>, keys: &[Key]) -> Map<Val, Val> {
    for k in keys {
        map.remove(k.into_val(&f.e));
    }
    map
}
fn configure(f: &Fixture, config: &Config) -> Result<(), soroban_sdk::Error> {
    f.auth(&f.admin, "configure", (config.clone(),).into_val(&f.e));
    call(f, "configure", (config.clone(),).into_val(&f.e))
}
fn migrate(f: &Fixture, config: &Config) -> Result<(), soroban_sdk::Error> {
    f.auth(&f.admin, "migrate", (config.clone(),).into_val(&f.e));
    call(f, "migrate", (config.clone(),).into_val(&f.e))
}
fn vault_events(f: &Fixture, expected: &[(Vec<Val>, Val)]) {
    let mut all = Vec::new(&f.e);
    for (topics, data) in expected {
        all.push_back((f.vault.clone(), topics.clone(), *data));
    }
    assert_eq!(f.e.events().all().filter_by_contract(&f.vault), all);
}
/// An Aquarius pool entry: the sorted token set of `a` and `b` and a pool hash.
pub(super) fn aqua_pool(e: &Env, a: &Address, b: &Address) -> (Vec<Address>, BytesN<32>) {
    let (a, b) = (a.clone(), b.clone());
    let tokens = if a < b { vec![e, a, b] } else { vec![e, b, a] };
    (tokens, BytesN::from_array(e, &[7; 32]))
}
fn kind(c: &mut Config, asset: &Address, kind: AssetKind) {
    let i = c.assets.iter().position(|a| a.address == *asset).unwrap() as u32;
    let mut a = c.assets.get(i).unwrap();
    a.kind = kind;
    c.assets.set(i, a);
}
fn remove(list: &mut Vec<Address>, a: &Address) {
    list.remove(list.first_index_of(a).unwrap());
}
/// The configuration without `asset`.
fn dropped(c: &Config, asset: &Address) -> Config {
    let mut c = c.clone();
    let i = c.assets.iter().position(|a| a.address == *asset).unwrap() as u32;
    c.assets.remove(i);
    c
}
/// The pool replaced, the pool removed, and `asset` dropped from `pool_assets`.
fn pool_changes(f: &Fixture, asset: &Address) -> [Config; 3] {
    let c = f.client().config();
    let mut replaced = c.clone();
    replaced.pool = Some(Address::generate(&f.e));
    let mut removed = c.clone();
    removed.pool = None;
    removed.pool_assets = vec![&f.e];
    let mut shrunk = c;
    remove(&mut shrunk.pool_assets, asset);
    [replaced, removed, shrunk]
}
/// One configuration per value outside the written list, each otherwise within the constructor's bounds.
fn outside(f: &Fixture) -> std::vec::Vec<Config> {
    let c = f.client().config();
    let e = &f.e;
    // Another settlement asset, named by `usdc`. The old USDC stays in the list as a risk asset and in
    // `pool_assets`, so every bound holds and nothing the vault holds is removed: only the `usdc` rule refuses it.
    let other = e
        .register_stellar_asset_contract_v2(f.admin.clone())
        .address();
    let mut usdc = c.clone();
    usdc.usdc = other.clone();
    kind(&mut usdc, &c.usdc, AssetKind::Risk);
    let mut assets: std::vec::Vec<Asset> = usdc.assets.iter().collect();
    assets.push(Asset {
        address: other,
        decimals: 7,
        kind: AssetKind::Settlement,
    });
    assets.sort_by(|a, b| a.address.cmp(&b.address));
    usdc.assets = Vec::from_slice(e, &assets);
    let changes: [fn(&Fixture, &mut Config); 6] = [
        |f, c| c.admin = Address::generate(&f.e),
        |f, c| c.executor = Address::generate(&f.e),
        |f, c| c.guardian = Address::generate(&f.e),
        |_, c| c.fees.management_bps = 50,
        |_, c| c.fees.performance_bps = 500,
        |f, c| c.fees.recipient = Address::generate(&f.e),
    ];
    let mut out = std::vec![usdc];
    for change in changes {
        let mut new = c.clone();
        change(f, &mut new);
        out.push(new);
    }
    out
}
/// One configuration per bound of the constructor's checks, each breaking that bound alone.
fn bounds(f: &Fixture) -> std::vec::Vec<Config> {
    let changes: [fn(&Fixture, &mut Config); 26] = [
        |f, c| c.assets = vec![&f.e],
        |_, c| {
            for _ in 0..5 {
                c.assets.push_back(c.assets.get(0).unwrap());
            }
        },
        |f, c| {
            for _ in 0..17 - c.route_contracts.len() {
                c.route_contracts.push_back(Address::generate(&f.e));
            }
        },
        |_, c| {
            for _ in 0..8 - c.pool_assets.len() {
                c.pool_assets.push_back(c.usdc.clone());
            }
        },
        |_, c| c.max_price_age = 0,
        |_, c| c.max_price_age = 3601,
        |_, c| c.max_slippage_bps = 101,
        |_, c| c.max_leg_bps = 2001,
        |_, c| c.max_turnover_bps = 10_001,
        |_, c| c.max_loss_bps = 201,
        |_, c| c.max_debt_bps = 5001,
        |_, c| c.min_health_bps = 12_499,
        |_, c| c.max_health_bps = c.min_health_bps,
        |f, c| {
            for _ in 0..17 - c.aqua_pools.len() {
                c.aqua_pools.push_back(aqua_pool(&f.e, &f.usdc, &f.xlm));
            }
        },
        |_, c| c.cooldown = 0,
        |f, c| {
            let mut reversed = vec![&f.e];
            for a in c.assets.iter() {
                reversed.push_front(a);
            }
            c.assets = reversed;
        },
        |_, c| {
            let mut a = c.assets.get(0).unwrap();
            a.decimals = 6;
            c.assets.set(0, a);
        },
        |f, c| kind(c, &f.usdc, AssetKind::Risk),
        // Not in the design's list: a settlement asset other than `usdc`.
        |f, c| kind(c, &f.xlm, AssetKind::Settlement),
        |_, c| c.pool = None,
        |f, c| c.pool_assets.push_back(Address::generate(&f.e)),
        |f, c| kind(c, &f.reserve, AssetKind::Xlm),
        |f, c| {
            let (mut tokens, hash) = aqua_pool(&f.e, &f.usdc, &f.xlm);
            tokens.pop_back();
            c.aqua_pools.push_back((tokens, hash));
        },
        |f, c| {
            let (tokens, hash) = aqua_pool(&f.e, &f.usdc, &f.xlm);
            let descending = vec![&f.e, tokens.get(1).unwrap(), tokens.get(0).unwrap()];
            c.aqua_pools.push_back((descending, hash));
        },
        |f, c| {
            let (_, hash) = aqua_pool(&f.e, &f.usdc, &f.xlm);
            c.aqua_pools
                .push_back((vec![&f.e, f.usdc.clone(), f.usdc.clone()], hash));
        },
        |f, c| {
            c.aqua_pools
                .push_back(aqua_pool(&f.e, &f.usdc, &Address::generate(&f.e)))
        },
    ];
    let c = f.client().config();
    changes
        .iter()
        .map(|change| {
            let mut new = c.clone();
            change(f, &mut new);
            new
        })
        .collect()
}

#[test]
fn configure_changes_each_listed_value_within_the_bounds_and_reads_it_back() {
    let changes: [fn(&Fixture, &mut Config); 17] = [
        |f, c| kind(c, &f.risk, AssetKind::Reward),
        |f, c| c.oracle = Address::generate(&f.e),
        |f, c| c.router = Address::generate(&f.e),
        |f, c| c.route_contracts.push_back(Address::generate(&f.e)),
        |f, c| c.aqua_pools.push_back(aqua_pool(&f.e, &f.usdc, &f.xlm)),
        |f, c| c.pool = Some(Address::generate(&f.e)),
        |f, c| remove(&mut c.pool_assets, &f.risk),
        |_, c| c.borrowing = true,
        |_, c| c.max_price_age = 600,
        |_, c| c.max_slippage_bps = 50,
        |_, c| c.max_leg_bps = 1000,
        |_, c| c.max_turnover_bps = 5000,
        |_, c| c.max_loss_bps = 100,
        |_, c| c.cooldown = 10,
        |_, c| c.max_debt_bps = 2000,
        |_, c| c.min_health_bps = 13_000,
        |_, c| c.max_health_bps = 40_000,
    ];
    for change in changes {
        let f = Fixture::new(true, false);
        let old = f.client().config();
        let mut new = old.clone();
        change(&f, &mut new);
        assert_ne!(new, old);
        assert_eq!(configure(&f, &new), Ok(()));
        vault_events(
            &f,
            &[(
                (symbol_short!("configure"), 2u32).into_val(&f.e),
                (2u32, new.clone()).into_val(&f.e),
            )],
        );
        assert_eq!(f.client().config(), new);
        assert_eq!(f.client().state().version, 2);
    }
}

#[test]
fn configure_refuses_each_value_outside_the_list() {
    let f = Fixture::new(true, false);
    let old = f.client().config();
    let cases = outside(&f);
    assert_eq!(cases.len(), 7);
    for new in cases {
        assert_eq!(configure(&f, &new), Err(Error::Invalid.into()));
        assert_eq!(f.client().config(), old);
    }
}

#[test]
fn configure_refuses_each_value_outside_the_constructor_bounds() {
    let f = Fixture::new(true, false);
    let old = f.client().config();
    for new in bounds(&f) {
        assert_eq!(configure(&f, &new), Err(Error::Invalid.into()));
        assert_eq!(f.client().config(), old);
    }
}

#[test]
fn configure_refuses_removing_a_held_asset_and_changing_a_pool_with_an_open_position() {
    let f = Fixture::new(true, false);
    let (e, c) = (&f.e, f.client());
    // `reserve` is in no pool list, so only its spot balance can hold it.
    f.donate(&f.reserve, 1);
    let new = dropped(&c.config(), &f.reserve);
    assert_eq!(configure(&f, &new), Err(Error::Invalid.into()));
    e.mock_all_auths();
    TokenClient::new(e, &f.reserve).burn(&f.vault, &1);
    assert_eq!(configure(&f, &new), Ok(()));
    assert_eq!(c.config(), new);

    // Supply and collateral sit on USDC (index 0), debt on XLM (index 1).
    for (supply, collateral, debt, asset) in [
        (SEED_ASSETS / 10, 0, 0, &f.usdc),
        (0, SEED_ASSETS / 10, 0, &f.usdc),
        (0, 0, SEED_ASSETS / 10, &f.xlm),
    ] {
        f.positions(supply, collateral, debt);
        let old = c.config();
        for new in pool_changes(&f, asset) {
            assert_eq!(configure(&f, &new), Err(Error::Invalid.into()));
            assert_eq!(c.config(), old);
        }
    }

    // With no position, the same three changes in turn: an asset dropped, the pool replaced (by one that answers,
    // so that the next change can read it), the pool removed.
    f.positions(0, 0, 0);
    let [_, removed, shrunk] = pool_changes(&f, &f.xlm);
    assert_eq!(configure(&f, &shrunk), Ok(()));
    let mut replaced = shrunk.clone();
    replaced.pool = Some(e.register(
        PoolFixture,
        (
            vec![e, f.usdc.clone(), f.xlm.clone(), f.risk.clone()],
            f.oracle.clone(),
        ),
    ));
    assert_eq!(configure(&f, &replaced), Ok(()));
    assert_eq!(configure(&f, &removed), Ok(()));
    assert_eq!(c.config(), removed);

    // A limits-only change does not read the pool: with the pool's reserve read failing, a pool change cannot be
    // checked and reverts, and a limits-only change applies.
    let f = Fixture::new(true, false);
    let c = f.client();
    f.e.as_contract(&f.pool, || {
        f.e.storage()
            .instance()
            .set(&symbol_short!("assets"), &Vec::<Address>::new(&f.e))
    });
    assert!(c.try_holdings().is_err());
    let [_, _, shrunk] = pool_changes(&f, &f.xlm);
    assert!(configure(&f, &shrunk).is_err());
    let mut limits = c.config();
    limits.max_slippage_bps = 50;
    assert_eq!(configure(&f, &limits), Ok(()));
    assert_eq!(c.config(), limits);
}

#[test]
fn one_configure_removes_an_asset_together_with_the_aqua_pools_entry_that_names_it() {
    let f = Fixture::new(true, false);
    let c = f.client();
    // The vault holds none of `reserve` and it is in no pool list, so only the entry can refuse its removal.
    let entry = aqua_pool(&f.e, &f.usdc, &f.reserve);
    let mut listed = c.config();
    listed.aqua_pools.push_back(entry.clone());
    assert_eq!(configure(&f, &listed), Ok(()));
    let kept = dropped(&listed, &f.reserve);
    assert_eq!(configure(&f, &kept), Err(Error::Invalid.into()));
    assert_eq!(c.config(), listed);
    let mut removed = kept;
    let i = removed.aqua_pools.first_index_of(&entry).unwrap();
    removed.aqua_pools.remove(i);
    assert_eq!(configure(&f, &removed), Ok(()));
    let config = c.config();
    assert_eq!(config, removed);
    assert!(!config.assets.iter().any(|a| a.address == f.reserve));
    assert!(!config.aqua_pools.contains(&entry));
}

#[test]
fn borrowing_is_not_switched_off_while_collateral_or_debt_is_open() {
    // On the pool double, so that debt can stand alone: collateral on USDC (index 0), debt on XLM (index 1).
    let open = SEED_ASSETS / 10;
    for (supply, collateral, debt, refused) in [
        (0, open, 0, true),
        (0, 0, open, true),
        (0, open, open, true),
        (open, 0, 0, false),
        (0, 0, 0, false),
    ] {
        for migration in [false, true] {
            let f = Fixture::new(true, true);
            let c = f.client();
            f.positions(supply, collateral, debt);
            // Read in the vault's storage: the views revert while a migration is pending.
            let stored = || {
                f.e.as_contract(&f.vault, || {
                    (crate::storage::config(&f.e), crate::storage::state(&f.e))
                })
            };
            let (on, state) = stored();
            let mut off = on.clone();
            off.borrowing = false;
            let r = if migration {
                set_schema(&f, 0);
                migrate(&f, &off)
            } else {
                configure(&f, &off)
            };
            let case = (supply, collateral, debt, migration);
            if refused {
                assert_eq!(r, Err(Error::Invalid.into()), "{case:?}");
                assert_eq!(stored(), (on, state), "{case:?}");
            } else {
                assert_eq!(r, Ok(()), "{case:?}");
                assert_eq!(c.config(), off, "{case:?}");
            }
        }
    }
    // `borrowing` true to true, with collateral and debt open: applies, and reads no position.
    let f = Fixture::new(true, true);
    f.positions(0, open, open);
    let mut config = f.client().config();
    config.max_slippage_bps = 50;
    assert_eq!(configure(&f, &config), Ok(()));
    assert!(crate::testutils::invoked(&f.e, &f.pool).is_empty());
    assert_eq!(f.client().config(), config);
}

#[test]
fn a_pending_reward_does_not_block_configure_or_migrate() {
    use crate::testutils::{ReserveEmissionData, UserEmissionData};
    let f = Fixture::new(true, false);
    let (e, c) = (&f.e, f.client());
    // A supply position on USDC with an unclaimed reward on it, as in the reward test of `tests.rs`.
    f.positions(SEED_ASSETS / 10, 0, 0);
    e.as_contract(&f.pool, || {
        e.storage().instance().set(
            &(symbol_short!("emission"), 1u32),
            &ReserveEmissionData {
                expiration: e.ledger().timestamp() + 100,
                eps: 100_000_000,
                index: 1_000_000_000_000_000,
                last_time: e.ledger().timestamp() - 1,
            },
        );
        e.storage().persistent().set(
            &(f.vault.clone(), 1u32),
            &UserEmissionData {
                index: 0,
                accrued: 1,
            },
        );
    });
    let total = c.total_assets();
    // The position still refuses a change of its pool, as `Invalid` and not as `Rewards`.
    let old = c.config();
    for new in pool_changes(&f, &f.usdc) {
        assert_eq!(configure(&f, &new), Err(Error::Invalid.into()));
    }
    assert_eq!(c.config(), old);
    // An asset the vault does not hold is removed by the configuration call, and another by a migration.
    let new = dropped(&old, &f.reserve);
    assert_eq!(configure(&f, &new), Ok(()));
    assert_eq!(c.config(), new);
    let [_, _, shrunk] = pool_changes(&f, &f.risk);
    set_schema(&f, 0);
    assert_eq!(migrate(&f, &shrunk), Ok(()));
    assert_eq!(c.config(), shrunk);
    assert_eq!(c.total_assets(), total);
}

#[test]
fn configure_writes_only_the_configuration_and_the_state_version() {
    let f = Fixture::new(false, false);
    let (e, c) = (&f.e, f.client());
    f.deposit(SEED_ASSETS);
    let plan = f.plan(
        vec![e, Action::Swap(f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 40))],
        0,
    );
    e.mock_all_auths();
    c.approve(&f.user, &f.executor, &123, &999_999);
    c.announce(&Change::Resume);
    e.mock_auths(&[]);
    let (instance_before, persistent_before) = (instance(&f), persistent(&f));
    let (state, target, pending) = (c.state(), c.target(), c.pending_change());
    for k in [
        Key::Balance(f.user.clone()),
        Key::Allowance(f.user.clone(), f.executor.clone()),
    ] {
        assert!(persistent_before.contains_key(k.into_val(e)));
    }
    let mut new = c.config();
    new.max_slippage_bps = 50;
    assert_eq!(configure(&f, &new), Ok(()));
    assert_eq!(c.config(), new);
    let after = instance(&f);
    assert_eq!(
        without(&f, after, &[Key::Config, Key::State]),
        without(&f, instance_before, &[Key::Config, Key::State])
    );
    assert_eq!(persistent(&f), persistent_before);
    // Of the state, only the version moves, so a plan built under the old configuration no longer applies.
    assert_eq!(
        c.state(),
        State {
            version: state.version + 1,
            ..state
        }
    );
    assert_eq!(c.target(), target);
    assert_eq!(c.pending_change(), pending);
    f.auth(&f.executor, "execute", (plan.clone(),).into_val(e));
    assert_eq!(c.try_execute(&plan), Err(Ok(Error::Replay.into())));

    // A change of the asset list also removes the published target, and writes nothing else.
    let (before, state) = (instance(&f), c.state());
    let mut new = c.config();
    kind(&mut new, &f.risk, AssetKind::Reward);
    assert_eq!(configure(&f, &new), Ok(()));
    let after = instance(&f);
    assert!(before.contains_key(Key::Target.into_val(e)));
    assert!(!after.contains_key(Key::Target.into_val(e)));
    assert_eq!(
        without(&f, after, &[Key::Config, Key::State]),
        without(&f, before, &[Key::Config, Key::State, Key::Target])
    );
    assert_eq!(
        c.state(),
        State {
            version: state.version + 1,
            ..state
        }
    );
    assert_eq!(persistent(&f), persistent_before);
    f.auth(&f.executor, "execute", (plan.clone(),).into_val(e));
    assert_eq!(c.try_execute(&plan), Err(Ok(Error::Target.into())));
}

#[test]
fn a_change_of_a_value_the_target_rules_read_removes_the_published_target_and_a_limit_change_keeps_it(
) {
    // Each change but the last, a limit, removes the target.
    let changes: [fn(&Fixture, &mut Config); 5] = [
        |_, c| c.borrowing = true,
        |_, c| c.max_debt_bps = 2000,
        |f, c| remove(&mut c.pool_assets, &f.risk),
        // No position is open in the pool.
        |f, c| c.pool = Some(Address::generate(&f.e)),
        |_, c| c.max_slippage_bps = 50,
    ];
    for (i, change) in changes.iter().enumerate() {
        let f = Fixture::new(true, false);
        let (e, c) = (&f.e, f.client());
        let target = f.target(0);
        f.auth(&f.executor, "publish_target", (target.clone(),).into_val(e));
        c.publish_target(&target);
        let mut new = c.config();
        change(&f, &mut new);
        assert_eq!(configure(&f, &new), Ok(()));
        let stored = e.as_contract(&f.vault, || {
            e.storage().instance().get::<_, Target>(&Key::Target)
        });
        assert_eq!(stored, (i == 4).then_some(target), "{i}");
    }
}

#[test]
fn configure_reverts_after_lock() {
    let f = Fixture::new(false, false);
    let config = f.client().config();
    f.auth(&f.admin, "lock", ().into_val(&f.e));
    f.client().lock();
    assert_eq!(configure(&f, &config), Err(Error::Locked.into()));
}

#[test]
fn no_entry_point_runs_while_a_migration_is_pending() {
    let f = Fixture::new(false, false);
    let (e, c) = (&f.e, f.client());
    let zero = BytesN::from_array(e, &[0; 32]);
    let config = c.config();
    let calls = calls(&f, &zero, &zero);
    set_schema(&f, 0);
    e.mock_all_auths();
    let ungated = [
        "__constructor",
        "upgrade",
        "migrate",
        "schema_version",
        "locked",
        "authority",
    ];
    let gated: std::vec::Vec<_> = calls.iter().filter(|(n, _)| !ungated.contains(n)).collect();
    for (name, args) in &gated {
        assert_eq!(
            call(&f, name, args.clone()),
            Err(Error::Schema.into()),
            "{name}"
        );
    }
    let mut called: std::vec::Vec<_> = gated
        .iter()
        .map(|(n, _)| std::string::String::from(*n))
        .collect();
    called.sort();
    let mut spec = wasm_functions(VAULT_WASM);
    spec.retain(|n| !ungated.contains(&n.as_str()));
    assert_eq!(called, spec);
    assert_eq!(c.schema_version(), 0);
    assert!(!c.locked());
    c.migrate(&config);
    for (name, args) in &gated {
        assert_ne!(
            call(&f, name, args.clone()),
            Err(Error::Schema.into()),
            "{name}"
        );
    }
}

#[test]
fn migrate_writes_only_the_listed_values_and_a_second_migration_is_a_no_op() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.deposit(SEED_ASSETS);
    let mut new = c.config();
    new.max_slippage_bps = 50;
    let state = c.state();
    set_schema(&f, 0);
    let before = instance(&f);
    assert_eq!(migrate(&f, &new), Ok(()));
    vault_events(
        &f,
        &[
            (
                (symbol_short!("configure"), 2u32).into_val(&f.e),
                (state.version + 1, new.clone()).into_val(&f.e),
            ),
            (
                (symbol_short!("migrate"), 1u32).into_val(&f.e),
                (0u32, SCHEMA).into_val(&f.e),
            ),
        ],
    );
    assert_eq!(c.schema_version(), SCHEMA);
    assert_eq!(c.config(), new);
    assert_eq!(
        c.state(),
        State {
            version: state.version + 1,
            ..state
        }
    );
    let after = instance(&f);
    assert_eq!(
        without(&f, after.clone(), &[Key::Config, Key::Schema, Key::State]),
        without(&f, before, &[Key::Config, Key::Schema, Key::State])
    );
    let mut other = new.clone();
    other.max_slippage_bps = 10;
    assert_eq!(migrate(&f, &other), Ok(()));
    vault_events(&f, &[]);
    assert_eq!(instance(&f), after);
    assert_eq!(c.config(), new);
}

#[test]
fn migrate_refuses_every_write_outside_the_list_and_the_removal_of_a_held_asset_or_an_open_pool() {
    let f = Fixture::new(true, false);
    let c = f.client();
    f.donate(&f.reserve, 1);
    f.positions(SEED_ASSETS / 10, 0, 0);
    let mut cases = outside(&f);
    cases.push(bounds(&f).remove(4));
    cases.push(dropped(&c.config(), &f.reserve));
    cases.push(pool_changes(&f, &f.usdc)[0].clone());
    assert_eq!(cases.len(), 10);
    set_schema(&f, 0);
    for new in cases {
        assert_eq!(migrate(&f, &new), Err(Error::Invalid.into()));
        assert_eq!(c.schema_version(), 0);
    }
}

#[test]
fn migrate_refuses_a_stored_schema_ahead_of_the_code() {
    let f = Fixture::new(false, false);
    let config = f.client().config();
    let wasm = f.e.deployer().upload_contract_wasm(VAULT_WASM);
    set_schema(&f, SCHEMA + 1);
    assert_eq!(migrate(&f, &config), Err(Error::Schema.into()));
    f.auth(&f.admin, "upgrade", (wasm.clone(),).into_val(&f.e));
    assert_eq!(f.client().try_upgrade(&wasm), Ok(Ok(())));
}

#[test]
fn lock_is_refused_while_a_migration_is_pending() {
    let f = Fixture::new(false, false);
    set_schema(&f, 0);
    f.auth(&f.admin, "lock", ().into_val(&f.e));
    assert_eq!(f.client().try_lock(), Err(Ok(Error::Schema.into())));
    assert!(!f.client().locked());
}

#[test]
fn after_lock_upgrade_migrate_configure_and_lock_revert_and_no_entry_point_clears_the_flag() {
    let f = Fixture::new(false, false);
    let (e, c) = (&f.e, f.client());
    let config = c.config();
    let wasm = e.deployer().upload_contract_wasm(VAULT_WASM);
    let calls = calls(&f, &BytesN::from_array(e, &[0; 32]), &wasm);
    f.auth(&f.admin, "lock", ().into_val(e));
    c.lock();
    vault_events(
        &f,
        &[((symbol_short!("lock"), 1u32).into_val(e), true.into_val(e))],
    );
    e.mock_all_auths();
    let flag = || e.as_contract(&f.vault, || e.storage().instance().get(&Key::Locked));
    let four = ["upgrade", "migrate", "configure", "lock"];
    let mut called = std::vec::Vec::new();
    // Every exported function but the constructor, the four locked ones included; the flag is read after each.
    for (name, args) in calls.iter() {
        let r = call(&f, name, args.clone());
        if four.contains(name) {
            assert_eq!(r, Err(Error::Locked.into()), "{name}");
        }
        assert_eq!(flag(), Some(true), "{name}");
        called.push(std::string::String::from(*name));
    }
    called.sort();
    let mut spec = wasm_functions(VAULT_WASM);
    spec.retain(|n| n != "__constructor");
    assert_eq!(called, spec);
    assert!(c.locked());
    assert_eq!(c.config(), config);
}

#[test]
fn after_lock_a_timelocked_fee_change_a_role_change_and_resume_still_apply() {
    let f = Fixture::new(false, false);
    let (e, c) = (&f.e, f.client());
    e.mock_all_auths();
    c.lock();
    let fees = Fees {
        management_bps: 300,
        performance_bps: 3000,
        recipient: f.recipient.clone(),
    };
    let executor = Address::generate(e);
    let apply = |change: Change| {
        let hash = c.announce(&change);
        f.advance(0, ROLE_DELAY);
        c.apply_change(&hash);
    };
    apply(Change::Fees(fees.clone()));
    apply(Change::Role(Role::Executor, executor.clone()));
    c.pause();
    apply(Change::Resume);
    assert_eq!(c.config().fees, fees);
    assert_eq!(c.config().executor, executor);
    assert!(!c.state().paused);
    assert!(c.locked());
}

#[test]
fn fee_ceilings_are_300_and_3000_bps() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.e.mock_all_auths();
    let fees = |management_bps, performance_bps| {
        Change::Fees(Fees {
            management_bps,
            performance_bps,
            recipient: f.recipient.clone(),
        })
    };
    let hash = c.announce(&fees(300, 3000));
    f.advance(0, ROLE_DELAY);
    c.apply_change(&hash);
    assert_eq!(c.config().fees.management_bps, 300);
    assert_eq!(c.config().fees.performance_bps, 3000);
    for change in [fees(301, 3000), fees(300, 3001)] {
        assert_eq!(c.try_announce(&change), Err(Ok(Error::Invalid.into())));
    }
}
