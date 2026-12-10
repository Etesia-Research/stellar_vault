extern crate std;
use crate::{
    configure_tests::{aqua_pool, call, calls, without},
    storage::Key,
    testutils::{
        refused, wasm_functions, wasm_imports, Fixture, VAULT_WASM, VAULT_WASM_1, VAULT_WASM_3,
        VAULT_WASM_4,
    },
    types::*,
};
use soroban_sdk::{
    contracttype, symbol_short,
    testutils::{
        storage::{Instance as _, Persistent as _},
        Address as _, Events as _,
    },
    token::TokenClient,
    vec,
    xdr::{ContractEventBody, ContractEventType, ScAddress, ScVal, ScVec},
    Address, BytesN, Executable, FromVal, IntoVal, Map, Symbol, TryFromVal, Val, Vec,
};

/// The four builds; build `k` is `BUILDS[k - 1]` and stores schema `k`. Build 1 is the previous release, built from
/// its source; build 2 is this release; builds 3 and 4 are this release's code at a later schema.
const BUILDS: [&[u8]; 4] = [VAULT_WASM_1, VAULT_WASM, VAULT_WASM_3, VAULT_WASM_4];
/// The functions of this release that run whatever the stored schema.
const UNGATED: [&str; 5] = [
    "upgrade",
    "migrate",
    "schema_version",
    "locked",
    "authority",
];

/// Schema 1's target (target v1), as the previous release's `publish_target` takes it and its `target` returns it.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TargetV1 {
    pub network: BytesN<32>,
    pub vault: Address,
    pub epoch: u64,
    pub expiry: u64,
    pub model: BytesN<32>,
    pub dataset: BytesN<32>,
    pub holdings: BytesN<32>,
    pub assets: Vec<Address>,
    pub weights: Vec<u32>,
    pub yield_bps: u32,
    pub equity: i128,
    pub supply: i128,
}

