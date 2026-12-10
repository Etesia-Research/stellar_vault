extern crate std;
use crate::{
    configure_tests::{call, calls, set_schema},
    testutils::{refused, wasm_functions, Fixture, VAULT_WASM},
    types::*,
};
use soroban_sdk::{
    testutils::{Address as _, MockAuth, MockAuthInvoke},
    Address, BytesN, IntoVal, Val, Vec,
};

const FLOWS: [&str; 14] = [
    "deposit",
    "deposit_bounded",
    "mint",
    "mint_bounded",
    "withdraw",
    "withdraw_bounded",
    "redeem",
    "redeem_bounded",
    "redeem_in_kind",
    "transfer",
    "approve",
    "transfer_from",
    "burn",
    "burn_from",
];
const VIEWS: [&str; 30] = [
    "config",
    "state",
    "holdings",
    "query_asset",
    "total_supply",
    "total_assets",
    "balance",
    "decimals",
    "name",
    "symbol",
    "allowance",
    "convert_to_shares",
    "convert_to_assets",
    "preview_deposit",
    "preview_redeem",
    "preview_mint",
    "preview_withdraw",
    "max_deposit",
    "max_mint",
    "liquid_assets",
    "max_withdraw",
    "max_redeem",
    "holdings_hash",
    "target_hash",
    "target",
    "pending_change",
    "locked",
    "schema_version",
    "authority",
    "executor",
];
const EXECUTOR: [&str; 9] = [
    "publish_target",
    "execute",
    "unwind",
    "recover_supply",
    "repay",
    "claim_rewards",
    "collect_fees",
    "checkpoint_fees",
    "extend_ttl",
];
const ADMIN: [&str; 6] = [
    "announce",
    "apply_change",
    "upgrade",
    "lock",
    "migrate",
    "configure",
];
const GUARDIAN: [&str; 2] = ["pause", "cancel"];

