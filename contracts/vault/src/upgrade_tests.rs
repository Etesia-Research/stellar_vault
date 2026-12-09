extern crate std;
use crate::{
    configure_tests::{call, calls},
    storage::Key,
    testutils::{
        refused, wasm_functions, wasm_imports, Fixture, VAULT_WASM, VAULT_WASM_2, VAULT_WASM_3,
        VAULT_WASM_FIELD,
    },
    types::*,
};
use soroban_sdk::{
    symbol_short,
    testutils::{
        storage::{Instance as _, Persistent as _},
        Events as _,
    },
    token::TokenClient,
    vec,
    xdr::{ContractEventBody, ContractEventType, ScAddress, ScVal, ScVec},
    BytesN, Executable, IntoVal, Map, Symbol, TryFromVal, Val, Vec,
};

/// The three builds; build `k` is `BUILDS[k - 1]` and stores schema `k`.
const BUILDS: [&[u8]; 3] = [VAULT_WASM, VAULT_WASM_2, VAULT_WASM_3];
/// The functions that run whatever the stored schema.
const UNGATED: [&str; 4] = ["upgrade", "migrate", "schema_version", "locked"];

/// The three builds uploaded: `hashes(f)[k - 1]` is build `k`.
fn hashes(f: &Fixture) -> [BytesN<32>; 3] {
    BUILDS.map(|w| f.e.deployer().upload_contract_wasm(w))
}
fn upgrade(f: &Fixture, hash: &BytesN<32>) -> Result<(), soroban_sdk::Error> {
    f.auth(&f.admin, "upgrade", (hash.clone(),).into_val(&f.e));
    call(f, "upgrade", (hash.clone(),).into_val(&f.e))
}
fn migrate(f: &Fixture, config: &Config) -> Result<(), soroban_sdk::Error> {
    f.auth(&f.admin, "migrate", (config.clone(),).into_val(&f.e));
    call(f, "migrate", (config.clone(),).into_val(&f.e))
}
fn instance(f: &Fixture) -> Map<Val, Val> {
    f.e.as_contract(&f.vault, || f.e.storage().instance().all())
}
fn persistent(f: &Fixture) -> Map<Val, Val> {
    f.e.as_contract(&f.vault, || f.e.storage().persistent().all())
}
fn vault_events(f: &Fixture, expected: &[(Vec<Val>, Val)]) {
    let mut all = Vec::new(&f.e);
    for (topics, data) in expected {
        all.push_back((f.vault.clone(), topics.clone(), *data));
    }
    assert_eq!(f.e.events().all().filter_by_contract(&f.vault), all);
}
/// The two events of a migration from schema `from` to `to` that leaves `State.version` at `version`.
fn migrate_events(
    f: &Fixture,
    from: u32,
    to: u32,
    version: u32,
    config: &Config,
) -> [(Vec<Val>, Val); 2] {
    [
        (
            (symbol_short!("configure"), 1u32).into_val(&f.e),
            (version, config.clone()).into_val(&f.e),
        ),
        (
            (symbol_short!("migrate"), 1u32).into_val(&f.e),
            (from, to).into_val(&f.e),
        ),
    ]
}
/// `v` as the views read after `n` migrations: each raises `State.version` by one and changes nothing else.
fn migrated(mut v: Views, n: u32) -> Views {
    v.1.version += n;
    v
}
/// A vault registered from build 1 with state in every stored shape: a user balance, an allowance, a published
/// target, an executed plan (nonce 1), a pending change and settled fees (a recipient balance).
fn stocked() -> Fixture {
    let f = Fixture::from_wasm(VAULT_WASM, false, false);
    {
        let (e, c) = (&f.e, f.client());
        f.deposit(SEED_ASSETS);
        f.advance(YEAR, 100);
        f.auth(&f.executor, "collect_fees", ().into_val(e));
        c.collect_fees();
        let plan = f.plan(
            vec![e, Action::Swap(f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 40))],
            0,
        );
        f.auth(&f.executor, "execute", (plan.clone(),).into_val(e));
        c.execute(&plan);
        e.mock_all_auths();
        c.approve(&f.user, &f.executor, &123, &999_999);
        c.announce(&Change::Fees(Fees {
            management_bps: 200,
            performance_bps: 2000,
            recipient: f.recipient.clone(),
        }));
        e.mock_auths(&[]);
        assert_eq!(c.state().nonce, 1);
        assert!(c.balance(&f.recipient) > 0);
    }
    f
}
/// Every value the views read from stored state.
type Views = (
    Config,
    State,
    Target,
    Option<Pending>,
    i128,
    i128,
    i128,
    i128,
    i128,
);
fn views(f: &Fixture) -> Views {
    let c = f.client();
    (
        c.config(),
        c.state(),
        c.target(),
        c.pending_change(),
        c.balance(&f.user),
        c.balance(&f.recipient),
        c.allowance(&f.user, &f.executor),
        c.total_supply(),
        c.total_assets(),
    )
}
/// A vault registered from build 1 and brought to build `k` by an `upgrade` and a `migrate` per step, with the three
/// builds uploaded.
fn at_build(k: usize) -> (Fixture, [BytesN<32>; 3]) {
    let f = Fixture::from_wasm(VAULT_WASM, false, false);
    let hashes = hashes(&f);
    let config = f.client().config();
    for hash in &hashes[1..k] {
        assert_eq!(upgrade(&f, hash), Ok(()));
        assert_eq!(migrate(&f, &config), Ok(()));
    }
    assert_eq!(f.client().schema_version(), k as u32);
    (f, hashes)
}
/// Calls every exported function of the spec but `__constructor` and `skip` once under `mock_all_auths`, after
/// checking that the caller table names each of them, and returns each result.
fn every(
    f: &Fixture,
    calls: &[(&'static str, Vec<Val>)],
    skip: &[&str],
) -> std::vec::Vec<(&'static str, Result<(), soroban_sdk::Error>)> {
    let mut named: std::vec::Vec<_> = calls
        .iter()
        .filter(|(n, _)| !skip.contains(n))
        .map(|(n, _)| std::string::String::from(*n))
        .collect();
    named.sort();
    let mut spec = wasm_functions(VAULT_WASM);
    spec.retain(|n| n != "__constructor" && !skip.contains(&n.as_str()));
    assert_eq!(named, spec);
    f.e.mock_all_auths();
    calls
        .iter()
        .filter(|(n, _)| !skip.contains(n))
        .map(|(n, args)| (*n, call(f, n, args.clone())))
        .collect()
}

#[test]
fn the_three_builds_are_schema_1_2_and_3() {
    for (k, wasm) in BUILDS.iter().enumerate() {
        let f = Fixture::from_wasm(wasm, false, false);
        assert_eq!(f.client().schema_version(), k as u32 + 1);
    }
}

#[test]
fn the_sdk_update_call_replaces_the_executable_keeps_storage_and_does_not_run_the_constructor_again(
) {
    let f = stocked();
    let (e, c) = (&f.e, f.client());
    let [one, two, _] = hashes(&f);
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(one.clone())));
    let (instance_before, persistent_before) = (instance(&f), persistent(&f));
    let usdc = TokenClient::new(e, &f.usdc);
    let cash = usdc.balance(&f.vault);

    assert_eq!(upgrade(&f, &two), Ok(()));
    // Read before the next call: each top-level call clears the recorded auths and events.
    assert_eq!(
        e.auths(),
        f.authorized(&f.admin, "upgrade", (two.clone(),).into_val(e))
    );
    // The `upgrade` event is the only contract event: no `init`, and no seed transfer.
    vault_events(
        &f,
        &[(
            (symbol_short!("upgrade"), 1u32).into_val(e),
            two.clone().into_val(e),
        )],
    );
    assert_eq!(e.events().all().events().len(), 1);
    // `events().all()` keeps contract events only; the host's own record holds the system event.
    let ScVal::Address(ScAddress::Contract(vault)) =
        ScVal::try_from_val(e, &f.vault.to_val()).unwrap()
    else {
        panic!()
    };
    let wasm = |h: &BytesN<32>| (Symbol::new(e, "Wasm"), h.clone());
    let topics: Val = (Symbol::new(e, "executable_update"), wasm(&one), wasm(&two)).into_val(e);
    let system: std::vec::Vec<_> = e
        .host()
        .get_events()
        .unwrap()
        .0
        .into_iter()
        .filter(|h| h.event.type_ == ContractEventType::System)
        .map(|h| {
            let ContractEventBody::V0(body) = h.event.body;
            (
                h.failed_call,
                h.event.contract_id,
                ScVal::Vec(Some(ScVec(body.topics))),
                body.data,
            )
        })
        .collect();
    assert_eq!(
        system,
        std::vec![(
            false,
            Some(vault),
            ScVal::try_from_val(e, &topics).unwrap(),
            ScVal::try_from_val(e, &Vec::<Val>::new(e).to_val()).unwrap(),
        )]
    );

    assert_eq!(f.vault.executable(), Some(Executable::Wasm(two)));
    assert_eq!(instance(&f), instance_before);
    assert_eq!(
        e.as_contract(&f.vault, || e
            .storage()
            .instance()
            .get::<_, bool>(&Key::Guard)),
        Some(false)
    );
    assert_eq!(persistent(&f), persistent_before);
    for k in [
        Key::Balance(f.user.clone()),
        Key::Balance(f.recipient.clone()),
        Key::Allowance(f.user.clone(), f.executor.clone()),
    ] {
        assert!(persistent_before.contains_key(k.into_val(e)));
    }
    assert_eq!(usdc.balance(&f.vault), cash);
    assert_eq!(c.schema_version(), 1);
    // Build 2's code answers: it refuses a stored schema 1.
    assert_eq!(c.try_total_supply(), Err(Ok(Error::Schema.into())));
}

