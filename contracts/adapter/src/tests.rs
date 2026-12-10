extern crate std;
use super::*;
use etesia_vault::{
    testutils::{refused, wasm_imports, Fixture, VAULT_WASM, VAULT_WASM_3},
    types::{Change, Error, Role, PRICE_SCALE, ROLE_DELAY, SEED_ASSETS, YEAR},
};
use soroban_sdk::{
    map,
    testutils::{
        Address as _, AuthorizedFunction, AuthorizedInvocation, Events as _, MockAuth,
        MockAuthInvoke,
    },
    Executable,
};

// Test code: the pinned mainnet DeFindex binaries, with their interfaces read from the binaries themselves.
#[allow(clippy::too_many_arguments)]
mod factory {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/defindex_factory_b0fe36b2.wasm");
}
#[allow(clippy::too_many_arguments)]
mod defindex {
    soroban_sdk::contractimport!(file = "../../fixtures/wasm/defindex_vault_ae3409a4.wasm");
}
// Test code: D7-08 through the adapter on the pinned Blend stack, and D7-09 on the pinned DeFindex vault.
mod exits;
mod nav;

const ADAPTER_WASM: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/etesia_defindex_adapter.wasm");

/// The `try_` client's call, with the arguments an auth entry names.
fn call(e: &Env, contract: &Address, name: &str, args: Vec<Val>) -> Result<(), soroban_sdk::Error> {
    match e.try_invoke_contract::<Val, soroban_sdk::Error>(contract, &Symbol::new(e, name), args) {
        Ok(_) => Ok(()),
        Err(err) => Err(err.unwrap()),
    }
}
/// `contract.name(args)` with `who`'s exact authorization of it and of `sub` below it.
fn run(
    f: &Fixture,
    who: &Address,
    contract: &Address,
    name: &str,
    args: Vec<Val>,
    sub: &[MockAuthInvoke],
) -> Result<(), soroban_sdk::Error> {
    f.e.mock_auths(&[MockAuth {
        address: who,
        invoke: &MockAuthInvoke {
            contract,
            fn_name: name,
            args: args.clone(),
            sub_invokes: sub,
        },
    }]);
    call(&f.e, contract, name, args)
}
/// What `e.auths()` holds after `who`'s exact entry for `contract.name(args)`, with no sub-invocation.
fn authorized(
    f: &Fixture,
    who: &Address,
    contract: &Address,
    name: &str,
    args: Vec<Val>,
) -> std::vec::Vec<(Address, AuthorizedInvocation)> {
    std::vec![(
        who.clone(),
        AuthorizedInvocation {
            function: AuthorizedFunction::Contract((
                contract.clone(),
                Symbol::new(&f.e, name),
                args,
            )),
            sub_invocations: std::vec![],
        },
    )]
}
/// The adapter's events `expected`, each with the topics ("Etesia", name), as `filter_by_contract` lists them.
fn events(f: &Fixture, a: &Address, expected: &[(&str, Val)]) -> Vec<(Address, Vec<Val>, Val)> {
    let mut all = Vec::new(&f.e);
    for (name, data) in expected {
        let topics = (String::from_str(&f.e, "Etesia"), Symbol::new(&f.e, name)).into_val(&f.e);
        all.push_back((a.clone(), topics, *data));
    }
    all
}