/// The four builds uploaded: `hashes(f)[k - 1]` is build `k`.
fn hashes(f: &Fixture) -> [BytesN<32>; 4] {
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
            (symbol_short!("configure"), 2u32).into_val(&f.e),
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
/// A vault registered from build 2 with state in every stored shape: a user balance, an allowance, a published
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
/// A vault registered from build 1 or 2, and brought from build 2 to build `k` by an `upgrade` and a `migrate` per
/// step, with the four builds uploaded.
fn at_build(k: usize) -> (Fixture, [BytesN<32>; 4]) {
    let f = Fixture::from_wasm(BUILDS[k.min(2) - 1], false, false);
    let hashes = hashes(&f);
    for hash in hashes.get(2..k).unwrap_or_default() {
        let config = f.client().config();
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
fn the_four_builds_are_schema_1_2_3_and_4() {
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
    let [_, two, three, _] = hashes(&f);
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(two.clone())));
    let (instance_before, persistent_before) = (instance(&f), persistent(&f));
    let usdc = TokenClient::new(e, &f.usdc);
    let cash = usdc.balance(&f.vault);

    assert_eq!(upgrade(&f, &three), Ok(()));
    // Read before the next call: each top-level call clears the recorded auths and events.
    assert_eq!(
        e.auths(),
        f.authorized(&f.admin, "upgrade", (three.clone(),).into_val(e))
    );
    // The `upgrade` event is the only contract event: no `init`, and no seed transfer.
    vault_events(
        &f,
        &[(
            (symbol_short!("upgrade"), 1u32).into_val(e),
            three.clone().into_val(e),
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
    let topics: Val = (
        Symbol::new(e, "executable_update"),
        wasm(&two),
        wasm(&three),
    )
        .into_val(e);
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

    assert_eq!(f.vault.executable(), Some(Executable::Wasm(three)));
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
    assert_eq!(c.schema_version(), 2);
    // Build 3's code answers: it refuses a stored schema 2.
    assert_eq!(c.try_total_supply(), Err(Ok(Error::Schema.into())));
}

#[test]
fn storage_written_by_a_build_of_the_same_shape_decodes_and_is_equal_after_upgrade_and_migration() {
    let f = stocked();
    let (e, c) = (&f.e, f.client());
    let [_, _, three, _] = hashes(&f);
    let before = views(&f);
    let config = before.0.clone();
    assert_eq!(upgrade(&f, &three), Ok(()));
    assert_eq!(migrate(&f, &config), Ok(()));
    assert_eq!(
        e.auths(),
        f.authorized(&f.admin, "migrate", (config.clone(),).into_val(e))
    );
    vault_events(&f, &migrate_events(&f, 2, 3, before.1.version + 1, &config));
    assert_eq!(c.schema_version(), 3);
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
    let (f, [_, _, three, _]) = at_build(2);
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
    assert_eq!(upgrade(&f, &three), Ok(()));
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
    assert_eq!(c.schema_version(), 2);
    assert_eq!(migrate(&f, &config), Ok(()));
    e.mock_all_auths();
    for (name, args) in &calls {
        assert_eq!(call(&f, name, args.clone()), Ok(()), "{name}");
    }
    assert!(c.locked());
}

#[test]
fn a_second_migration_is_a_no_op() {
    let (f, [_, _, three, _]) = at_build(2);
    let c = f.client();
    let config = c.config();
    assert_eq!(upgrade(&f, &three), Ok(()));
    assert_eq!(migrate(&f, &config), Ok(()));
    vault_events(&f, &migrate_events(&f, 2, 3, 2, &config));
    let after = instance(&f);
    let mut other = config.clone();
    other.max_slippage_bps = 10;
    assert_eq!(migrate(&f, &other), Ok(()));
    vault_events(&f, &[]);
    assert_eq!(instance(&f), after);
    assert_eq!(c.config(), config);
    assert_eq!(c.schema_version(), 3);
}

/// The stored `Config` as the map of its fields.
fn stored_config(f: &Fixture) -> Map<Symbol, Val> {
    f.e.as_contract(&f.vault, || {
        f.e.storage().instance().get(&Key::Config).unwrap()
    })
}
/// The two fields this release adds to `Config`.
fn added(f: &Fixture) -> [Symbol; 2] {
    [
        Symbol::new(&f.e, "aqua_pools"),
        Symbol::new(&f.e, "max_health_bps"),
    ]
}
/// The stored `Config` with the two added fields set: what a migration from schema 1 sends.
fn converted(
    f: &Fixture,
    aqua_pools: &Vec<(Vec<Address>, BytesN<32>)>,
    max_health_bps: u32,
) -> Config {
    let [aqua, health] = added(f);
    let mut m = stored_config(f);
    m.set(aqua, aqua_pools.into_val(&f.e));
    m.set(health, max_health_bps.into_val(&f.e));
    Config::from_val(&f.e, m.as_val())
}
/// Target v1 as `Fixture::target(0)` builds it, on the previous release.
fn target_v1(f: &Fixture) -> TargetV1 {
    let (e, c) = (&f.e, f.client());
    let mut weights = std::vec![
        (f.usdc.clone(), 250u32),
        (f.xlm.clone(), 250),
        (f.reserve.clone(), 9500),
        (f.risk.clone(), 0),
    ];
    weights.sort();
    TargetV1 {
        network: e.ledger().network_id(),
        vault: f.vault.clone(),
        epoch: 1,
        expiry: e.ledger().timestamp() + 300,
        model: BytesN::from_array(e, &[1; 32]),
        dataset: BytesN::from_array(e, &[2; 32]),
        holdings: c.holdings_hash(),
        assets: Vec::from_iter(e, weights.iter().map(|(a, _)| a.clone())),
        weights: Vec::from_iter(e, weights.iter().map(|(_, w)| *w)),
        yield_bps: 0,
        equity: c.total_assets(),
        supply: c.state().supply,
    }
}
/// `stocked()` on build 1, the previous release: its `Config` (built from the fixture's, whose two added fields it
/// ignores) and its target are read through raw invocations, which the native client's types do not fit.
fn previous() -> Fixture {
    let f = Fixture::from_wasm(VAULT_WASM_1, false, false);
    {
        let (e, c) = (&f.e, f.client());
        f.deposit(SEED_ASSETS);
        f.advance(YEAR, 100);
        f.auth(&f.executor, "collect_fees", ().into_val(e));
        c.collect_fees();
        let target = target_v1(&f);
        let args: Vec<Val> = (target.clone(),).into_val(e);
        f.auth(&f.executor, "publish_target", args.clone());
        let plan = Plan {
            target: e.invoke_contract(&f.vault, &Symbol::new(e, "publish_target"), args),
            epoch: target.epoch,
            nonce: c.state().nonce,
            version: c.state().version,
            deadline: target.expiry,
            actions: vec![e, Action::Swap(f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 40))],
        };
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
    // Schema 1's shape: twenty fields, neither added one.
    let config = stored_config(&f);
    assert_eq!(config.len(), 20);
    for name in added(&f) {
        assert!(!config.contains_key(name));
    }
    f
}
/// Every value the previous release's views read from stored state; `Config` and the target as it returns them.
type PreviousViews = (
    Map<Symbol, Val>,
    State,
    TargetV1,
    Option<Pending>,
    i128,
    i128,
    i128,
    i128,
    i128,
);
fn previous_views(f: &Fixture) -> PreviousViews {
    let (e, c) = (&f.e, f.client());
    (
        e.invoke_contract(&f.vault, &Symbol::new(e, "config"), vec![e]),
        c.state(),
        e.invoke_contract(&f.vault, &Symbol::new(e, "target"), vec![e]),
        c.pending_change(),
        c.balance(&f.user),
        c.balance(&f.recipient),
        c.allowance(&f.user, &f.executor),
        c.total_supply(),
        c.total_assets(),
    )
}
/// Calls `name`, which the running code does not export, and asserts what the host gives: the call reverts with
/// `(Context, InvalidAction)`, to which the host narrows a recoverable non-contract error at the call boundary, and its
/// diagnostic events record the cause, `(WasmVm, MissingValue)` "trying to invoke non-existent contract function".
fn no_such_function(f: &Fixture, name: &str) {
    use soroban_sdk::xdr::{ScError, ScErrorCode, ScErrorType, ScString, ScSymbol, ScVec, StringM};
    assert_eq!(
        call(f, name, ().into_val(&f.e)),
        Err(soroban_sdk::Error::from_type_and_code(
            ScErrorType::Context,
            ScErrorCode::InvalidAction
        ))
    );
    let cause = ScVal::Vec(Some(ScVec(
        std::vec![
            ScVal::String(ScString(
                StringM::try_from("trying to invoke non-existent contract function").unwrap()
            )),
            ScVal::Symbol(ScSymbol(StringM::try_from(name).unwrap())),
        ]
        .try_into()
        .unwrap(),
    )));
    assert!(f
        .e
        .host()
        .get_diagnostic_events()
        .unwrap()
        .0
        .iter()
        .any(|h| {
            let ContractEventBody::V0(body) = &h.event.body;
            body.topics.get(1) == Some(&ScVal::Error(ScError::WasmVm(ScErrorCode::MissingValue)))
                && body.data == cause
        }));
}
/// `upgrade` to `hash` reverts on the admin's missing authorization when a user authorizes it: the running code found
/// the admin in the stored `Config`.
fn upgrade_needs_the_admin(f: &Fixture, hash: &BytesN<32>) {
    let args: Vec<Val> = (hash.clone(),).into_val(&f.e);
    f.auth(&f.user, "upgrade", args.clone());
    refused(&f.e, call(f, "upgrade", args), &f.admin);
}

#[test]
fn storage_written_by_the_previous_release_decodes_after_upgrade_and_the_converting_migration() {
    let f = previous();
    let (e, c, u) = (&f.e, f.client(), &f.user);
    let [_, two, _, _] = hashes(&f);
    let before = previous_views(&f);
    let (instance_before, persistent_before) = (instance(&f), persistent(&f));
    for k in [
        Key::Target,
        Key::Pending,
        Key::Balance(f.user.clone()),
        Key::Balance(f.recipient.clone()),
        Key::Allowance(f.user.clone(), f.executor.clone()),
    ] {
        let k = k.into_val(e);
        assert!(instance_before.contains_key(k) || persistent_before.contains_key(k));
    }
    let aqua_pools = vec![e, aqua_pool(e, &f.usdc, &f.xlm)];
    let config = converted(&f, &aqua_pools, 25_000);

    // This release over schema 1 storage: the gated calls refuse, `authority` answers.
    assert_eq!(upgrade(&f, &two), Ok(()));
    e.mock_all_auths();
    for (name, args) in [
        ("config", ().into_val(e)),
        ("state", ().into_val(e)),
        ("target", ().into_val(e)),
        ("pending_change", ().into_val(e)),
        ("balance", (u,).into_val(e)),
        ("total_assets", ().into_val(e)),
        ("deposit", (SEED_ASSETS, u, u, u).into_val(e)),
        ("checkpoint_fees", ().into_val(e)),
        ("configure", (config.clone(),).into_val(e)),
        ("lock", ().into_val(e)),
    ] {
        assert_eq!(call(&f, name, args), Err(Error::Schema.into()), "{name}");
    }
    assert_eq!(c.authority(), f.admin);

    assert_eq!(migrate(&f, &config), Ok(()));
    assert_eq!(
        e.auths(),
        f.authorized(&f.admin, "migrate", (config.clone(),).into_val(e))
    );
    vault_events(&f, &migrate_events(&f, 1, 2, before.1.version + 1, &config));
    assert_eq!(c.schema_version(), 2);
    assert_eq!(persistent(&f), persistent_before);
    // `Config`: every previous field equal, and exactly the two added ones with the migrated values.
    let mut expected = before.0.clone();
    let [aqua, health] = added(&f);
    expected.set(aqua, aqua_pools.into_val(e));
    expected.set(health, 25_000u32.into_val(e));
    assert_eq!(stored_config(&f), expected);
    assert_eq!(stored_config(&f).len(), 22);
    // The target is removed; nothing else in the instance moves but `Config`, `State` and the schema.
    let after = instance(&f);
    assert!(!after.contains_key(Key::Target.into_val(e)));
    let moved = [Key::Config, Key::State, Key::Schema];
    assert_eq!(
        without(&f, after, &moved),
        without(&f, instance_before, &[&moved[..], &[Key::Target]].concat())
    );

    // The views decode.
    assert_eq!(c.config(), config);
    assert_eq!(
        c.state(),
        State {
            version: before.1.version + 1,
            ..before.1.clone()
        }
    );
    assert_eq!(c.pending_change(), before.3);
    assert_eq!(
        (
            c.balance(&f.user),
            c.balance(&f.recipient),
            c.allowance(&f.user, &f.executor),
            c.total_supply(),
            c.total_assets(),
        ),
        (before.4, before.5, before.6, before.7, before.8)
    );
    assert_eq!(c.holdings().len(), 4);
    assert_eq!(c.max_withdraw(&f.user), c.preview_redeem(&before.4));
    assert_eq!(c.authority(), f.admin);
    assert_eq!(c.try_target(), Err(Ok(Error::Target.into())));

    // `execute` reverts with `Target` until a target is published, one ledger after the last execute (the cooldown).
    f.advance(0, 1);
    let mut target = f.target(0);
    target.epoch = 2;
    let mut plan = Plan {
        target: c.target_hash(&target),
        epoch: 2,
        nonce: 1,
        version: before.1.version + 1,
        deadline: target.expiry,
        actions: vec![
            e,
            Action::Swap(f.swap(&f.usdc, &f.reserve, SEED_ASSETS / 40)),
        ],
    };
    f.auth(&f.executor, "execute", (plan.clone(),).into_val(e));
    assert_eq!(c.try_execute(&plan), Err(Ok(Error::Target.into())));
    f.auth(&f.executor, "publish_target", (target.clone(),).into_val(e));
    plan.target = c.publish_target(&target);
    f.auth(&f.executor, "execute", (plan.clone(),).into_val(e));
    c.execute(&plan);
    assert_eq!(c.state().nonce, 2);
    let shares = f.deposit(SEED_ASSETS);
    assert_eq!(c.balance(&f.user), before.4 + shares);
}

#[test]
fn three_releases_upgrade_in_order_and_each_exposes_upgrade_and_lock() {
    let f = previous();
    let (e, c) = (&f.e, f.client());
    let hashes = hashes(&f);
    let before = previous_views(&f);
    let persistent_before = persistent(&f);
    let config = converted(&f, &vec![e, aqua_pool(e, &f.usdc, &f.xlm)], 25_000);

    // 1 -> 2: the migration converts `Config` and removes the target.
    let last = instance(&f);
    assert_eq!(upgrade(&f, &hashes[1]), Ok(()));
    assert_eq!(
        f.vault.executable(),
        Some(Executable::Wasm(hashes[1].clone()))
    );
    assert_eq!(c.schema_version(), 1);
    assert_eq!(instance(&f), last);
    assert_eq!(migrate(&f, &config), Ok(()));
    vault_events(&f, &migrate_events(&f, 1, 2, before.1.version + 1, &config));
    assert_eq!(c.schema_version(), 2);
    let moved = [Key::Config, Key::State, Key::Schema];
    assert_eq!(
        without(&f, instance(&f), &moved),
        without(&f, last, &[&moved[..], &[Key::Target]].concat())
    );
    assert_eq!(persistent(&f), persistent_before);
    assert_eq!(c.config(), config);

    // 2 -> 3: same shape. A target is published first, so that every view reads.
    let mut target = f.target(0);
    target.epoch = 2;
    f.auth(&f.executor, "publish_target", (target.clone(),).into_val(e));
    c.publish_target(&target);
    let mid = views(&f);
    let last = instance(&f);
    assert_eq!(upgrade(&f, &hashes[2]), Ok(()));
    assert_eq!(
        f.vault.executable(),
        Some(Executable::Wasm(hashes[2].clone()))
    );
    assert_eq!(c.schema_version(), 2);
    assert_eq!(instance(&f), last);
    assert_eq!(migrate(&f, &config), Ok(()));
    vault_events(&f, &migrate_events(&f, 2, 3, mid.1.version + 1, &config));
    assert_eq!(c.schema_version(), 3);
    let moved = [Key::State, Key::Schema];
    assert_eq!(without(&f, instance(&f), &moved), without(&f, last, &moved));
    assert_eq!(persistent(&f), persistent_before);
    assert_eq!(views(&f), migrated(mid, 1));

    // This release adds one entry point to the schema 1 build's, `executor` (piece 07): the only difference.
    let spec = wasm_functions(VAULT_WASM);
    let mut schema_1 = spec.clone();
    schema_1.retain(|n| n != "executor");
    assert_eq!(schema_1.len(), spec.len() - 1);
    assert_eq!(wasm_functions(VAULT_WASM_1), schema_1);
    for wasm in &BUILDS[1..] {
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
        assert_eq!(upgrade(&f, &hashes[k]), Err(Error::Locked.into()));
    }
}

#[test]
fn an_upgrade_without_its_migration_is_rolled_back_by_a_second_upgrade() {
    let zero = |f: &Fixture| BytesN::from_array(&f.e, &[0; 32]);

    // 2 -> 3 with no migration -> 2.
    let (f, [_, two, three, _]) = at_build(2);
    let table = calls(&f, &zero(&f), &two);
    assert_eq!(upgrade(&f, &three), Ok(()));
    assert_eq!(f.client().try_total_supply(), Err(Ok(Error::Schema.into())));
    assert_eq!(upgrade(&f, &two), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(two)));
    assert_eq!(f.client().schema_version(), 2);
    for (name, r) in every(&f, &table, &UNGATED) {
        assert_ne!(r, Err(Error::Schema.into()), "{name}");
    }

    // 2 -> 3 -> migrate -> 2: the stored schema is ahead of the code, and only `upgrade` (and the three ungated
    // views) run.
    let (f, [_, two, three, _]) = at_build(3);
    let table = calls(&f, &zero(&f), &three);
    assert_eq!(upgrade(&f, &two), Ok(()));
    assert_eq!(f.client().schema_version(), 3);
    assert!(!f.client().locked());
    assert_eq!(f.client().authority(), f.admin);
    for (name, r) in every(
        &f,
        &table,
        &["upgrade", "schema_version", "locked", "authority"],
    ) {
        assert_eq!(r, Err(Error::Schema.into()), "{name}");
    }
    assert_eq!(upgrade(&f, &three), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(three)));
    for (name, r) in every(&f, &table, &UNGATED) {
        assert_ne!(r, Err(Error::Schema.into()), "{name}");
    }
}

#[test]
fn the_release_over_schema_1_storage_refuses_a_users_upgrade_and_rolls_back_to_the_schema_1_build_with_no_migration(
) {
    let f = previous();
    let c = f.client();
    let [one, two, _, _] = hashes(&f);
    let (before, storage) = (previous_views(&f), instance(&f));
    assert_eq!(upgrade(&f, &two), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(two)));
    assert_eq!(c.try_total_supply(), Err(Ok(Error::Schema.into())));
    // This release's `upgrade` runs over schema 1's `Config`, which lacks its two added fields.
    upgrade_needs_the_admin(&f, &one);
    assert_eq!(upgrade(&f, &one), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(one)));
    assert_eq!(instance(&f), storage);
    assert_eq!(previous_views(&f), before);
}