#[test]
fn storage_written_by_the_previous_build_decodes_and_is_equal_after_upgrade_and_migration() {
    let f = stocked();
    let (e, c) = (&f.e, f.client());
    let [_, two, _] = hashes(&f);
    let before = views(&f);
    let config = before.0.clone();
    assert_eq!(upgrade(&f, &two), Ok(()));
    assert_eq!(migrate(&f, &config), Ok(()));
    assert_eq!(
        e.auths(),
        f.authorized(&f.admin, "migrate", (config.clone(),).into_val(e))
    );
    vault_events(&f, &migrate_events(&f, 1, 2, before.1.version + 1, &config));
    assert_eq!(c.schema_version(), 2);
    assert_eq!(views(&f), migrated(before.clone(), 1));

    // The timelock matures; a new target, an execute, a deposit, a withdraw and the pending change all run.
    f.advance(0, ROLE_DELAY);
    e.mock_all_auths();
    let mut target = f.target(0);
    target.epoch = 2;
    let plan = Plan {
        target: c.publish_target(&target),
        epoch: 2,
        nonce: 1,
        version: before.1.version + 1,
        deadline: target.expiry,
        actions: vec![
            e,
            Action::Swap(f.swap(&f.usdc, &f.reserve, SEED_ASSETS / 40)),
        ],
    };
    c.execute(&plan);
    assert_eq!(c.state().nonce, 2);
    let shares = c.deposit(&SEED_ASSETS, &f.user, &f.user, &f.user);
    assert_eq!(c.balance(&f.user), before.4 + shares);
    c.withdraw(&(SEED_ASSETS / 2), &f.user, &f.user, &f.user);
    c.apply_change(&before.3.unwrap().hash);
    assert_eq!(c.config().fees.management_bps, 200);
    assert_eq!(c.pending_change(), None);
}