/// Test code. An adapter on `f`'s vault, not bound: `init_args` holds the vault only.
fn unbound(f: &Fixture) -> Address {
    let args: Vec<Val> = vec![&f.e, f.vault.clone().into_val(&f.e)];
    f.e.register(Adapter, (&f.usdc, args))
}
/// Test code. `a` bound to `parent` by the vault admin's exact authorization.
fn bind(f: &Fixture, a: &Address, parent: &Address) {
    let args: Vec<Val> = (parent.clone(),).into_val(&f.e);
    assert_eq!(run(f, &f.admin, a, "bind", args.clone(), &[]), Ok(()));
    assert_eq!(f.e.auths(), authorized(f, &f.admin, a, "bind", args));
}
/// Test code. The pinned DeFindex stack: the factory `defindex_factory_b0fe36b2` deployed with the vault code
/// `defindex_vault_ae3409a4`, both checked against `fixtures/wasm/SHA256SUMS`, and the DeFindex vault created by the
/// factory's `create_defindex_vault` with `a` as its only strategy and the four roles. Not bound yet.
fn created(f: &Fixture, a: &Address) -> Address {
    let e = &f.e;
    let sums = include_str!("../../../fixtures/wasm/SHA256SUMS");
    for (name, wasm) in [
        ("defindex_factory_b0fe36b2.wasm", factory::WASM),
        ("defindex_vault_ae3409a4.wasm", defindex::WASM),
    ] {
        let hash: std::string::String = e
            .crypto()
            .sha256(&Bytes::from_slice(e, wasm))
            .to_array()
            .iter()
            .map(|b| std::format!("{b:02x}"))
            .collect();
        assert!(sums.lines().any(|l| l == std::format!("{hash}  {name}")));
    }
    let vault_code = e.deployer().upload_contract_wasm(defindex::WASM);
    let factory = e.register(
        factory::WASM,
        (
            Address::generate(e),
            f.recipient.clone(),
            500u32,
            vault_code,
        ),
    );
    let assets = vec![
        e,
        factory::AssetStrategySet {
            address: f.usdc.clone(),
            strategies: vec![
                e,
                factory::Strategy {
                    address: a.clone(),
                    name: String::from_str(e, "Etesia"),
                    paused: false,
                },
            ],
        },
    ];
    let roles = map![
        e,
        (0u32, f.guardian.clone()),
        (1u32, f.recipient.clone()),
        (2u32, f.admin.clone()),
        (3u32, f.executor.clone())
    ];
    let name_symbol = map![
        e,
        (String::from_str(e, "name"), String::from_str(e, "Etesia")),
        (String::from_str(e, "symbol"), String::from_str(e, "ETS"))
    ];
    e.mock_auths(&[]);
    factory::Client::new(e, &factory).create_defindex_vault(
        &roles,
        &1000u32,
        &assets,
        &f.router,
        &name_symbol,
        &false,
    )
}
/// Test code. An adapter, its DeFindex vault (`created`) and the binding by the vault admin: (adapter, DeFindex vault).
fn stack(f: &Fixture) -> (Address, Address) {
    let a = unbound(f);
    let dfx = created(f, &a);
    bind(f, &a, &dfx);
    (a, dfx)
}
/// The user's DeFindex deposit of `amount`, with its exact authorization.
fn deposit(
    f: &Fixture,
    dfx: &Address,
    amount: i128,
    invest: bool,
) -> Result<(), soroban_sdk::Error> {
    let e = &f.e;
    let amounts = vec![e, amount];
    let args = (amounts.clone(), amounts, &f.user, invest).into_val(e);
    let transfer = MockAuthInvoke {
        contract: &f.usdc,
        fn_name: "transfer",
        args: (&f.user, dfx, amount).into_val(e),
        sub_invokes: &[],
    };
    run(f, &f.user, dfx, "deposit", args, &[transfer])
}
/// The user's DeFindex withdraw of `shares`, with its exact authorization.
fn withdraw(f: &Fixture, dfx: &Address, shares: i128) -> Result<(), soroban_sdk::Error> {
    let args = (shares, vec![&f.e, 0i128], &f.user).into_val(&f.e);
    run(f, &f.user, dfx, "withdraw", args, &[])
}
/// The DeFindex rebalance manager's (the vault executor's) `rebalance`, with its exact authorization.
fn rebalance(
    f: &Fixture,
    dfx: &Address,
    instruction: defindex::Instruction,
) -> Result<(), soroban_sdk::Error> {
    let args = (&f.executor, vec![&f.e, instruction]).into_val(&f.e);
    run(f, &f.executor, dfx, "rebalance", args, &[])
}
/// The arguments of `harvest(who, data)`.
fn harvest(f: &Fixture, who: &Address, data: Option<Bytes>) -> Vec<Val> {
    (who.clone(), data).into_val(&f.e)
}
fn usdc(f: &Fixture, id: &Address) -> i128 {
    TokenClient::new(&f.e, &f.usdc).balance(id)
}