#[test]
fn the_schema_1_build_runs_upgrade_over_storage_that_the_release_migrated() {
    let f = previous();
    let (e, c) = (&f.e, f.client());
    let [one, two, _, _] = hashes(&f);
    let before = previous_views(&f);
    let config = converted(&f, &vec![e, aqua_pool(e, &f.usdc, &f.xlm)], 25_000);
    assert_eq!(upgrade(&f, &two), Ok(()));
    assert_eq!(migrate(&f, &config), Ok(()));
    assert_eq!(c.schema_version(), 2);
    assert_eq!(stored_config(&f).len(), 22);
    assert_eq!(c.config(), config);
    let table = calls(&f, &BytesN::from_array(e, &[0; 32]), &two);

    // Back to the schema 1 build, with no migration: its `Config` has two fields fewer than the stored one. It
    // refuses every gated call, its `authority` included, and its `upgrade` still finds the admin and runs.
    assert_eq!(upgrade(&f, &one), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(one.clone())));
    assert_eq!(c.schema_version(), 2);
    // `executor` is this release's one added entry point (piece 07): the schema 1 code has no such function.
    for (name, r) in every(
        &f,
        &table,
        &["upgrade", "schema_version", "locked", "executor"],
    ) {
        assert_eq!(r, Err(Error::Schema.into()), "{name}");
    }
    no_such_function(&f, "executor");
    upgrade_needs_the_admin(&f, &two);
    assert_eq!(upgrade(&f, &two), Ok(()));
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(two)));
    assert_eq!(c.config(), config);
    assert_eq!((c.total_supply(), c.total_assets()), (before.7, before.8));
    f.deposit(SEED_ASSETS);
    assert!(c.balance(&f.user) > before.4);
}