#[test]
fn no_entry_point_runs_between_an_upgrade_and_its_migration() {
    let (f, [_, two, _]) = at_build(1);
    let (e, c, u) = (&f.e, f.client(), &f.user);
    f.deposit(SEED_ASSETS);
    let mut plan = f.plan(
        vec![e, Action::Swap(f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 40))],
        0,
    );
    // The migration raises `State.version`.
    plan.version += 1;
    let config = c.config();
    // In an order in which each succeeds once the migration has run.
    let calls: [(&str, Vec<Val>); 8] = [
        ("total_assets", ().into_val(e)),
        ("execute", (plan,).into_val(e)),
        ("deposit", (SEED_ASSETS, u, u, u).into_val(e)),
        ("withdraw", (SEED_ASSETS / 2, u, u, u).into_val(e)),
        ("pause", ().into_val(e)),
        ("announce", (Change::Resume,).into_val(e)),
        ("configure", (config.clone(),).into_val(e)),
        ("lock", ().into_val(e)),
    ];
    assert_eq!(upgrade(&f, &two), Ok(()));
    e.mock_all_auths();
    for (name, args) in &calls {
        assert_eq!(
            call(&f, name, args.clone()),
            Err(Error::Schema.into()),
            "{name}"
        );
    }
    let args: Vec<Val> = (config.clone(),).into_val(e);
    f.auth(&f.user, "migrate", args.clone());
    refused(&f.e, call(&f, "migrate", args), &f.admin);
    assert_eq!(c.schema_version(), 1);
    assert_eq!(migrate(&f, &config), Ok(()));
    e.mock_all_auths();
    for (name, args) in &calls {
        assert_eq!(call(&f, name, args.clone()), Ok(()), "{name}");
    }
    assert!(c.locked());
}