fn args(calls: &[(&str, Vec<Val>)], name: &str) -> Vec<Val> {
    calls.iter().find(|(n, _)| *n == name).unwrap().1.clone()
}
/// A vault with a matured pending fee change and an uploaded WASM, and the caller table on them.
fn setup() -> (Fixture, std::vec::Vec<(&'static str, Vec<Val>)>) {
    let f = Fixture::new(false, false);
    f.e.mock_all_auths();
    let hash = f.client().announce(&Change::Fees(Fees {
        management_bps: 200,
        performance_bps: 2000,
        recipient: f.recipient.clone(),
    }));
    let wasm = f.e.deployer().upload_contract_wasm(VAULT_WASM);
    f.e.mock_auths(&[]);
    f.advance(0, ROLE_DELAY);
    let calls = calls(&f, &hash, &wasm);
    (f, calls)
}
/// Each of `names`, with no authorization and with the same invocation authorized by each of `others`, reverts
/// on `holder`'s missing authorization.
fn others_refused(
    f: &Fixture,
    calls: &[(&str, Vec<Val>)],
    names: &[&str],
    holder: &Address,
    others: [&Address; 3],
) {
    for name in names {
        let args = args(calls, name);
        f.e.mock_auths(&[]);
        refused(&f.e, call(f, name, args.clone()), holder);
        for who in others {
            f.auth(who, name, args.clone());
            refused(&f.e, call(f, name, args.clone()), holder);
        }
    }
}

#[test]
fn every_entry_point_is_public_executor_admin_or_guardian_and_the_public_list_equals_a123() {
    let mut all = [
        &FLOWS[..],
        &VIEWS,
        &EXECUTOR,
        &ADMIN,
        &GUARDIAN,
        &["__constructor"],
    ]
    .concat();
    all.sort();
    let count = all.len();
    all.dedup();
    assert_eq!(all.len(), count);
    let spec = wasm_functions(VAULT_WASM);
    assert_eq!(spec, all);
    let restricted = [&EXECUTOR[..], &ADMIN, &GUARDIAN, &["__constructor"]].concat();
    let public: std::vec::Vec<_> = spec
        .iter()
        .filter(|n| !restricted.contains(&n.as_str()))
        .collect();
    let mut a123 = [&FLOWS[..], &VIEWS].concat();
    a123.sort();
    assert_eq!(public, a123);
}

#[test]
fn public_functions_need_the_owner_or_spender_and_no_role() {
    let (f, calls) = setup();
    let e = &f.e;
    // The address whose authorization each flow of the table needs: the spender, or else the owner.
    let needed = |name: &str| {
        if ["transfer_from", "burn_from"].contains(&name) {
            &f.executor
        } else {
            &f.user
        }
    };
    for name in FLOWS {
        e.mock_auths(&[]);
        refused(e, call(&f, name, args(&calls, name)), needed(name));
    }
    // An operator's authorization does not stand in for the owner of the assets.
    let by_operator: Vec<Val> = (1i128, &f.user, &f.user, &f.executor).into_val(e);
    f.auth(&f.executor, "deposit", by_operator.clone());
    refused(e, call(&f, "deposit", by_operator), &f.user);
    // With every authorization available, each flow asks for that address only, and each view for none.
    f.deposit(SEED_ASSETS);
    e.mock_all_auths();
    for name in FLOWS {
        assert_eq!(call(&f, name, args(&calls, name)), Ok(()), "{name}");
        let asked = e.auths();
        assert!(!asked.is_empty(), "{name}");
        assert!(asked.iter().all(|(who, _)| who == needed(name)), "{name}");
    }
    // `target` reads a published target.
    f.client().publish_target(&f.target(0));
    for name in VIEWS {
        assert_eq!(call(&f, name, args(&calls, name)), Ok(()), "{name}");
        assert!(e.auths().is_empty(), "{name}");
    }
}

#[test]
fn executor_functions_revert_for_any_other_caller() {
    let (f, calls) = setup();
    others_refused(
        &f,
        &calls,
        &EXECUTOR,
        &f.executor,
        [&f.admin, &f.guardian, &f.user],
    );
}

#[test]
fn admin_functions_revert_for_any_other_caller() {
    let (f, calls) = setup();
    others_refused(
        &f,
        &calls,
        &ADMIN,
        &f.admin,
        [&f.executor, &f.guardian, &f.user],
    );
}

#[test]
fn guardian_functions_revert_for_any_other_caller() {
    let (f, calls) = setup();
    others_refused(
        &f,
        &calls,
        &GUARDIAN,
        &f.guardian,
        [&f.admin, &f.executor, &f.user],
    );
}

/// The holder's exact entry runs the call, and it is all that `e.auths()` holds afterwards. Seven functions run
/// here; the other ten assert the same in an existing happy path of `tests.rs`: `execute`
/// (`target_auth_guarded_swap_and_nonce_replay`), `unwind` (`priced_unwind_restores_usdc`), `recover_supply`
/// (`yield_supply_cap_shrink_and_frozen_recovery_preserve_claims`), `repay`
/// (`flagship_cannot_borrow_and_paused_vault_allows_safe_repayment`), `claim_rewards`
/// (`reward_claim_measures_custody_and_rejects_false_report_atomically`), `collect_fees`
/// (`pending_fee_preview_matches_cash_flows_and_fee_receiver_value`), `checkpoint_fees`
/// (`long_dormancy_requires_executor_checkpoints`), and `pause`, `announce`, `apply_change`
/// (`pause_exits_and_timelocked_fee_role_handover`).
#[test]
fn each_restricted_function_runs_with_its_holders_exact_authorization() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.e.mock_all_auths();
    let hash = c.announce(&Change::Resume);
    let wasm = f.e.deployer().upload_contract_wasm(VAULT_WASM);
    f.e.mock_auths(&[]);
    let calls = calls(&f, &hash, &wasm);
    // `cancel` clears the pending change, `migrate` a pending migration; `upgrade` goes to the same build, so
    // that `lock` still runs after it.
    for (name, holder) in [
        ("publish_target", &f.executor),
        ("extend_ttl", &f.executor),
        ("cancel", &f.guardian),
        ("configure", &f.admin),
        ("migrate", &f.admin),
        ("upgrade", &f.admin),
        ("lock", &f.admin),
    ] {
        if name == "migrate" {
            set_schema(&f, 0);
        }
        let args = args(&calls, name);
        f.auth(holder, name, args.clone());
        assert_eq!(call(&f, name, args.clone()), Ok(()), "{name}");
        assert_eq!(f.e.auths(), f.authorized(holder, name, args), "{name}");
    }
    assert!(c.pending_change().is_none());
    assert_eq!(c.schema_version(), SCHEMA);
    assert!(c.locked());
}