#[test]
fn the_converting_migration_applies_the_writers_rules_and_a_second_migration_is_a_no_op() {
    let f = Fixture::from_wasm(VAULT_WASM_1, false, false);
    let (e, c) = (&f.e, f.client());
    let [_, two, _, _] = hashes(&f);
    let config = converted(&f, &vec![e, aqua_pool(e, &f.usdc, &f.xlm)], 25_000);
    assert_eq!(config.min_health_bps, 12_500);
    assert_eq!(upgrade(&f, &two), Ok(()));
    let stored = instance(&f);
    let mut cases = std::vec::Vec::new();
    for max_health_bps in [12_500, 12_499] {
        let mut new = config.clone();
        new.max_health_bps = max_health_bps;
        cases.push(new);
    }
    let mut many = config.clone();
    while many.aqua_pools.len() < 17 {
        many.aqua_pools.push_back(aqua_pool(e, &f.usdc, &f.xlm));
    }
    cases.push(many.clone());
    let mut executor = config.clone();
    executor.executor = Address::generate(e);
    cases.push(executor);
    for new in cases {
        assert_eq!(migrate(&f, &new), Err(Error::Invalid.into()));
        assert_eq!(instance(&f), stored);
    }
    // At the bounds.
    many.aqua_pools.pop_back();
    many.max_health_bps = 12_501;
    assert_eq!(migrate(&f, &many), Ok(()));
    assert_eq!(c.schema_version(), 2);
    assert_eq!(c.config(), many);
    let after = instance(&f);
    assert_eq!(migrate(&f, &config), Ok(()));
    vault_events(&f, &[]);
    assert_eq!(instance(&f), after);
    assert_eq!(c.config(), many);
}