#[test]
fn a_second_migration_is_a_no_op() {
    let (f, [_, two, _]) = at_build(1);
    let c = f.client();
    let config = c.config();
    assert_eq!(upgrade(&f, &two), Ok(()));
    assert_eq!(migrate(&f, &config), Ok(()));
    vault_events(&f, &migrate_events(&f, 1, 2, 2, &config));
    let after = instance(&f);
    let mut other = config.clone();
    other.max_slippage_bps = 10;
    assert_eq!(migrate(&f, &other), Ok(()));
    vault_events(&f, &[]);
    assert_eq!(instance(&f), after);
    assert_eq!(c.config(), config);
    assert_eq!(c.schema_version(), 2);
}

#[test]
fn three_builds_upgrade_in_order_and_each_exposes_upgrade_and_lock() {
    let f = stocked();
    let (e, c) = (&f.e, f.client());
    let hashes = hashes(&f);
    let before = views(&f);
    let config = before.0.clone();
    let persistent_before = persistent(&f);
    // A migration that changes no value writes the schema and the state version only.
    let rest = |mut m: Map<Val, Val>| {
        m.remove(Key::Schema.into_val(e));
        m.remove(Key::State.into_val(e));
        m
    };
    for k in [2, 3] {
        let last = instance(&f);
        assert_eq!(upgrade(&f, &hashes[k - 1]), Ok(()));
        assert_eq!(
            f.vault.executable(),
            Some(Executable::Wasm(hashes[k - 1].clone()))
        );
        assert_eq!(c.schema_version(), k as u32 - 1);
        assert_eq!(instance(&f), last);
        assert_eq!(migrate(&f, &config), Ok(()));
        let n = k as u32 - 1;
        vault_events(
            &f,
            &migrate_events(&f, n, n + 1, before.1.version + n, &config),
        );
        assert_eq!(c.schema_version(), k as u32);
        assert_eq!(rest(instance(&f)), rest(last));
        assert_eq!(persistent(&f), persistent_before);
        assert_eq!(views(&f), migrated(before.clone(), n));
    }

    let spec = wasm_functions(VAULT_WASM);
    for wasm in BUILDS {
        assert_eq!(wasm_functions(wasm), spec);
    }
    for name in [
        "upgrade",
        "lock",
        "migrate",
        "locked",
        "schema_version",
        "authority",
    ] {
        assert!(spec.iter().any(|n| n == name), "{name}");
    }

    for k in 1..=3 {
        let (f, hashes) = at_build(k);
        f.auth(&f.admin, "lock", ().into_val(&f.e));
        f.client().lock();
        assert!(f.client().locked());
        assert_eq!(upgrade(&f, &hashes[k % 3]), Err(Error::Locked.into()));
    }
}