#[test]
fn a_role_change_needs_the_admin_and_the_new_holder() {
    let f = Fixture::new(false, false);
    let (e, c) = (&f.e, f.client());
    let executor = Address::generate(e);
    let change = Change::Role(Role::Executor, executor.clone());
    f.auth(&f.admin, "announce", (change.clone(),).into_val(e));
    let hash = c.announce(&change);
    f.advance(0, ROLE_DELAY);
    let args: Vec<Val> = (hash.clone(),).into_val(e);
    f.auth(&executor, "apply_change", args.clone());
    refused(&f.e, call(&f, "apply_change", args.clone()), &f.admin);
    f.auth(&f.admin, "apply_change", args.clone());
    refused(&f.e, call(&f, "apply_change", args.clone()), &executor);
    let invoke = MockAuthInvoke {
        contract: &f.vault,
        fn_name: "apply_change",
        args: args.clone(),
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
    let mut both = f.authorized(&f.admin, "apply_change", args.clone());
    both.extend(f.authorized(&executor, "apply_change", args));
    assert_eq!(e.auths(), both);
    assert_eq!(c.config().executor, executor);
}

#[test]
fn the_upgrade_authority_is_the_stored_admin_follows_a_role_change_and_answers_on_every_stored_schema(
) {
    let f = Fixture::new(false, false);
    let (e, c) = (&f.e, f.client());
    assert_eq!(c.authority(), f.admin);
    let admin = Address::generate(e);
    e.mock_all_auths();
    let hash = c.announce(&Change::Role(Role::Admin, admin.clone()));
    f.advance(0, ROLE_DELAY);
    c.apply_change(&hash);
    let wasm = e.deployer().upload_contract_wasm(VAULT_WASM);
    e.mock_auths(&[]);
    assert_eq!(c.authority(), admin);
    // While a migration is pending, and when the stored schema is ahead of the code.
    for schema in [SCHEMA - 1, SCHEMA + 1] {
        set_schema(&f, schema);
        assert_eq!(c.authority(), admin);
    }
    set_schema(&f, SCHEMA);
    let calls = calls(&f, &BytesN::from_array(e, &[0; 32]), &wasm);
    for name in ["upgrade", "lock", "migrate", "configure"] {
        let args = args(&calls, name);
        f.auth(&f.admin, name, args.clone());
        refused(&f.e, call(&f, name, args), &admin);
    }
    let args = args(&calls, "upgrade");
    f.auth(&admin, "upgrade", args.clone());
    assert_eq!(call(&f, "upgrade", args.clone()), Ok(()));
    assert_eq!(e.auths(), f.authorized(&admin, "upgrade", args));
}

#[test]
fn the_executor_view_is_the_stored_executor_follows_a_role_change_and_waits_for_a_migration() {
    let f = Fixture::new(false, false);
    let (e, c) = (&f.e, f.client());
    assert_eq!(c.executor(), f.executor);
    let executor = Address::generate(e);
    e.mock_all_auths();
    let hash = c.announce(&Change::Role(Role::Executor, executor.clone()));
    f.advance(0, ROLE_DELAY);
    c.apply_change(&hash);
    e.mock_auths(&[]);
    assert_eq!(c.executor(), executor);
    set_schema(&f, 0);
    assert_eq!(c.try_executor(), Err(Ok(Error::Schema.into())));
}