#[test]
fn blend_positions_that_schema_1_opened_on_any_pool_asset_are_kept_by_the_converting_migration_and_can_only_be_reduced(
) {
    let f = Fixture::from_wasm(VAULT_WASM_1, true, true);
    let (e, c) = (&f.e, f.client());
    let [_, two, _, _] = hashes(&f);
    let pool = crate::blend::PoolClient::new(e, &f.pool);
    let (n, posted, owed) = (SEED_ASSETS / 1000, SEED_ASSETS / 10, SEED_ASSETS / 100);
    // Schema 1 names any pool asset on a leg but Supply: beside the USDC supply and collateral and the XLM debt, it
    // posts RISK and owes USDC. Its target has a yield share, so that the supply is allowed.
    f.donate(&f.risk, posted);
    let mut target = target_v1(&f);
    target.yield_bps = 100;
    target.weights = Vec::from_iter(
        e,
        target.assets.iter().map(|a| {
            if a == f.usdc {
                345
            } else if a == f.xlm {
                250
            } else if a == f.reserve {
                9_405
            } else {
                0
            }
        }),
    );
    let args: Vec<Val> = (target.clone(),).into_val(e);
    f.auth(&f.executor, "publish_target", args.clone());
    let plan = Plan {
        target: e.invoke_contract(&f.vault, &Symbol::new(e, "publish_target"), args),
        epoch: target.epoch,
        nonce: c.state().nonce,
        version: c.state().version,
        deadline: target.expiry,
        actions: vec![
            e,
            Action::Supply(f.usdc.clone(), n),
            Action::Collateral(f.usdc.clone(), posted),
            Action::Collateral(f.risk.clone(), posted),
            Action::Borrow(f.xlm.clone(), owed),
            Action::Borrow(f.usdc.clone(), owed),
        ],
    };
    f.auth(&f.executor, "execute", (plan.clone(),).into_val(e));
    c.execute(&plan);
    let held = |asset: &Address| {
        let h = c.holdings().iter().find(|h| h.asset == *asset).unwrap();
        (h.supply, h.collateral, h.debt)
    };
    assert_eq!(held(&f.usdc), (n, posted, owed));
    assert_eq!(held(&f.xlm), (0, 0, owed));
    assert_eq!(held(&f.risk), (0, posted, 0));
    let before = (c.holdings(), pool.get_positions(&f.vault));

    let config = converted(&f, &vec![e, aqua_pool(e, &f.usdc, &f.xlm)], 25_000);
    assert_eq!(upgrade(&f, &two), Ok(()));
    assert_eq!(migrate(&f, &config), Ok(()));
    assert_eq!(c.schema_version(), 2);
    assert_eq!(c.config(), config);
    assert_eq!((c.holdings(), pool.get_positions(&f.vault)), before);

    // The release reduces the RISK collateral and the repayment the USDC debt; neither can be opened again.
    f.advance(0, 1);
    let base = f.plan(
        vec![
            e,
            Action::Release(f.risk.clone(), n),
            Action::Swap(f.swap(&f.usdc, &f.reserve, posted)),
        ],
        100,
    );
    for action in [
        Action::Collateral(f.risk.clone(), n),
        Action::Borrow(f.usdc.clone(), n),
    ] {
        let p = Plan {
            actions: vec![e, action],
            ..base.clone()
        };
        f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
        assert_eq!(c.try_execute(&p), Err(Ok(Error::Invalid.into())));
    }
    f.auth(&f.executor, "execute", (base.clone(),).into_val(e));
    assert_eq!(c.try_execute(&base), Ok(Ok(())));
    f.auth(&f.executor, "repay", (f.usdc.clone(), n).into_val(e));
    assert_eq!(c.try_repay(&f.usdc, &n), Ok(Ok(())));
    assert_eq!(held(&f.usdc), (n, posted, owed - n));
    assert_eq!(held(&f.xlm), (0, 0, owed));
    assert_eq!(held(&f.risk), (0, posted - n, 0));
}