#[test]
fn an_upgrade_without_its_migration_is_rolled_back_by_a_second_upgrade() {
    let zero = |f: &Fixture| BytesN::from_array(&f.e, &[0; 32]);

    // 1 -> 2 with no migration -> 1.
    let (f, [one, two, _]) = at_build(1);
    let table = calls(&f, &zero(&f), &one);
    assert_eq!(upgrade(&f, &two), Ok(()));
    assert_eq!(f.client().try_total_supply(), Err(Ok(Error::Schema.into())));
    assert_eq!(upgrade(&f, &one), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(one)));
    assert_eq!(f.client().schema_version(), 1);
    for (name, r) in every(&f, &table, &UNGATED) {
        assert_ne!(r, Err(Error::Schema.into()), "{name}");
    }

    // 1 -> 2 -> migrate -> 1: the stored schema is ahead of the code, and only `upgrade` (and the two ungated
    // views) run.
    let (f, [one, two, _]) = at_build(2);
    let table = calls(&f, &zero(&f), &two);
    assert_eq!(upgrade(&f, &one), Ok(()));
    assert_eq!(f.client().schema_version(), 2);
    assert!(!f.client().locked());
    for (name, r) in every(&f, &table, &["upgrade", "schema_version", "locked"]) {
        assert_eq!(r, Err(Error::Schema.into()), "{name}");
    }
    assert_eq!(upgrade(&f, &two), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(two)));
    for (name, r) in every(&f, &table, &UNGATED) {
        assert_ne!(r, Err(Error::Schema.into()), "{name}");
    }
}

/// The stored `Config` as the map of its fields.
fn stored_config(f: &Fixture) -> Map<Symbol, Val> {
    f.e.as_contract(&f.vault, || {
        f.e.storage().instance().get(&Key::Config).unwrap()
    })
}
/// `upgrade` to `hash` reverts on the admin's missing authorization when a user authorizes it: the running code found
/// the admin in the stored `Config`.
fn upgrade_needs_the_admin(f: &Fixture, hash: &BytesN<32>) {
    let args: Vec<Val> = (hash.clone(),).into_val(&f.e);
    f.auth(&f.user, "upgrade", args.clone());
    refused(&f.e, call(f, "upgrade", args), &f.admin);
}

#[test]
fn a_build_with_one_more_config_field_upgrades_over_schema_1_storage_and_rolls_back_with_no_migration(
) {
    let f = stocked();
    let c = f.client();
    let [one, _, _] = hashes(&f);
    let field = f.e.deployer().upload_contract_wasm(VAULT_WASM_FIELD);
    let (before, storage) = (views(&f), instance(&f));
    assert_eq!(stored_config(&f).len(), 20);
    assert_eq!(upgrade(&f, &field), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(field.clone())));
    assert_eq!(c.try_total_supply(), Err(Ok(Error::Schema.into())));
    // The later build's `upgrade` runs over schema 1's `Config`, which lacks its added field.
    upgrade_needs_the_admin(&f, &one);
    assert_eq!(upgrade(&f, &one), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(one)));
    assert_eq!(instance(&f), storage);
    assert_eq!(views(&f), before);
}

#[test]
fn the_schema_1_build_runs_upgrade_over_storage_that_a_build_with_one_more_config_field_migrated() {
    let f = stocked();
    let (e, c) = (&f.e, f.client());
    let [one, _, _] = hashes(&f);
    let field = e.deployer().upload_contract_wasm(VAULT_WASM_FIELD);
    let before = views(&f);
    assert_eq!(upgrade(&f, &field), Ok(()));
    // The later build's migration: schema 1's `Config` with the added field. The native client's `Config` has no
    // such field, so the configuration goes and comes back as a map.
    let name = Symbol::new(e, "max_health_bps");
    let mut config = stored_config(&f);
    assert!(!config.contains_key(name.clone()));
    config.set(name, 20_000u32.into_val(e));
    let args: Vec<Val> = (config.clone(),).into_val(e);
    f.auth(&f.admin, "migrate", args.clone());
    assert_eq!(call(&f, "migrate", args), Ok(()));
    assert_eq!(c.schema_version(), 2);
    assert_eq!(stored_config(&f), config);
    assert_eq!(config.len(), 21);
    let read: Map<Symbol, Val> = e.invoke_contract(&f.vault, &Symbol::new(e, "config"), vec![e]);
    assert_eq!(read, config);
    assert_eq!((c.total_supply(), c.total_assets()), (before.7, before.8));

    // Back to the schema 1 build, with no migration: its `Config` has one field fewer than the stored one. It
    // refuses every gated call, and its `upgrade` still finds the admin and runs.
    assert_eq!(upgrade(&f, &one), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(one.clone())));
    assert_eq!(c.schema_version(), 2);
    assert_eq!(c.try_total_supply(), Err(Ok(Error::Schema.into())));
    upgrade_needs_the_admin(&f, &field);
    assert_eq!(upgrade(&f, &field), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(field)));
    assert_eq!(stored_config(&f), config);
    assert_eq!((c.total_supply(), c.total_assets()), (before.7, before.8));
    f.deposit(SEED_ASSETS);
    assert!(c.balance(&f.user) > before.4);
}

