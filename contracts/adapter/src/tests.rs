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
    xdr::{ContractEventBody, ContractEventType, ScAddress, ScVal, ScVec},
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
// Test code: exits through the adapter on the pinned Blend stack, and valuation on the pinned DeFindex vault.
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
/// Every event the last call recorded and kept, of every type but diagnostics, as (type, contract, topics, data): unlike
/// `events().all()`, which keeps contract events only, this shows the host's system events.
fn recorded(e: &Env) -> std::vec::Vec<(ContractEventType, ScVal, ScVal, ScVal)> {
    let mut out = std::vec::Vec::new();
    for h in e.host().get_events().unwrap().0 {
        let ContractEventBody::V0(body) = h.event.body;
        if !h.failed_call && h.event.type_ != ContractEventType::Diagnostic {
            let contract = ScVal::Address(ScAddress::Contract(h.event.contract_id.unwrap()));
            out.push((
                h.event.type_,
                contract,
                ScVal::Vec(Some(ScVec(body.topics))),
                body.data,
            ));
        }
    }
    out
}
/// `(type, contract, topics, data)` as `recorded` lists them.
fn record_of(
    e: &Env,
    kind: ContractEventType,
    contract: &Address,
    topics: Vec<Val>,
    data: Val,
) -> (ContractEventType, ScVal, ScVal, ScVal) {
    let scval = |v: Val| ScVal::try_from_val(e, &v).unwrap();
    (
        kind,
        scval(contract.to_val()),
        scval(topics.to_val()),
        scval(data),
    )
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
    created_with_fee(f, a, 1000)
}
/// `created`, with the DeFindex vault fee `vault_fee` (basis points) instead of 1,000.
fn created_with_fee(f: &Fixture, a: &Address, vault_fee: u32) -> Address {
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
        &vault_fee,
        &assets,
        &f.router,
        &name_symbol,
        &false,
    )
}
/// Test code. An adapter, its DeFindex vault (`created`) and the binding by the vault admin: (adapter, DeFindex vault).
fn stack(f: &Fixture) -> (Address, Address) {
    stack_with_fee(f, 1000)
}
/// `stack`, with the DeFindex vault fee `vault_fee` (`created_with_fee`).
fn stack_with_fee(f: &Fixture, vault_fee: u32) -> (Address, Address) {
    let a = unbound(f);
    let dfx = created_with_fee(f, &a, vault_fee);
    bind(f, &a, &dfx);
    (a, dfx)
}
/// Asserts that the Etesia vault refuses with `error` the withdraw of `amount` that the adapter `a` makes for its parent
/// `dfx` (asked as the adapter, owner and operator; a refusal moves nothing), and that the adapter, called by its parent
/// for that amount, answers `InsufficientBalance`.
fn refused_by_the_vault(f: &Fixture, a: &Address, dfx: &Address, amount: i128, error: Error) {
    let e = &f.e;
    e.mock_auths(&[]);
    assert_eq!(
        e.as_contract(a, || f.client().try_withdraw(&amount, dfx, a, a)),
        Err(Ok(error.into()))
    );
    assert_eq!(
        e.as_contract(dfx, || {
            AdapterClient::new(e, a).try_withdraw(&amount, dfx, dfx)
        }),
        Err(Ok(StrategyError::InsufficientBalance))
    );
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
    // `events().all()` leaves out every event of a failed call (soroban-sdk `events.rs`: `Events::all` keeps only events
    // whose `failed_call` is false), so the checks of a refused upgrade below confirm the refusal and cannot detect a
    // publish placed before it. That a refused call leaves no event is the host's rollback of the failed frame.
    e.mock_auths(&[]);
    refused(e, call(e, &a, "upgrade", args.clone()), &f.admin);
    assert_eq!(e.events().all(), events(&f, &a, &[]));
    for who in [&f.executor, &f.guardian, &f.user] {
        refused(e, run(&f, who, &a, "upgrade", args.clone(), &[]), &f.admin);
        assert_eq!(e.events().all(), events(&f, &a, &[]));
    }
    f.auth(&f.admin, "lock", ().into_val(e));
    f.client().lock();
    assert_eq!(
        run(&f, &f.admin, &a, "upgrade", args, &[]),
        Err(StrategyError::NotAuthorized.into())
    );
    assert_eq!(e.events().all(), events(&f, &a, &[]));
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
    // Every event of the call: the host's `executable_update` system event (topics the old and the new executable,
    // data empty), then the adapter's `upgrade` event with the new hash as data. `events().all()` shows the second only.
    assert_eq!(
        e.events().all(),
        events(&f, &a, &[("upgrade", hash.clone().into_val(e))])
    );
    let Some(Executable::Wasm(old)) = code.clone() else {
        panic!("not a WASM executable")
    };
    let wasm =
        |h: &BytesN<32>| -> Val { vec![e, Symbol::new(e, "Wasm").to_val(), h.to_val()].to_val() };
    let system: Vec<Val> =
        (Symbol::new(e, "executable_update"), wasm(&old), wasm(&hash)).into_val(e);
    let topics: Vec<Val> = (String::from_str(e, "Etesia"), symbol_short!("upgrade")).into_val(e);
    assert_eq!(
        recorded(e),
        std::vec![
            record_of(
                e,
                ContractEventType::System,
                &a,
                system,
                Vec::<Val>::new(e).to_val()
            ),
            record_of(e, ContractEventType::Contract, &a, topics, hash.to_val()),
        ]
    );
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
    // A second adapter, not bound, created before the vault's upgrade: its constructor reads the vault's gated
    // `query_asset`.
    let second = unbound(&f);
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
    // Until the migration the vault's gated entry points revert: the DeFindex deposit, at the adapter's `balance`.
    assert_eq!(deposit(&f, &dfx, amount, false), Err(Error::Schema.into()));
    // The adapter's `withdraw`, called by its parent: the vault's `withdraw` refuses with `Schema`, which the adapter
    // answers with `InsufficientBalance`. Nothing moves.
    let cash = || (usdc(&f, &a), usdc(&f, &dfx), usdc(&f, &f.vault));
    let untouched = cash();
    refused_by_the_vault(&f, &a, &dfx, amount / 2, Error::Schema);
    assert_eq!(cash(), untouched);
    // The vault's `authority()` and `locked()` are outside the schema gate, so the adapter's `upgrade` passes in the
    // window for the vault admin and is refused, for the admin's missing authorization, to every other caller.
    let native = a.executable();
    let code = e.deployer().upload_contract_wasm(ADAPTER_WASM);
    let args: Vec<Val> = (code.clone(),).into_val(e);
    e.mock_auths(&[]);
    refused(e, call(e, &a, "upgrade", args.clone()), &f.admin);
    for who in [&f.executor, &f.guardian, &f.user] {
        refused(e, run(&f, who, &a, "upgrade", args.clone(), &[]), &f.admin);
    }
    assert_eq!(a.executable(), native);
    assert_eq!(run(&f, &f.admin, &a, "upgrade", args.clone(), &[]), Ok(()));
    assert_eq!(e.auths(), authorized(&f, &f.admin, &a, "upgrade", args));
    assert_eq!(
        e.events().all(),
        events(&f, &a, &[("upgrade", code.clone().into_val(e))])
    );
    assert_eq!(a.executable(), Some(Executable::Wasm(code)));
    // The optimized build answers the vault's `Schema` refusal of its `withdraw` the same way.
    refused_by_the_vault(&f, &a, &dfx, amount / 2, Error::Schema);
    assert_eq!(cash(), untouched);
    // `bind`, which reads only `authority()`, binds the second adapter in the window too (`bind` asserts the admin's
    // exact authorization); its `balance` reaches the gated vault and reverts until the migration.
    let other = Address::generate(e);
    bind(&f, &second, &other);
    assert_eq!(
        call(e, &second, "balance", (&other,).into_val(e)),
        Err(Error::Schema.into())
    );
    f.auth(&f.admin, "migrate", (config.clone(),).into_val(e));
    f.client().migrate(&config);
    assert_eq!(f.client().schema_version(), 3);
    assert_eq!(strategy.balance(&dfx), before);
    // The window's binding is the second adapter's one binding.
    let second = AdapterClient::new(e, &second);
    assert_eq!(second.balance(&other), 0);
    assert_eq!(
        second.try_balance(&dfx),
        Err(Ok(StrategyError::NotAuthorized))
    );
    let args: Vec<Val> = (&dfx,).into_val(e);
    assert_eq!(
        run(&f, &f.admin, &second.address, "bind", args, &[]),
        Err(StrategyError::NotAuthorized.into())
    );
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
#[test]
fn every_address_but_the_bound_parent_is_refused_on_balance_deposit_and_withdraw() {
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
    let strategy = AdapterClient::new(e, &a);
    assert_eq!(strategy.balance(&dfx), SEED_ASSETS);
    let other = Address::generate(e);
    let callers = [&other, &f.admin, &f.executor, &f.guardian, &f.user];
    let state = || {
        let mut out = std::vec![usdc(&f, &a), usdc(&f, &dfx), f.client().balance(&a)];
        out.extend(callers.iter().map(|who| usdc(&f, who)));
        out
    };
    let before = state();
    let refusal = Err(StrategyError::NotAuthorized.into());
    // The binding names one parent, the DeFindex vault; every other address, each with its own exact authorization of
    // the call, gets `NotAuthorized`.
    for who in callers {
        e.mock_auths(&[]);
        assert_eq!(call(e, &a, "balance", (who,).into_val(e)), refusal);
        let transfer = MockAuthInvoke {
            contract: &f.usdc,
            fn_name: "transfer",
            args: (who, &a, SEED_ASSETS).into_val(e),
            sub_invokes: &[],
        };
        let args = (SEED_ASSETS, who).into_val(e);
        assert_eq!(run(&f, who, &a, "deposit", args, &[transfer]), refusal);
        let args = (SEED_ASSETS, who, who).into_val(e);
        assert_eq!(run(&f, who, &a, "withdraw", args, &[]), refusal);
    }
    assert_eq!(state(), before);
    assert_eq!(strategy.balance(&dfx), SEED_ASSETS);
}
#[test]
fn withdraw_refuses_to_pay_the_etesia_vault_or_the_adapter() {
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
    let strategy = AdapterClient::new(e, &a);
    let amount = SEED_ASSETS / 10;
    assert!(amount <= f.client().max_withdraw(&a));
    let state = || {
        (
            usdc(&f, &a),
            usdc(&f, &dfx),
            usdc(&f, &f.vault),
            f.client().balance(&a),
        )
    };
    let before = state();
    // Called by its parent, the DeFindex vault (the invoker, so its `require_auth` holds with no mocked entry).
    e.mock_auths(&[]);
    for to in [&f.vault, &a] {
        assert_eq!(
            e.as_contract(&dfx, || strategy.try_withdraw(&amount, &dfx, to)),
            Err(Ok(StrategyError::NotAuthorized))
        );
        assert_eq!(state(), before);
    }
    // The same call paying the parent passes.
    assert_eq!(
        e.as_contract(&dfx, || strategy.try_withdraw(&amount, &dfx, &dfx)),
        Ok(Ok(SEED_ASSETS - amount))
    );
    assert_eq!(usdc(&f, &dfx) - before.1, amount);
}
/// Test code: a stand-in for the Etesia vault that pays a `withdraw`'s receiver the amount asked plus the stored
/// `extra` (negative pays short), from USDC it holds, or traps in `withdraw` while the stored `trap` is set; it values
/// one share at one USDC unit. The real vault never pays anything but the amount asked, so the adapter's check of the
/// receiver's balance (`ExternalError`, 422) can only be reached through a vault that misbehaves.
#[contract]
pub struct MisPayingVault;
#[contractimpl]
impl MisPayingVault {
    pub fn __constructor(e: Env, asset: Address, authority: Address, held: i128) {
        let store = e.storage().instance();
        store.set(&symbol_short!("asset"), &asset);
        store.set(&symbol_short!("authority"), &authority);
        store.set(&symbol_short!("held"), &held);
        store.set(&symbol_short!("extra"), &0i128);
    }
    pub fn query_asset(e: Env) -> Address {
        e.storage().instance().get(&symbol_short!("asset")).unwrap()
    }
    pub fn authority(e: Env) -> Address {
        e.storage()
            .instance()
            .get(&symbol_short!("authority"))
            .unwrap()
    }
    pub fn balance(e: Env, _id: Address) -> i128 {
        e.storage().instance().get(&symbol_short!("held")).unwrap()
    }
    pub fn convert_to_assets(_e: Env, shares: i128) -> i128 {
        shares
    }
    pub fn withdraw(
        e: Env,
        assets: i128,
        receiver: Address,
        owner: Address,
        _operator: Address,
    ) -> i128 {
        let store = e.storage().instance();
        if store.get(&symbol_short!("trap")).unwrap_or(false) {
            panic!("trap");
        }
        let extra: i128 = store.get(&symbol_short!("extra")).unwrap();
        let held = Self::balance(e.clone(), owner);
        store.set(&symbol_short!("held"), &(held - assets));
        TokenClient::new(&e, &Self::query_asset(e.clone())).transfer(
            &e.current_contract_address(),
            &receiver,
            &(assets + extra),
        );
        assets
    }
}
#[test]
fn withdraw_returns_external_error_unless_the_receiver_gets_exactly_the_amount() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let held = 10 * SEED_ASSETS;
    let vault = e.register(MisPayingVault, (&f.usdc, &f.admin, held));
    e.mock_all_auths();
    soroban_sdk::token::StellarAssetClient::new(e, &f.usdc).mint(&vault, &held);
    e.mock_auths(&[]);
    // The real adapter on the stand-in, bound by the stand-in's `authority()`, the vault admin, to the user.
    let args: Vec<Val> = vec![e, vault.clone().into_val(e)];
    let a = e.register(Adapter, (&f.usdc, args));
    bind(&f, &a, &f.user);
    let amount = SEED_ASSETS;
    let args: Vec<Val> = (amount, &f.user, &f.user).into_val(e);
    let state = || (usdc(&f, &f.user), usdc(&f, &vault), usdc(&f, &a));
    let before = state();
    for extra in [-1i128, 1] {
        e.as_contract(&vault, || {
            e.storage().instance().set(&symbol_short!("extra"), &extra)
        });
        assert_eq!(
            run(&f, &f.user, &a, "withdraw", args.clone(), &[]),
            Err(StrategyError::ExternalError.into())
        );
        assert_eq!(state(), before);
        assert_eq!(AdapterClient::new(e, &a).balance(&f.user), held);
    }
    e.as_contract(&vault, || {
        e.storage().instance().set(&symbol_short!("extra"), &0i128)
    });
    assert_eq!(run(&f, &f.user, &a, "withdraw", args.clone(), &[]), Ok(()));
    assert_eq!(e.auths(), authorized(&f, &f.user, &a, "withdraw", args));
    assert_eq!(state(), (before.0 + amount, before.1 - amount, before.2));
    assert_eq!(AdapterClient::new(e, &a).balance(&f.user), held - amount);
}
#[test]
fn a_trap_in_the_vault_s_withdraw_fails_the_adapter_s_call_and_is_not_insufficient_balance() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let held = 10 * SEED_ASSETS;
    let vault = e.register(MisPayingVault, (&f.usdc, &f.admin, held));
    e.mock_all_auths();
    soroban_sdk::token::StellarAssetClient::new(e, &f.usdc).mint(&vault, &held);
    e.mock_auths(&[]);
    let args: Vec<Val> = vec![e, vault.clone().into_val(e)];
    let a = e.register(Adapter, (&f.usdc, args));
    bind(&f, &a, &f.user);
    e.as_contract(&vault, || {
        e.storage().instance().set(&symbol_short!("trap"), &true)
    });
    let state = || (usdc(&f, &f.user), usdc(&f, &vault), usdc(&f, &a));
    let before = state();
    // The stand-in's `withdraw` traps: a failure that is not a contract error. The adapter's call fails with a host
    // error (the host narrows it to `Context`/`InvalidAction` at the call boundary), not with any contract error.
    let args: Vec<Val> = (SEED_ASSETS, &f.user, &f.user).into_val(e);
    let r = run(&f, &f.user, &a, "withdraw", args, &[]);
    assert_eq!(
        r,
        Err(soroban_sdk::Error::from_type_and_code(
            soroban_sdk::xdr::ScErrorType::Context,
            soroban_sdk::xdr::ScErrorCode::InvalidAction
        ))
    );
    assert_ne!(r, Err(StrategyError::InsufficientBalance.into()));
    assert_eq!(state(), before);
    assert_eq!(AdapterClient::new(e, &a).balance(&f.user), held);
}
#[test]
fn a_refusal_of_the_vault_s_withdraw_above_the_claim_on_a_stale_mark_or_above_spot_is_insufficient_balance_and_moves_nothing(
) {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let (a, dfx) = stack(&f);
    assert_eq!(deposit(&f, &dfx, 9 * SEED_ASSETS, false), Ok(()));
    assert_eq!(
        rebalance(
            &f,
            &dfx,
            defindex::Instruction::Invest(a.clone(), 9 * SEED_ASSETS)
        ),
        Ok(())
    );
    let strategy = AdapterClient::new(e, &a);
    let held = strategy.balance(&dfx);
    assert_eq!(held, 9 * SEED_ASSETS);
    let state = || {
        (
            usdc(&f, &a),
            usdc(&f, &dfx),
            usdc(&f, &f.vault),
            f.client().balance(&a),
        )
    };
    let before = state();
    // Above the adapter's claim, with spot to pay it (10,000 USDC): the vault's `InsufficientBalance`.
    assert_eq!(f.client().liquid_assets(), 10 * SEED_ASSETS);
    refused_by_the_vault(&f, &a, &dfx, held + 1, Error::InsufficientBalance);
    assert_eq!(state(), before);
    // A stale mark of an asset the vault holds: the vault's `Pricing`.
    f.donate(&f.xlm, SEED_ASSETS / 5);
    f.mark(&f.xlm, PRICE_SCALE, false);
    refused_by_the_vault(&f, &a, &dfx, 1, Error::Pricing);
    assert_eq!(state(), before);
    f.mark(&f.xlm, PRICE_SCALE, true);
    // Above what spot can pay, with no pool to release from: 2,000 USDC of spot replaced by the Reserve asset at par
    // leaves 8,000 of spot under a claim of 9,000. The vault's `Liquidity`.
    let cash = 2 * SEED_ASSETS;
    e.mock_all_auths();
    TokenClient::new(e, &f.usdc).burn(&f.vault, &cash);
    f.donate(&f.reserve, cash);
    let spot = f.client().liquid_assets();
    assert!(spot < strategy.balance(&dfx));
    let before = state();
    refused_by_the_vault(&f, &a, &dfx, spot + 1, Error::Liquidity);
    assert_eq!(state(), before);
}
#[test]
fn a_refusal_by_the_usdc_token_inside_the_vault_s_withdraw_is_insufficient_balance_and_moves_nothing(
) {
    use soroban_sdk::{
        testutils::storage::Instance as _,
        token::StellarAssetClient,
        xdr::{AccountFlags, AccountId, LedgerEntryData, LedgerKey, LedgerKeyAccount},
    };
    use std::{rc::Rc, string::ToString};
    let f = Fixture::new(false, false);
    let e = &f.e;
    let (a, dfx) = stack(&f);
    assert_eq!(deposit(&f, &dfx, 9 * SEED_ASSETS, false), Ok(()));
    assert_eq!(
        rebalance(
            &f,
            &dfx,
            defindex::Instruction::Invest(a.clone(), 9 * SEED_ASSETS)
        ),
        Ok(())
    );
    let strategy = AdapterClient::new(e, &a);
    let held = strategy.balance(&dfx);
    assert_eq!(held, 9 * SEED_ASSETS);
    // A deauthorization needs the issuer flag AUTH_REVOCABLE. The fixture keeps no handle on the USDC issuer: its
    // account, named by the asset contract's `name()` ("aaa:G..."), gets the flag in its ledger entry, written as
    // soroban-sdk's `StellarAssetIssuer::set_flag` writes it.
    let name = TokenClient::new(e, &f.usdc).name().to_string();
    let issuer = Address::from_str(e, name.split_once(':').unwrap().1);
    let key = Rc::new(LedgerKey::Account(LedgerKeyAccount {
        account_id: AccountId::try_from(&issuer).unwrap(),
    }));
    let (entry, live_until) = e.host().get_ledger_entry(&key).unwrap().unwrap();
    let mut entry = (*entry).clone();
    let LedgerEntryData::Account(ref mut account) = entry.data else {
        panic!("not an account")
    };
    account.flags |= AccountFlags::RevocableFlag as u32;
    e.host()
        .add_ledger_entry(&key, &Rc::new(entry), live_until)
        .unwrap();
    // A receiver whose USDC balance the asset's admin has deauthorized.
    let to = Address::generate(e);
    let sac = StellarAssetClient::new(e, &f.usdc);
    e.mock_all_auths();
    sac.set_authorized(&to, &false);
    e.mock_auths(&[]);
    assert!(!sac.authorized(&to));
    let state = || {
        (
            (
                usdc(&f, &a),
                usdc(&f, &dfx),
                usdc(&f, &f.vault),
                usdc(&f, &to),
            ),
            f.client().balance(&a),
            f.client().state(),
            e.as_contract(&a, || e.storage().instance().all()),
        )
    };
    let before = state();
    let amount = SEED_ASSETS;
    assert!(amount < held && amount < f.client().liquid_assets());
    // The vault's own withdraw to that receiver (asked as the adapter, owner and operator): it burns the shares, then
    // the USDC token's `transfer` refuses with its `BalanceDeauthorizedError`, contract error 11 (soroban-env-host
    // `builtin_contracts/contract_error.rs`), which reaches the caller unchanged. The vault's `CatchUp` has the same
    // code, but it needs more than a year since the last fee checkpoint, and no time has passed.
    let refusal = soroban_sdk::Error::from_contract_error(11);
    assert_eq!(refusal, Error::CatchUp.into());
    assert_eq!(
        e.as_contract(&a, || f.client().try_withdraw(&amount, &to, &a, &a)),
        Err(Ok(refusal))
    );
    // The first error of the call in the host's diagnostic events: raised by the USDC token, with its message. The
    // vault's own error events come after it and relay it.
    let error = ScVal::Symbol("error".try_into().unwrap());
    let first = e.host().get_events().unwrap().0.into_iter().find_map(|h| {
        let ContractEventBody::V0(body) = h.event.body;
        (h.event.type_ == ContractEventType::Diagnostic && body.topics.first() == Some(&error))
            .then(|| {
                (
                    h.event.contract_id.map(ScAddress::Contract),
                    body.topics.get(1).cloned(),
                    body.data,
                )
            })
    });
    assert_eq!(
        first,
        Some((
            Some(ScAddress::from(&f.usdc)),
            Some(ScVal::Error(soroban_sdk::xdr::ScError::Contract(11))),
            ScVal::try_from_val(e, &String::from_str(e, "balance is deauthorized").to_val())
                .unwrap(),
        ))
    );
    assert_eq!(state(), before);
    // The adapter, called by its parent with that receiver: `InsufficientBalance`, nothing moved.
    assert_eq!(
        e.as_contract(&dfx, || strategy.try_withdraw(&amount, &dfx, &to)),
        Err(Ok(StrategyError::InsufficientBalance))
    );
    assert_eq!(state(), before);
    // The admin authorizes the receiver again, and nothing else changes: the same call passes and pays it.
    e.mock_all_auths();
    sac.set_authorized(&to, &true);
    e.mock_auths(&[]);
    assert_eq!(
        e.as_contract(&dfx, || strategy.try_withdraw(&amount, &dfx, &to)),
        Ok(Ok(held - amount))
    );
    assert_eq!(usdc(&f, &to), amount);
    assert_eq!(usdc(&f, &f.vault), before.0 .2 - amount);
}
#[test]
fn harvest_states_the_price_per_share_at_par_and_after_a_known_gain() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let (a, dfx) = stack(&f);
    // 9,000 USDC through DeFindex into the adapter: the Etesia vault's equity is 10,000 USDC, its seed included, and
    // its share supply 10^16 units (12 decimals). No time passes: no management fee accrues.
    assert_eq!(deposit(&f, &dfx, 9 * SEED_ASSETS, false), Ok(()));
    assert_eq!(
        rebalance(
            &f,
            &dfx,
            defindex::Instruction::Invest(a.clone(), 9 * SEED_ASSETS)
        ),
        Ok(())
    );
    let harvested = |price_per_share: i128| {
        let args = harvest(&f, &f.executor, None);
        assert_eq!(
            run(&f, &f.executor, &a, "harvest", args.clone(), &[]),
            Ok(())
        );
        assert_eq!(e.auths(), authorized(&f, &f.executor, &a, "harvest", args));
        let event = HarvestEvent {
            amount: 0,
            from: f.executor.clone(),
            price_per_share,
        };
        assert_eq!(
            e.events().all().filter_by_contract(&a),
            events(&f, &a, &[("harvest", event.into_val(e))])
        );
    };
    // At par: one USDC per whole share, at 12 decimals.
    harvested(1_000_000_000_000);
    // A gain of 1,000 USDC: equity 11,000. The 10% performance fee takes 100 USDC of it, in shares minted to the fee
    // recipient, so a whole share is worth (11,000 - 100) / 10,000 = 1.09 USDC. In integers: the fee shares are
    // 10^27 x 10^16 / (11,000 x 10^25 - 10^27), floored, = 91,743,119,266,055, and 10^17 x 11,000 x 10^7 over the
    // supply 10,091,743,119,266,055, floored, is 1,090,000,000,000.
    f.donate(&f.usdc, SEED_ASSETS);
    harvested(1_090_000_000_000);
}
#[test]
fn bind_publishes_its_parent_and_a_refused_bind_publishes_nothing() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let a = unbound(&f);
    let dfx = created(&f, &a);
    let args: Vec<Val> = (&dfx,).into_val(e);
    // `events().all()` leaves out every event of a failed call (soroban-sdk `events.rs`: `Events::all` keeps only events
    // whose `failed_call` is false), so the checks of a refused bind, here and below, confirm the refusal and cannot
    // detect a publish placed before it. That a refused call leaves no event is the host's rollback of the failed frame.
    e.mock_auths(&[]);
    refused(e, call(e, &a, "bind", args.clone()), &f.admin);
    assert_eq!(e.events().all(), events(&f, &a, &[]));
    refused(e, run(&f, &f.executor, &a, "bind", args, &[]), &f.admin);
    assert_eq!(e.events().all(), events(&f, &a, &[]));
    // `bind` asserts the vault admin's exact authorization. Every event of the call, of every type: the adapter's `bind`
    // event only.
    bind(&f, &a, &dfx);
    assert_eq!(
        e.events().all(),
        events(&f, &a, &[("bind", dfx.clone().into_val(e))])
    );
    let topics: Vec<Val> = (String::from_str(e, "Etesia"), symbol_short!("bind")).into_val(e);
    assert_eq!(
        recorded(e),
        std::vec![record_of(
            e,
            ContractEventType::Contract,
            &a,
            topics,
            dfx.to_val()
        )]
    );
    let args: Vec<Val> = (Address::generate(e),).into_val(e);
    for who in [&f.admin, &f.user] {
        assert_eq!(
            run(&f, who, &a, "bind", args.clone(), &[]),
            Err(StrategyError::NotAuthorized.into())
        );
        assert_eq!(e.events().all(), events(&f, &a, &[]));
    }
}
#[test]
fn vault_and_parent_answer_without_authorization_and_write_nothing_before_and_after_the_binding() {
    use etesia_vault::testutils::invoked;
    use soroban_sdk::testutils::storage::Instance as _;
    let f = Fixture::new(false, false);
    let e = &f.e;
    let a = unbound(&f);
    let dfx = created(&f, &a);
    let c = AdapterClient::new(e, &a);
    // Ledgers pass until the adapter's instance lifetime is under the threshold of its extension (172,800): an
    // extension would show in it.
    let ttl = || e.as_contract(&a, || e.storage().instance().get_ttl());
    f.advance(0, ttl() - 100_000);
    assert_eq!(ttl(), 100_000);
    // The adapter's instance storage and lifetime, its USDC and its Etesia shares.
    let state = || {
        let all = e.as_contract(&a, || e.storage().instance().all());
        (all, ttl(), usdc(&f, &a), f.client().balance(&a))
    };
    // Each view, called with no authorization at all: what it answers, and that it took no authorization, published
    // nothing, called nothing (no call of the vault) and changed nothing.
    let viewed = |parent: Result<Address, StrategyError>| {
        let before = state();
        e.mock_auths(&[]);
        assert_eq!(c.vault(), f.vault);
        assert_eq!(e.auths(), std::vec![]);
        assert_eq!(e.events().all(), events(&f, &a, &[]));
        assert_eq!(invoked(e, &f.vault), std::vec![]);
        let answer = match c.try_parent() {
            Ok(Ok(p)) => Ok(p),
            Err(Ok(err)) => Err(err),
            other => panic!("{other:?}"),
        };
        assert_eq!(answer, parent);
        assert_eq!(e.auths(), std::vec![]);
        assert_eq!(e.events().all(), events(&f, &a, &[]));
        assert_eq!(invoked(e, &f.vault), std::vec![]);
        assert_eq!(state(), before);
    };
    viewed(Err(StrategyError::NotInitialized));
    bind(&f, &a, &dfx);
    viewed(Ok(dfx));
}