#[test]
fn an_unauthorized_upgrade_lock_or_migrate_reverts() {
    let (f, [_, two, three, _]) = at_build(2);
    let e = &f.e;
    let config = f.client().config();
    let cases: [(&str, Vec<Val>); 3] = [
        ("upgrade", (three,).into_val(e)),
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
    assert_eq!(f.vault.executable(), Some(Executable::Wasm(two)));
    assert!(!f.client().locked());
}

#[test]
fn after_lock_every_upgrade_and_migration_reverts_on_every_build() {
    for k in 1..=4 {
        let (f, hashes) = at_build(k);
        let (e, c) = (&f.e, f.client());
        // On every build the fixture's configuration: build 1 stores it without the two added fields.
        let config = converted(&f, &vec![e], 30_000);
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

/// The converting `migrate` writes schema 1's `Config`, converted, before `rewrite` runs, so the holdings that
/// `rewrite` reads for a change of `assets`, `pool` or `pool_assets` decode it, under schema 1's lists.
#[test]
fn a_converting_migration_from_schema_1_may_change_assets_pool_or_pool_assets_where_no_holding_stands_in_the_way(
) {
    for case in ["assets", "pool", "pool_assets", "another pool", "no pool"] {
        // `pool` is set where the schema 1 vault has none; `pool_assets` is reduced, and `pool` moved to another
        // address or to none, where it has a pool.
        let pooled = matches!(case, "pool_assets" | "another pool" | "no pool");
        let f = Fixture::from_wasm(VAULT_WASM_1, pooled, pooled);
        let (e, c) = (&f.e, f.client());
        let [_, two, _, _] = hashes(&f);
        // A target v1, which the migration removes.
        let args: Vec<Val> = (target_v1(&f),).into_val(e);
        f.auth(&f.executor, "publish_target", args.clone());
        let _: BytesN<32> = e.invoke_contract(&f.vault, &Symbol::new(e, "publish_target"), args);
        let version = c.state().version;
        let kept = converted(&f, &vec![e, aqua_pool(e, &f.usdc, &f.xlm)], 25_000);
        let mut changed = kept.clone();
        match case {
            "assets" => {
                // RISK is held nowhere and named in no list.
                let i = changed
                    .assets
                    .iter()
                    .position(|a| a.address == f.risk)
                    .unwrap();
                changed.assets.remove(i as u32);
            }
            "pool" => {
                assert_eq!(kept.pool, None);
                changed.pool = Some(f.pool.clone());
            }
            "another pool" | "no pool" => {
                // The vault has no position in its pool.
                assert_eq!(kept.pool, Some(f.pool.clone()));
                let p = crate::blend::PoolClient::new(e, &f.pool).get_positions(&f.vault);
                assert!(p.supply.is_empty() && p.collateral.is_empty() && p.liabilities.is_empty());
                if case == "another pool" {
                    changed.pool = Some(Address::generate(e));
                } else {
                    // `validate`: without a pool, `pool_assets` is empty.
                    changed.pool = None;
                    changed.pool_assets = vec![e];
                }
            }
            _ => {
                // The vault has no pool position.
                assert_eq!(
                    kept.pool_assets,
                    vec![e, f.usdc.clone(), f.xlm.clone(), f.risk.clone()]
                );
                changed.pool_assets = vec![e, f.usdc.clone(), f.xlm.clone()];
            }
        }
        assert_ne!(changed, kept);
        assert_eq!(upgrade(&f, &two), Ok(()));
        assert!(instance(&f).contains_key(Key::Target.into_val(e)));

        assert_eq!(migrate(&f, &changed), Ok(()), "{case}");
        assert_eq!(
            e.auths(),
            f.authorized(&f.admin, "migrate", (changed.clone(),).into_val(e))
        );
        vault_events(&f, &migrate_events(&f, 1, 2, version + 1, &changed));
        assert_eq!(c.schema_version(), 2, "{case}");
        assert_eq!(c.config(), changed, "{case}");
        assert_eq!(c.try_target(), Err(Ok(Error::Target.into())), "{case}");
    }
}

/// Where a holding stands in the way, the converting migration refuses the change with `Invalid` and changes nothing:
/// an asset removed while the vault holds it as spot; `pool_assets` reduced by an asset the vault has a pool position
/// in; the pool changed, to another address or to none, while a position is open.
#[test]
fn a_converting_migration_from_schema_1_refuses_a_change_of_assets_pool_or_pool_assets_that_a_holding_stands_in_the_way_of(
) {
    // RISK held as spot, on a vault with no pool.
    let spot = Fixture::from_wasm(VAULT_WASM_1, false, false);
    spot.donate(&spot.risk, 100 * U);
    assert_eq!(held(&spot, &spot.risk), (100 * U, 0, 0, 0));
    let mut removed = converted(
        &spot,
        &vec![&spot.e, aqua_pool(&spot.e, &spot.usdc, &spot.xlm)],
        25_000,
    );
    let i = removed
        .assets
        .iter()
        .position(|a| a.address == spot.risk)
        .unwrap();
    removed.assets.remove(i as u32);
    // RISK posted as collateral on the pool.
    let short = previous_short();
    let e = &short.e;
    let kept = converted(
        &short,
        &vec![e, aqua_pool(e, &short.usdc, &short.xlm)],
        25_000,
    );
    let mut reduced = kept.clone();
    reduced.pool_assets = vec![e, short.usdc.clone(), short.xlm.clone()];
    let mut other = kept.clone();
    other.pool = Some(Address::generate(e));
    let mut none = kept.clone();
    none.pool = None;
    none.pool_assets = vec![e];

    for f in [&spot, &short] {
        let [_, two, _, _] = hashes(f);
        assert_eq!(upgrade(f, &two), Ok(()));
    }
    for (f, config) in [
        (&spot, removed),
        (&short, reduced),
        (&short, other),
        (&short, none),
    ] {
        let (instance_before, persistent_before) = (instance(f), persistent(f));
        assert_eq!(migrate(f, &config), Err(Error::Invalid.into()));
        assert_eq!(f.client().schema_version(), 1);
        assert_eq!(instance(f), instance_before);
        assert_eq!(persistent(f), persistent_before);
        vault_events(f, &[]);
    }
}

/// The vault from the schema 1 build on the pool double, the user's 1,000 USDC deposited, with a short that schema 1
/// opened and the converting migration keeps (read of stage 2, "The meeting with piece 08", row 4): 1 USDC supplied,
/// 1,500 USDC and 100 RISK as collateral, 10 XLM and 10 USDC borrowed and held. Schema 1 named any pool asset on a
/// leg but Supply. The pool double prices RISK, like every asset, on `OracleFixture`'s default mark (1 at the ledger's
/// time): the health read of this release then counts the RISK collateral, which needs that price fresh.
fn previous_short() -> Fixture {
    let f = Fixture::from_wasm(VAULT_WASM_1, true, true);
    let (e, c) = (&f.e, f.client());
    f.deposit(SEED_ASSETS);
    f.donate(&f.risk, 100 * U);
    let mut target = target_v1(&f);
    target.yield_bps = 100;
    target.weights = Vec::from_iter(
        e,
        target.assets.iter().map(|a| {
            if a == f.usdc {
                345
            } else if a == f.xlm {
                250
            } else if a == f.reserve {
                9_405
            } else {
                0
            }
        }),
    );
    let args: Vec<Val> = (target.clone(),).into_val(e);
    f.auth(&f.executor, "publish_target", args.clone());
    let mut actions = vec![e, Action::Supply(f.usdc.clone(), U)];
    // Schema 1's `max_leg_bps` (20% of 2,100 USDC of equity) bounds each leg.
    for _ in 0..4 {
        actions.push_back(Action::Collateral(f.usdc.clone(), 375 * U));
    }
    actions.push_back(Action::Collateral(f.risk.clone(), 100 * U));
    actions.push_back(Action::Borrow(f.xlm.clone(), 10 * U));
    actions.push_back(Action::Borrow(f.usdc.clone(), 10 * U));
    let plan = Plan {
        target: e.invoke_contract(&f.vault, &Symbol::new(e, "publish_target"), args),
        epoch: target.epoch,
        nonce: c.state().nonce,
        version: c.state().version,
        deadline: target.expiry,
        actions,
    };
    f.auth(&f.executor, "execute", (plan.clone(),).into_val(e));
    c.execute(&plan);
    assert_eq!(
        held(&f, &f.usdc),
        (2_000 * U - U - 1_500 * U + 10 * U, U, 1_500 * U, 10 * U)
    );
    assert_eq!(held(&f, &f.xlm), (10 * U, 0, 0, 10 * U));
    assert_eq!(held(&f, &f.risk), (0, 0, 100 * U, 0));
    f
}
/// One whole token, seven decimals.
const U: i128 = 10_000_000;
/// (spot, supply, collateral, debt) of `asset`.
fn held(f: &Fixture, asset: &Address) -> (i128, i128, i128, i128) {
    let h = f
        .client()
        .holdings()
        .iter()
        .find(|h| h.asset == *asset)
        .unwrap();
    (h.spot, h.supply, h.collateral, h.debt)
}
/// The user's withdraw of `amount` to the user, with the user's exact authorization, checked on success.
fn user_withdraw(f: &Fixture, amount: i128) -> Result<(), soroban_sdk::Error> {
    let args: Vec<Val> = (amount, &f.user, &f.user, &f.user).into_val(&f.e);
    f.auth(&f.user, "withdraw", args.clone());
    let r = call(f, "withdraw", args.clone());
    if r.is_ok() {
        assert_eq!(f.e.auths(), f.authorized(&f.user, "withdraw", args));
    }
    r
}

#[test]
fn from_the_schema_1_build_with_a_short_open_migrate_refuses_borrowing_off_and_with_it_on_exits_and_an_exempt_unwind_run_without_a_target(
) {
    let f = previous_short();
    let (e, c) = (&f.e, f.client());
    let pool = crate::blend::PoolClient::new(e, &f.pool);
    let [_, two, _, _] = hashes(&f);
    let config = converted(&f, &vec![e, aqua_pool(e, &f.usdc, &f.xlm)], 25_000);
    assert!(config.borrowing);
    assert_eq!(upgrade(&f, &two), Ok(()));

    // `borrowing` off with collateral and debt open: refused, and nothing in storage moves.
    let mut off = config.clone();
    off.borrowing = false;
    let (instance_before, persistent_before) = (instance(&f), persistent(&f));
    let positions = pool.get_positions(&f.vault);
    assert_eq!(migrate(&f, &off), Err(Error::Invalid.into()));
    assert_eq!(c.schema_version(), 1);
    assert_eq!(instance(&f), instance_before);
    assert_eq!(persistent(&f), persistent_before);
    assert_eq!(pool.get_positions(&f.vault), positions);

    // `borrowing` on: the migration passes and removes the target.
    assert_eq!(migrate(&f, &config), Ok(()));
    assert_eq!(c.schema_version(), 2);
    assert_eq!(c.config(), config);
    assert_eq!(c.try_target(), Err(Ok(Error::Target.into())));
    assert_eq!(pool.get_positions(&f.vault), positions);

    let usdc = TokenClient::new(e, &f.usdc);
    let spot = held(&f, &f.usdc).0;
    assert_eq!(spot, 509 * U);
    // `max_withdraw` is the user's claim: spot and the releasable collateral cover it.
    assert_eq!(c.max_withdraw(&f.user), 1_045 * U);
    assert_eq!(
        c.max_withdraw(&f.user),
        c.preview_redeem(&c.balance(&f.user))
    );
    // A withdraw of 600 USDC, 91 more than spot: the 91 are released from the USDC collateral.
    let paid = usdc.balance(&f.user);
    assert_eq!(user_withdraw(&f, 600 * U), Ok(()));
    assert_eq!(usdc.balance(&f.user) - paid, 600 * U);
    assert_eq!(held(&f, &f.usdc), (0, U, 1_409 * U, 10 * U));

    // `max_withdraw` is again the user's claim, now all of it to be released (no spot is left). One unit more needs
    // more shares than the user holds: `InsufficientBalance`. A withdraw of exactly the returned amount passes.
    let max = c.max_withdraw(&f.user);
    assert_eq!(max, 445 * U - 1);
    assert_eq!(max, c.preview_redeem(&c.balance(&f.user)));
    let (state, positions) = (c.state(), pool.get_positions(&f.vault));
    assert_eq!(
        user_withdraw(&f, max + 1),
        Err(Error::InsufficientBalance.into())
    );
    assert_eq!(
        (c.state(), pool.get_positions(&f.vault)),
        (state, positions)
    );
    let paid = usdc.balance(&f.user);
    assert_eq!(user_withdraw(&f, max), Ok(()));
    assert_eq!(usdc.balance(&f.user) - paid, max);
    assert_eq!(held(&f, &f.usdc), (0, U, 1_409 * U - max, 10 * U));
    // What is left of the user's shares is worth less than one unit.
    assert_eq!(c.max_withdraw(&f.user), 0);

    // An exempt `unwind` of Releases and Repays of schema 1's positions: the USDC and XLM debt repaid (10 USDC released
    // first, spot being empty) and the RISK collateral released.
    let state = c.state();
    let actions = vec![
        e,
        Action::Release(f.usdc.clone(), 10 * U),
        Action::Repay(f.usdc.clone(), 10 * U),
        Action::Repay(f.xlm.clone(), 10 * U),
        Action::Release(f.risk.clone(), 100 * U),
    ];
    let args: Vec<Val> = (actions, state.nonce, u64::MAX).into_val(e);
    f.auth(&f.executor, "unwind", args.clone());
    assert_eq!(call(&f, "unwind", args.clone()), Ok(()));
    assert_eq!(e.auths(), f.authorized(&f.executor, "unwind", args));
    assert_eq!(held(&f, &f.usdc), (0, U, 1_399 * U - max, 0));
    assert_eq!(held(&f, &f.xlm), (0, 0, 0, 0));
    assert_eq!(held(&f, &f.risk), (100 * U, 0, 0, 0));
    // Exempt: `State.turnover` and `State.loss` do not move; only the nonce and the last execution do.
    assert_eq!(
        c.state(),
        State {
            nonce: state.nonce + 1,
            last_execution: e.ledger().sequence(),
            ..state
        }
    );
}