#[test]
fn an_unauthorized_upgrade_lock_or_migrate_reverts() {
    let (f, [one, two, _]) = at_build(1);
    let e = &f.e;
    let config = f.client().config();
    let cases: [(&str, Vec<Val>); 3] = [
        ("upgrade", (two,).into_val(e)),
        ("lock", ().into_val(e)),
        ("migrate", (config,).into_val(e)),
    ];
    for (name, args) in cases {
        e.mock_auths(&[]);
        refused(&f.e, call(&f, name, args.clone()), &f.admin);
        for who in [&f.executor, &f.guardian, &f.user] {
            f.auth(who, name, args.clone());
            refused(&f.e, call(&f, name, args.clone()), &f.admin);
        }
    }
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(one)));
    assert!(!f.client().locked());
}

#[test]
fn after_lock_every_upgrade_and_migration_reverts_on_every_build() {
    for k in 1..=3 {
        let (f, hashes) = at_build(k);
        let (e, c) = (&f.e, f.client());
        let config = c.config();
        f.auth(&f.admin, "lock", ().into_val(e));
        c.lock();
        assert_eq!(e.auths(), f.authorized(&f.admin, "lock", ().into_val(e)));
        vault_events(
            &f,
            &[((symbol_short!("lock"), 1u32).into_val(e), true.into_val(e))],
        );
        for hash in &hashes {
            assert_eq!(upgrade(&f, hash), Err(Error::Locked.into()));
        }
        assert_eq!(migrate(&f, &config), Err(Error::Locked.into()));
        f.auth(&f.admin, "lock", ().into_val(e));
        assert_eq!(c.try_lock(), Err(Ok(Error::Locked.into())));
        assert_eq!(
            f.vault.executable(),
            Some(Executable::Wasm(hashes[k - 1].clone()))
        );
        assert_eq!(c.schema_version(), k as u32);
        assert!(c.locked());
    }
}

#[test]
fn the_only_executable_change_is_the_wasm_update_inside_upgrade() {
    for wasm in BUILDS {
        let imports = wasm_imports(wasm);
        let has = |field: &str| imports.contains(&("l".into(), field.into()));
        assert!(has("6"));
        assert!(!has("j"));
        assert!(!has("h"));
    }
    let sources = [
        ("lib.rs", include_str!("lib.rs")),
        ("upgrade.rs", include_str!("upgrade.rs")),
        ("governance.rs", include_str!("governance.rs")),
        ("execution.rs", include_str!("execution.rs")),
        ("storage.rs", include_str!("storage.rs")),
        ("fees.rs", include_str!("fees.rs")),
        ("pricing.rs", include_str!("pricing.rs")),
        ("blend.rs", include_str!("blend.rs")),
        ("token.rs", include_str!("token.rs")),
        ("math.rs", include_str!("math.rs")),
        ("types.rs", include_str!("types.rs")),
    ];
    let found = |text: &str| -> std::vec::Vec<(&str, usize)> {
        sources
            .iter()
            .map(|(name, source)| (*name, source.matches(text).count()))
            .filter(|(_, n)| *n > 0)
            .collect()
    };
    assert_eq!(
        found("update_current_contract"),
        std::vec![("upgrade.rs", 1)]
    );
    assert_eq!(found("executable_refs"), std::vec![]);
}