#[test]
fn exact_parent_auth_uses_asset_units_and_isolates_parents() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let a = unbound(&f);
    bind(&f, &a, &f.user);
    let c = AdapterClient::new(e, &a);
    let amount = 100_000_000;
    assert_eq!(c.asset(), f.usdc);
    assert_eq!(c.balance(&f.user), 0);
    assert!(c.try_balance(&f.admin).is_err());
    assert!(c.try_deposit(&amount, &f.admin).is_err());
    e.mock_auths(&[]);
    refused(
        e,
        call(e, &a, "deposit", (amount, &f.user).into_val(e)),
        &f.user,
    );
    let transfer = MockAuthInvoke {
        contract: &f.usdc,
        fn_name: "transfer",
        args: (&f.user, &a, amount).into_val(e),
        sub_invokes: &[],
    };
    let args = (amount, &f.user).into_val(e);
    assert_eq!(run(&f, &f.user, &a, "deposit", args, &[transfer]), Ok(()));
    assert_eq!(f.client().balance(&a), amount * 100_000);
    let args: Vec<Val> = (amount, &f.user, &f.user).into_val(e);
    e.mock_auths(&[]);
    refused(e, call(e, &a, "withdraw", args.clone()), &f.user);
    assert_eq!(run(&f, &f.user, &a, "withdraw", args.clone(), &[]), Ok(()));
    assert_eq!(e.auths(), authorized(&f, &f.user, &a, "withdraw", args));
    assert_eq!(c.balance(&f.user), 0);
}
#[test]
fn adapter_failures_and_pending_fee_balance() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let a = unbound(&f);
    bind(&f, &a, &f.user);
    let c = AdapterClient::new(e, &a);
    e.mock_auths(&[]);
    assert_eq!(
        c.try_deposit(&0, &f.user),
        Err(Ok(StrategyError::OnlyPositiveAmountAllowed))
    );
    assert_eq!(
        c.try_withdraw(&0, &f.user, &f.user),
        Err(Ok(StrategyError::OnlyPositiveAmountAllowed))
    );
    let transfer = MockAuthInvoke {
        contract: &f.usdc,
        fn_name: "transfer",
        args: (&f.user, &a, SEED_ASSETS).into_val(e),
        sub_invokes: &[],
    };
    let args = (SEED_ASSETS, &f.user).into_val(e);
    assert_eq!(run(&f, &f.user, &a, "deposit", args, &[transfer]), Ok(()));
    f.advance(YEAR, 10);
    let expected = f.client().convert_to_assets(&f.client().balance(&a));
    assert_eq!(c.balance(&f.user), expected);
    assert!(expected < SEED_ASSETS);
    let withdraw = |amount: i128, to: &Address| {
        let args = (amount, &f.user, to).into_val(e);
        run(&f, &f.user, &a, "withdraw", args, &[])
    };
    assert_eq!(withdraw(1, &a), Err(StrategyError::NotAuthorized.into()));
    assert_eq!(
        withdraw(SEED_ASSETS * 10, &f.user),
        Err(StrategyError::InsufficientBalance.into())
    );
    let args = harvest(&f, &f.executor, None);
    assert_eq!(run(&f, &f.executor, &a, "harvest", args, &[]), Ok(()));
    assert_eq!(c.balance(&f.user), expected);
    assert_eq!(withdraw(expected, &f.user), Ok(()));
    assert!(c.balance(&f.user) <= 1);
}
#[test]
fn before_the_binding_every_strategy_call_refuses_and_asset_answers() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let a = unbound(&f);
    // The DeFindex vault's constructor reads `asset()`: the factory creates it before the binding.
    let dfx = created(&f, &a);
    assert_eq!(AdapterClient::new(e, &a).asset(), f.usdc);
    let refusal = Err(StrategyError::NotInitialized.into());
    assert_eq!(call(e, &a, "balance", (&dfx,).into_val(e)), refusal);
    let transfer = MockAuthInvoke {
        contract: &f.usdc,
        fn_name: "transfer",
        args: (&f.user, &a, SEED_ASSETS).into_val(e),
        sub_invokes: &[],
    };
    let args = (SEED_ASSETS, &f.user).into_val(e);
    assert_eq!(run(&f, &f.user, &a, "deposit", args, &[transfer]), refusal);
    let args = (SEED_ASSETS, &f.user, &f.user).into_val(e);
    assert_eq!(run(&f, &f.user, &a, "withdraw", args, &[]), refusal);
    let args = harvest(&f, &f.executor, None);
    assert_eq!(run(&f, &f.executor, &a, "harvest", args, &[]), refusal);
    // Until the binding, the DeFindex vault lists a strategy that refuses every call.
    assert!(deposit(&f, &dfx, SEED_ASSETS, false).is_err());
}
#[test]
fn bind_needs_the_vault_admin_and_binds_once_for_any_caller() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let a = unbound(&f);
    let dfx = created(&f, &a);
    let args: Vec<Val> = (&dfx,).into_val(e);
    e.mock_auths(&[]);
    refused(e, call(e, &a, "bind", args.clone()), &f.admin);
    for who in [&f.executor, &f.user, &f.guardian] {
        refused(e, run(&f, who, &a, "bind", args.clone(), &[]), &f.admin);
    }
    bind(&f, &a, &dfx);
    let c = AdapterClient::new(e, &a);
    assert_eq!(c.balance(&dfx), 0);
    let other = Address::generate(e);
    let args: Vec<Val> = (&other,).into_val(e);
    for who in [&f.admin, &f.executor, &f.user, &other] {
        assert_eq!(
            run(&f, who, &a, "bind", args.clone(), &[]),
            Err(StrategyError::NotAuthorized.into())
        );
    }
    e.mock_auths(&[]);
    assert_eq!(
        call(e, &a, "bind", args),
        Err(StrategyError::NotAuthorized.into())
    );
    assert_eq!(c.balance(&dfx), 0);
    assert_eq!(c.try_balance(&other), Err(Ok(StrategyError::NotAuthorized)));
}
#[test]
fn defindex_deposit_invest_withdraw_and_unwind_publish_the_strategy_events() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let (a, dfx) = stack(&f);
    let c = defindex::Client::new(e, &dfx);
    let strategy = AdapterClient::new(e, &a);
    assert_eq!(deposit(&f, &dfx, SEED_ASSETS, false), Ok(()));
    assert_eq!(e.events().all().filter_by_contract(&a), events(&f, &a, &[]));
    assert_eq!(
        rebalance(
            &f,
            &dfx,
            defindex::Instruction::Invest(a.clone(), SEED_ASSETS)
        ),
        Ok(())
    );
    let event = DepositEvent {
        amount: SEED_ASSETS,
        from: dfx.clone(),
    };
    assert_eq!(
        e.events().all().filter_by_contract(&a),
        events(&f, &a, &[("deposit", event.into_val(e))])
    );
    assert_eq!(strategy.balance(&dfx), SEED_ASSETS);
    assert_eq!(usdc(&f, &dfx), 0);
    let before = usdc(&f, &f.user);
    assert_eq!(withdraw(&f, &dfx, c.balance(&f.user) / 2), Ok(()));
    let published = e.events().all().filter_by_contract(&a);
    let paid = usdc(&f, &f.user) - before;
    assert!(paid > 0);
    let event = WithdrawEvent {
        amount: paid,
        from: dfx.clone(),
    };
    assert_eq!(
        published,
        events(&f, &a, &[("withdraw", event.into_val(e))])
    );
    let rest = strategy.balance(&dfx);
    assert_eq!(
        rebalance(&f, &dfx, defindex::Instruction::Unwind(a.clone(), rest)),
        Ok(())
    );
    let event = WithdrawEvent {
        amount: rest,
        from: dfx.clone(),
    };
    assert_eq!(
        e.events().all().filter_by_contract(&a),
        events(&f, &a, &[("withdraw", event.into_val(e))])
    );
    assert_eq!(usdc(&f, &dfx), rest);
    assert_eq!(strategy.balance(&dfx), 0);
}
#[test]
fn harvest_by_the_executor_publishes_the_price_per_share_and_moves_nothing() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let (a, dfx) = stack(&f);
    assert_eq!(deposit(&f, &dfx, SEED_ASSETS, false), Ok(()));
    assert_eq!(
        rebalance(
            &f,
            &dfx,
            defindex::Instruction::Invest(a.clone(), SEED_ASSETS)
        ),
        Ok(())
    );
    // A year of pending management fee and a gain: a harvest that settled fees would mint shares.
    f.advance(YEAR, 10);
    f.donate(&f.usdc, SEED_ASSETS / 5);
    let vault = f.client();
    let holders = [&a, &dfx, &f.vault, &f.recipient, &f.executor];
    let balances = |id: &&Address| (usdc(&f, id), vault.balance(id));
    let before: std::vec::Vec<_> = holders.iter().map(balances).collect();
    let state = vault.state();
    let event = HarvestEvent {
        amount: 0,
        from: f.executor.clone(),
        price_per_share: vault.convert_to_assets(&100_000_000_000_000_000),
    };
    let args = harvest(&f, &f.executor, None);
    assert_eq!(
        run(&f, &f.executor, &a, "harvest", args.clone(), &[]),
        Ok(())
    );
    assert_eq!(e.auths(), authorized(&f, &f.executor, &a, "harvest", args));
    // Every event of the call, of every contract: the harvest event only, so no token moved and no share was minted.
    let topics = (String::from_str(e, "Etesia"), symbol_short!("harvest")).into_val(e);
    assert_eq!(
        e.events().all(),
        vec![e, (a.clone(), topics, event.into_val(e))]
    );
    assert!(event.price_per_share > PRICE_SCALE);
    assert_eq!(
        holders.iter().map(balances).collect::<std::vec::Vec<_>>(),
        before
    );
    assert_eq!(vault.state(), state);
}
#[test]
fn harvest_refuses_another_caller_a_missing_authorization_data_and_a_stale_mark() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let (a, dfx) = stack(&f);
    assert_eq!(deposit(&f, &dfx, SEED_ASSETS, false), Ok(()));
    assert_eq!(
        rebalance(
            &f,
            &dfx,
            defindex::Instruction::Invest(a.clone(), SEED_ASSETS)
        ),
        Ok(())
    );
    for who in [&f.admin, &f.guardian, &f.user, &dfx] {
        let args = harvest(&f, who, None);
        assert_eq!(
            run(&f, who, &a, "harvest", args, &[]),
            Err(StrategyError::NotAuthorized.into())
        );
    }
    let args = harvest(&f, &f.executor, None);
    e.mock_auths(&[]);
    refused(e, call(e, &a, "harvest", args.clone()), &f.executor);
    refused(
        e,
        run(&f, &f.admin, &a, "harvest", args.clone(), &[]),
        &f.executor,
    );
    for data in [Bytes::new(e), Bytes::from_array(e, &[1])] {
        let args = harvest(&f, &f.executor, Some(data));
        assert_eq!(
            run(&f, &f.executor, &a, "harvest", args, &[]),
            Err(StrategyError::InvalidArgument.into())
        );
    }
    f.donate(&f.xlm, SEED_ASSETS / 5);
    f.mark(&f.xlm, PRICE_SCALE, false);
    assert_eq!(
        run(&f, &f.executor, &a, "harvest", args.clone(), &[]),
        Err(Error::Pricing.into())
    );
    f.mark(&f.xlm, PRICE_SCALE, true);
    assert_eq!(run(&f, &f.executor, &a, "harvest", args, &[]), Ok(()));
}
#[test]
fn after_a_role_change_of_the_executor_only_the_new_executor_harvests() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let (a, _) = stack(&f);
    let c = f.client();
    let executor = Address::generate(e);
    let change = Change::Role(Role::Executor, executor.clone());
    f.auth(&f.admin, "announce", (change.clone(),).into_val(e));
    let hash = c.announce(&change);
    f.advance(0, ROLE_DELAY);
    let invoke = MockAuthInvoke {
        contract: &f.vault,
        fn_name: "apply_change",
        args: (hash.clone(),).into_val(e),
        sub_invokes: &[],
    };
    e.mock_auths(&[
        MockAuth {
            address: &f.admin,
            invoke: &invoke,
        },
        MockAuth {
            address: &executor,
            invoke: &invoke,
        },
    ]);
    c.apply_change(&hash);
    assert_eq!(c.executor(), executor);
    let args = harvest(&f, &f.executor, None);
    assert_eq!(
        run(&f, &f.executor, &a, "harvest", args, &[]),
        Err(StrategyError::NotAuthorized.into())
    );
    let event = HarvestEvent {
        amount: 0,
        from: executor.clone(),
        price_per_share: c.convert_to_assets(&100_000_000_000_000_000),
    };
    let args = harvest(&f, &executor, None);
    assert_eq!(run(&f, &executor, &a, "harvest", args.clone(), &[]), Ok(()));
    assert_eq!(e.auths(), authorized(&f, &executor, &a, "harvest", args));
    assert_eq!(
        e.events().all().filter_by_contract(&a),
        events(&f, &a, &[("harvest", event.into_val(e))])
    );
}
#[test]
fn upgrade_needs_the_vault_admin_and_is_closed_by_the_vault_lock() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let (a, _) = stack(&f);
    let code = a.executable();
    let hash = e.deployer().upload_contract_wasm(ADAPTER_WASM);
    let args: Vec<Val> = (hash.clone(),).into_val(e);
    e.mock_auths(&[]);
    refused(e, call(e, &a, "upgrade", args.clone()), &f.admin);
    for who in [&f.executor, &f.guardian, &f.user] {
        refused(e, run(&f, who, &a, "upgrade", args.clone(), &[]), &f.admin);
    }
    f.auth(&f.admin, "lock", ().into_val(e));
    f.client().lock();
    assert_eq!(
        run(&f, &f.admin, &a, "upgrade", args, &[]),
        Err(StrategyError::NotAuthorized.into())
    );
    assert_eq!(a.executable(), code);
}
#[test]
fn an_upgrade_by_the_vault_admin_replaces_the_code_and_keeps_the_binding() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let (a, dfx) = stack(&f);
    let strategy = AdapterClient::new(e, &a);
    assert_eq!(deposit(&f, &dfx, SEED_ASSETS, false), Ok(()));
    assert_eq!(
        rebalance(
            &f,
            &dfx,
            defindex::Instruction::Invest(a.clone(), SEED_ASSETS)
        ),
        Ok(())
    );
    let code = a.executable();
    let held = strategy.balance(&dfx);
    // The natively registered adapter is replaced by its optimized build.
    let hash = e.deployer().upload_contract_wasm(ADAPTER_WASM);
    let args: Vec<Val> = (hash.clone(),).into_val(e);
    assert_eq!(run(&f, &f.admin, &a, "upgrade", args.clone(), &[]), Ok(()));
    assert_eq!(e.auths(), authorized(&f, &f.admin, &a, "upgrade", args));
    assert_eq!(e.events().all().filter_by_contract(&a), events(&f, &a, &[]));
    assert_ne!(code, a.executable());
    assert_eq!(a.executable(), Some(Executable::Wasm(hash)));
    assert_eq!(strategy.balance(&dfx), held);
    assert_eq!(deposit(&f, &dfx, SEED_ASSETS, true), Ok(()));
    let event = DepositEvent {
        amount: SEED_ASSETS,
        from: dfx.clone(),
    };
    assert_eq!(
        e.events().all().filter_by_contract(&a),
        events(&f, &a, &[("deposit", event.into_val(e))])
    );
    let shares = defindex::Client::new(e, &dfx).balance(&f.user);
    assert_eq!(withdraw(&f, &dfx, shares), Ok(()));
    assert!(strategy.balance(&dfx) < held / 100);
}
#[test]
fn the_only_executable_change_is_the_wasm_update_inside_upgrade() {
    let imports = wasm_imports(ADAPTER_WASM);
    let has = |field: &str| imports.contains(&("l".into(), field.into()));
    assert!(has("6"));
    assert!(!has("j"));
    assert!(!has("h"));
    let source = include_str!("lib.rs");
    assert_eq!(source.matches("update_current_contract").count(), 1);
    assert_eq!(source.matches("executable_refs").count(), 0);
}
#[test]
fn upstream_parent_invest_loss_fees_unwind_failure_and_recovery() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let (a, dfx) = stack(&f);
    let c = defindex::Client::new(e, &dfx);
    let strategy = AdapterClient::new(e, &a);
    assert_eq!(deposit(&f, &dfx, SEED_ASSETS, false), Ok(()));
    let shares = c.balance(&f.user);
    assert_eq!(
        rebalance(
            &f,
            &dfx,
            defindex::Instruction::Invest(a.clone(), SEED_ASSETS)
        ),
        Ok(())
    );
    assert_eq!(strategy.balance(&dfx), SEED_ASSETS);
    f.donate(&f.usdc, SEED_ASSETS / 5);
    let appreciated = strategy.balance(&dfx);
    assert!(appreciated > SEED_ASSETS);
    // The parent is actually invested. Draining local fixture liquidity must roll back its burn.
    let cash = f.client().liquid_assets();
    e.mock_all_auths();
    TokenClient::new(e, &f.usdc).burn(&f.vault, &cash);
    f.donate(&f.reserve, cash);
    let before = c.balance(&f.user);
    assert!(withdraw(&f, &dfx, shares).is_err());
    assert_eq!(c.balance(&f.user), before);
    // Restore strategy liquidity through the vault's executor-only unwind.
    // Start a fresh aggregate window; the donated gain is now part of its NAV baseline.
    f.advance(0, 17_280);
    let mut remaining = cash;
    let mut nonce = 0u64;
    while remaining > 0 {
        let leg = remaining.min(cash / 5);
        let actions = vec![
            e,
            etesia_vault::types::Action::Swap(f.swap(&f.reserve, &f.usdc, leg)),
        ];
        f.auth(
            &f.executor,
            "unwind",
            (actions.clone(), nonce, u64::MAX).into_val(e),
        );
        f.client().unwind(&actions, &nonce, &u64::MAX);
        remaining -= leg;
        nonce += 1;
    }
    let before = usdc(&f, &f.user);
    assert_eq!(withdraw(&f, &dfx, shares), Ok(()));
    assert!(usdc(&f, &f.user) - before > SEED_ASSETS);
    assert_eq!(c.balance(&f.user), 0);
    assert!(strategy.balance(&dfx) < SEED_ASSETS / 100);
}
#[test]
fn the_adapter_works_across_a_vault_upgrade() {
    let f = Fixture::from_wasm(VAULT_WASM, false, false);
    let e = &f.e;
    let (a, dfx) = stack(&f);
    let strategy = AdapterClient::new(e, &a);
    let amount = 100_000_000;
    assert_eq!(deposit(&f, &dfx, amount, false), Ok(()));
    assert_eq!(
        rebalance(&f, &dfx, defindex::Instruction::Invest(a.clone(), amount)),
        Ok(())
    );
    let before = strategy.balance(&dfx);
    let config = f.client().config();
    let hash = e.deployer().upload_contract_wasm(VAULT_WASM_3);
    f.auth(&f.admin, "upgrade", (hash.clone(),).into_val(e));
    f.client().upgrade(&hash);
    // Until the migration the vault's entry points revert, and the adapter's `upgrade` with them.
    assert_eq!(deposit(&f, &dfx, amount, false), Err(Error::Schema.into()));
    let code = e.deployer().upload_contract_wasm(ADAPTER_WASM);
    assert_eq!(
        run(&f, &f.admin, &a, "upgrade", (code,).into_val(e), &[]),
        Err(Error::Schema.into())
    );
    f.auth(&f.admin, "migrate", (config.clone(),).into_val(e));
    f.client().migrate(&config);
    assert_eq!(f.client().schema_version(), 3);
    assert_eq!(strategy.balance(&dfx), before);
    assert_eq!(deposit(&f, &dfx, amount, false), Ok(()));
    assert_eq!(
        rebalance(&f, &dfx, defindex::Instruction::Invest(a.clone(), amount)),
        Ok(())
    );
    let args = harvest(&f, &f.executor, None);
    assert_eq!(run(&f, &f.executor, &a, "harvest", args, &[]), Ok(()));
    let shares = defindex::Client::new(e, &dfx).balance(&f.user);
    assert_eq!(withdraw(&f, &dfx, shares), Ok(()));
    assert!(strategy.balance(&dfx) < amount / 100);
}
