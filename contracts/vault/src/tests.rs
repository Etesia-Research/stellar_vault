extern crate std;
use crate::{testutils::Fixture, types::*};
use soroban_sdk::{
    symbol_short,
    testutils::{Events, MockAuth, MockAuthInvoke},
    token::TokenClient,
    vec,
    xdr::{ContractEventBody, ScVal},
    IntoVal, TryFromVal,
};

#[test]
fn funded_seed_and_all_standard_round_trips() {
    let f = Fixture::new(false, false);
    let c = f.client();
    let e = &f.e;
    assert_eq!(c.total_supply(), SEED_ASSETS * SHARE_MULTIPLIER);
    assert_eq!(c.balance(&f.vault), c.total_supply());
    assert_eq!(c.query_asset(), f.usdc);
    assert_eq!(c.decimals(), 12);
    let shares = f.deposit(123_456_789);
    assert_eq!(shares, c.preview_deposit(&123_456_789));
    e.mock_all_auths();
    assert_eq!(
        c.withdraw(&12_345_678, &f.user, &f.user, &f.user),
        c.preview_withdraw(&12_345_678)
    );
    let assets = c.preview_mint(&12_345);
    assert_eq!(c.mint(&12_345, &f.user, &f.user, &f.user), assets);
    let remaining = c.balance(&f.user);
    let expected = c.preview_redeem(&remaining);
    assert_eq!(c.redeem(&remaining, &f.user, &f.user, &f.user), expected);
    assert_eq!(c.balance(&f.user), 0);
    assert_eq!(c.total_supply(), c.balance(&f.vault));
    assert!(c.try_burn(&f.vault, &1).is_err());
    assert!(c.try_transfer(&f.vault, &f.user, &1).is_err());
    assert!(c.try_deposit(&0, &f.user, &f.user, &f.user).is_err());
    assert_eq!(c.max_withdraw(&f.vault), 0);
    assert_eq!(c.max_deposit(&f.vault), 0);
}
#[test]
fn exact_deposit_auth_tree_and_no_unauthorized_issuance() {
    let f = Fixture::new(false, false);
    let c = f.client();
    let amount = 10_000_000;
    assert!(c.try_deposit(&amount, &f.user, &f.user, &f.user).is_err());
    f.e.mock_auths(&[MockAuth {
        address: &f.user,
        invoke: &MockAuthInvoke {
            contract: &f.vault,
            fn_name: "deposit",
            args: (amount, &f.user, &f.user, &f.user).into_val(&f.e),
            sub_invokes: &[MockAuthInvoke {
                contract: &f.usdc,
                fn_name: "transfer",
                args: (&f.user, &f.vault, amount).into_val(&f.e),
                sub_invokes: &[],
            }],
        },
    }]);
    assert_eq!(
        c.deposit(&amount, &f.user, &f.user, &f.user),
        amount * SHARE_MULTIPLIER
    );
}
#[test]
fn pending_fee_preview_matches_cash_flows_and_fee_receiver_value() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.deposit(SEED_ASSETS);
    f.advance(YEAR, 100);
    let expected = c.preview_deposit(&SEED_ASSETS);
    let minted = f.deposit(SEED_ASSETS);
    assert_eq!(expected, minted);
    let fee_shares = c.balance(&f.recipient);
    let value = c.convert_to_assets(&fee_shares);
    assert!((value - 2 * SEED_ASSETS / 100).abs() <= 1);
    assert_eq!(c.state().last_fee, f.e.ledger().timestamp());
    let before = c.total_supply();
    f.auth(&f.executor, "collect_fees", ().into_val(&f.e));
    c.collect_fees();
    assert_eq!(
        f.e.auths(),
        f.authorized(&f.executor, "collect_fees", ().into_val(&f.e))
    );
    assert_eq!(before, c.total_supply());
}
#[test]
fn gain_loss_recovery_and_performance_dilution() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.e.as_contract(&f.vault, || {
        let mut cfg = crate::storage::config(&f.e);
        cfg.fees.management_bps = 0;
        f.e.storage()
            .instance()
            .set(&crate::storage::Key::Config, &cfg);
    });
    f.donate(&f.usdc, SEED_ASSETS / 5);
    f.auth(&f.executor, "collect_fees", ().into_val(&f.e));
    c.collect_fees();
    let fees = c.balance(&f.recipient);
    assert!((c.convert_to_assets(&fees) - SEED_ASSETS / 50).abs() <= 1);
    let high = c.state().high_water;
    f.e.mock_all_auths();
    TokenClient::new(&f.e, &f.usdc).burn(&f.vault, &(SEED_ASSETS / 5));
    f.auth(&f.executor, "collect_fees", ().into_val(&f.e));
    c.collect_fees();
    assert_eq!(high, c.state().high_water);
    f.donate(&f.usdc, SEED_ASSETS / 5);
    f.auth(&f.executor, "collect_fees", ().into_val(&f.e));
    c.collect_fees();
    assert_eq!(fees, c.balance(&f.recipient));
}
#[test]
fn long_dormancy_requires_executor_checkpoints() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.advance(3 * YEAR + 4, 10);
    assert!(c.try_preview_deposit(&10_000_000).is_err());
    for _ in 0..3 {
        f.auth(&f.executor, "checkpoint_fees", ().into_val(&f.e));
        c.checkpoint_fees();
        assert_eq!(
            f.e.auths(),
            f.authorized(&f.executor, "checkpoint_fees", ().into_val(&f.e))
        );
    }
    assert_eq!(c.state().last_fee, 1_000_000 + 3 * YEAR);
    f.auth(&f.executor, "collect_fees", ().into_val(&f.e));
    c.collect_fees();
    assert_eq!(c.state().last_fee, f.e.ledger().timestamp());
}
#[test]
fn transfers_allowances_expiration_and_delegated_exit() {
    let f = Fixture::new(false, false);
    let c = f.client();
    let shares = f.deposit(SEED_ASSETS);
    f.e.mock_all_auths();
    c.approve(&f.user, &f.executor, &shares, &105);
    assert_eq!(c.allowance(&f.user, &f.executor), shares);
    c.transfer_from(&f.executor, &f.user, &f.admin, &1000);
    assert_eq!(c.balance(&f.admin), 1000);
    c.transfer(&f.admin, &f.user, &500);
    c.burn_from(&f.executor, &f.user, &500);
    f.advance(0, 6);
    assert_eq!(c.allowance(&f.user, &f.executor), 0);
    assert!(c
        .try_transfer_from(&f.executor, &f.user, &f.admin, &1)
        .is_err());
    c.approve(&f.user, &f.executor, &shares, &200);
    assert!(c.withdraw(&100, &f.user, &f.user, &f.executor) > 0);
    assert!(c.try_approve(&f.user, &f.executor, &1, &99).is_err());
    assert!(c.try_transfer(&f.user, &f.vault, &1).is_err());
}
#[test]
fn stale_price_basket_waives_only_exiting_entitlement() {
    let f = Fixture::new(false, false);
    let c = f.client();
    let shares = f.deposit(SEED_ASSETS);
    f.donate(&f.xlm, SEED_ASSETS / 5);
    f.mark(&f.xlm, PRICE_SCALE, false);
    f.advance(YEAR, 10);
    assert!(c.try_redeem(&shares, &f.user, &f.user, &f.user).is_err());
    let old = c.state().high_water;
    f.e.mock_all_auths();
    let minima = vec![&f.e, 0, 0, 0, 0];
    let paid = c.redeem_in_kind(&shares, &f.user, &f.user, &minima, &u64::MAX);
    let waiver = ScVal::try_from_val(&f.e, &symbol_short!("waiver")).unwrap();
    assert!(f.e.events().all().events().iter().any(|event| {
        let ContractEventBody::V0(body) = &event.body;
        body.topics.first() == Some(&waiver)
    }));
    assert!(paid.iter().any(|n| n > 0));
    assert_eq!(c.balance(&f.user), 0);
    assert_eq!(c.state().high_water, old);
    assert!(c.balance(&f.recipient) > 0);
}
#[test]
fn outstanding_supply_blocks_basket_and_failed_exit_preserves_everything() {
    let f = Fixture::new(true, false);
    let c = f.client();
    let shares = f.deposit(SEED_ASSETS);
    f.positions(SEED_ASSETS, 0, 0);
    let state = c.state();
    let user = c.balance(&f.user);
    f.e.mock_all_auths();
    assert!(c
        .try_redeem_in_kind(
            &shares,
            &f.user,
            &f.user,
            &vec![&f.e, 0, 0, 0, 0],
            &u64::MAX
        )
        .is_err());
    assert_eq!(c.state(), state);
    assert_eq!(c.balance(&f.user), user);
    c.recover_supply(&f.usdc, &SEED_ASSETS);
    assert!(c.holdings().iter().all(|h| h.supply == 0));
    c.redeem_in_kind(
        &shares,
        &f.user,
        &f.user,
        &vec![&f.e, 0, 0, 0, 0],
        &u64::MAX,
    );
}
#[test]
fn borrowed_principal_interest_liquidation_and_debt_rounding() {
    let f = Fixture::new(true, true);
    let c = f.client();
    let initial = c.total_assets();
    f.positions(0, SEED_ASSETS / 2, SEED_ASSETS / 4);
    assert_eq!(c.total_assets(), initial + SEED_ASSETS / 4);
    f.e.as_contract(&f.pool, || {
        f.e.storage()
            .instance()
            .set(&(symbol_short!("drate"), f.xlm.clone()), &(PRICE_SCALE + 1))
    });
    assert_eq!(c.total_assets(), initial + SEED_ASSETS / 4 - 1);
    f.positions(0, 0, SEED_ASSETS / 4);
    assert_eq!(c.total_assets(), initial - SEED_ASSETS / 4 - 1);
    assert_eq!(c.max_withdraw(&f.user), 0);
}
#[test]
fn target_auth_guarded_swap_and_nonce_replay() {
    let f = Fixture::new(false, false);
    let c = f.client();
    let action = Action::Swap(f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 40));
    let p = f.plan(vec![&f.e, action], 0);
    assert!(c.try_execute(&p).is_err());
    f.auth(&f.executor, "execute", (p.clone(),).into_val(&f.e));
    c.execute(&p);
    assert_eq!(
        f.e.auths(),
        f.authorized(&f.executor, "execute", (p.clone(),).into_val(&f.e))
    );
    assert_eq!(c.state().nonce, 1);
    assert_eq!(
        TokenClient::new(&f.e, &f.xlm).balance(&f.vault),
        SEED_ASSETS / 40
    );
    assert!(c.try_execute(&p).is_err());
}
#[test]
fn malicious_output_reentry_and_refund_roll_back_nonce_fees_and_transfers() {
    use soroban_sdk::xdr::{ScErrorCode, ScErrorType};
    let amount = SEED_ASSETS / 40;
    // The host refuses the reentrant call before the vault's own guard runs.
    let reentry =
        soroban_sdk::Error::from_type_and_code(ScErrorType::Context, ScErrorCode::InvalidAction);
    for (case, expected) in [Error::Slippage.into(), reentry, Error::Slippage.into()]
        .into_iter()
        .enumerate()
    {
        let f = Fixture::new(false, false);
        let c = f.client();
        let p = f.plan(vec![&f.e, Action::Swap(f.swap(&f.usdc, &f.xlm, amount))], 0);
        f.e.as_contract(&f.router, || {
            let store = f.e.storage().instance();
            match case {
                0 => store.set(&symbol_short!("output"), &1i128),
                1 => store.set(&symbol_short!("reenter"), &true),
                // A leftover-input refund: the vault did not spend exactly `amount`.
                _ => store.set(&symbol_short!("take"), &(amount - 1)),
            }
        });
        f.auth(&f.executor, "execute", (p.clone(),).into_val(&f.e));
        let state = c.state();
        let cash = c.liquid_assets();
        assert_eq!(c.try_execute(&p), Err(Ok(expected)));
        assert_eq!(state, c.state());
        assert_eq!(cash, c.liquid_assets());
    }
}
#[test]
fn pause_exits_and_timelocked_fee_role_handover() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.deposit(SEED_ASSETS);
    f.auth(&f.guardian, "pause", ().into_val(&f.e));
    c.pause();
    assert_eq!(
        f.e.auths(),
        f.authorized(&f.guardian, "pause", ().into_val(&f.e))
    );
    assert_eq!(c.max_deposit(&f.user), 0);
    let change = Change::Fees(Fees {
        management_bps: 0,
        performance_bps: 0,
        recipient: f.admin.clone(),
    });
    f.auth(&f.admin, "announce", (change.clone(),).into_val(&f.e));
    let hash = c.announce(&change);
    assert_eq!(
        f.e.auths(),
        f.authorized(&f.admin, "announce", (change.clone(),).into_val(&f.e))
    );
    f.auth(&f.admin, "apply_change", (hash.clone(),).into_val(&f.e));
    assert!(c.try_apply_change(&hash).is_err());
    f.advance(10, ROLE_DELAY);
    f.auth(&f.admin, "apply_change", (hash.clone(),).into_val(&f.e));
    c.apply_change(&hash);
    assert_eq!(
        f.e.auths(),
        f.authorized(&f.admin, "apply_change", (hash.clone(),).into_val(&f.e))
    );
    assert_eq!(c.config().fees.management_bps, 0);
    assert!(c.pending_change().is_none());
    f.e.mock_all_auths();
    assert!(c.withdraw(&100, &f.user, &f.user, &f.user) > 0);
    let change = Change::Role(Role::Executor, f.user.clone());
    let hash = c.announce(&change);
    f.advance(0, ROLE_DELAY);
    f.e.mock_auths(&[]);
    assert!(c.try_apply_change(&hash).is_err());
    let invoke = MockAuthInvoke {
        contract: &f.vault,
        fn_name: "apply_change",
        args: (hash.clone(),).into_val(&f.e),
        sub_invokes: &[],
    };
    f.e.mock_auths(&[
        MockAuth {
            address: &f.admin,
            invoke: &invoke,
        },
        MockAuth {
            address: &f.user,
            invoke: &invoke,
        },
    ]);
    c.apply_change(&hash);
    assert_eq!(c.config().executor, f.user);
}
#[test]
fn generated_cash_flow_sequences_conserve_assets_and_supply() {
    let f = Fixture::new(false, false);
    let c = f.client();
    let mut seed = 0x455445534941u64;
    let before = c.total_assets() + TokenClient::new(&f.e, &f.usdc).balance(&f.user);
    for _ in 0..100 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let n = i128::from(seed % 1_000_000 + 1);
        f.e.mock_all_auths();
        if seed.is_multiple_of(2) || c.balance(&f.user) < n * SHARE_MULTIPLIER {
            c.deposit(&n, &f.user, &f.user, &f.user);
        } else {
            c.withdraw(&n, &f.user, &f.user, &f.user);
        }
        assert_eq!(
            c.total_assets() + TokenClient::new(&f.e, &f.usdc).balance(&f.user),
            before
        );
        assert_eq!(
            c.total_supply(),
            c.balance(&f.vault) + c.balance(&f.user) + c.balance(&f.recipient)
        );
    }
}

#[test]
fn python_rust_plan_golden_vector() {
    use soroban_sdk::{
        xdr::{Limits, ReadXdr, ToXdr, WriteXdr},
        Address, BytesN,
    };
    let e = &soroban_sdk::Env::default();
    let fixture = include_str!("../../../fixtures/d4-plan-v1.json");
    let field = |k: &str| {
        let key = std::format!("\"{k}\": \"");
        let s = &fixture[fixture.find(&key).unwrap() + key.len()..];
        &s[..s.find('"').unwrap()]
    };
    let a = |s: &str| Address::from_str(e, s);
    let (usdc, xlm, eurc) = (
        a("CAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAKAL"),
        a("CAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDBWBA"),
        a("CAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAODX"),
    );
    let swap = |token_in: &Address, token_out: &Address, pair, amount, minimum, amount_in| {
        Action::Swap(Swap {
            token_in: token_in.clone(),
            token_out: token_out.clone(),
            amount,
            minimum,
            routes: vec![
                e,
                Route {
                    amount_in,
                    hops: vec![
                        e,
                        Hop::Soroswap(SoroswapHop {
                            pair: a(pair),
                            token_in: token_in.clone(),
                            token_out: token_out.clone(),
                        }),
                    ],
                },
            ],
        })
    };
    let plan = Plan {
        target: BytesN::from_array(
            e,
            &[
                0x1b, 0x62, 0xf3, 0x6d, 0x9f, 0x6c, 0x4d, 0xf2, 0xde, 0x18, 0xbb, 0xf2, 0xa7, 0x08,
                0xfb, 0x53, 0xda, 0xad, 0x81, 0xde, 0x03, 0x19, 0x3b, 0xa5, 0x71, 0x1d, 0x49, 0xe4,
                0x3c, 0x11, 0x7d, 0xba,
            ],
        ),
        epoch: 1794200000,
        nonce: 7,
        deadline: 1794200300,
        version: 1,
        actions: vec![
            e,
            Action::Withdraw(usdc.clone(), 125_000_000),
            swap(
                &xlm,
                &usdc,
                "CBYHA4DQOBYHA4DQOBYHA4DQOBYHA4DQOBYHA4DQOBYHA4DQOBYHAGEP",
                300_000_000,
                297_298_731,
                299_700_000,
            ),
            swap(
                &usdc,
                &eurc,
                "CBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGB2FE",
                450_000_000,
                1_784_117_655,
                449_550_000,
            ),
            Action::Supply(usdc, 10_000_000),
        ],
    };
    let bytes = plan.to_xdr(e);
    let golden = ScVal::from_xdr_base64(field("xdr"), Limits::none()).unwrap();
    assert_eq!(
        bytes.iter().collect::<std::vec::Vec<u8>>(),
        WriteXdr::to_xdr(&golden, Limits::none()).unwrap()
    );
    let hash = e.crypto().sha256(&bytes).to_array();
    let hex: std::string::String = hash.iter().map(|b| std::format!("{b:02x}")).collect();
    assert_eq!(hex, field("sha256"));
}
#[test]
fn yield_supply_cap_shrink_and_frozen_recovery_preserve_claims() {
    let f = Fixture::new(true, false);
    let c = f.client();
    let e = &f.e;
    let p = f.plan(
        vec![e, Action::Supply(f.usdc.clone(), SEED_ASSETS * 95 / 1000)],
        1000,
    );
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    c.execute(&p);
    assert_eq!(c.total_assets(), SEED_ASSETS);
    assert_eq!(c.liquid_assets(), SEED_ASSETS * 905 / 1000);
    e.as_contract(&f.pool, || {
        e.storage().instance().set(&symbol_short!("frozen"), &true)
    });
    let before = c.state();
    let args: soroban_sdk::Vec<soroban_sdk::Val> =
        (f.usdc.clone(), SEED_ASSETS * 95 / 1000).into_val(e);
    f.auth(&f.executor, "recover_supply", args.clone());
    assert!(c
        .try_recover_supply(&f.usdc, &(SEED_ASSETS * 95 / 1000))
        .is_err());
    assert_eq!(c.state(), before);
    e.as_contract(&f.pool, || {
        e.storage().instance().set(&symbol_short!("frozen"), &false)
    });
    f.auth(&f.executor, "recover_supply", args.clone());
    c.recover_supply(&f.usdc, &(SEED_ASSETS * 95 / 1000));
    assert_eq!(e.auths(), f.authorized(&f.executor, "recover_supply", args));
    assert_eq!(c.liquid_assets(), SEED_ASSETS);
    f.advance(0, 1);
    let mut t = f.target(1000);
    t.epoch = 2;
    f.auth(&f.executor, "publish_target", (t.clone(),).into_val(e));
    let hash = c.publish_target(&t);
    let p = Plan {
        actions: vec![e, Action::Supply(f.usdc.clone(), SEED_ASSETS / 10)],
        target: hash,
        epoch: 2,
        nonce: 1,
        version: 1,
        deadline: t.expiry,
    };
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    assert_eq!(c.try_execute(&p), Err(Ok(Error::Limit.into())));
    assert_eq!(c.liquid_assets(), SEED_ASSETS);
}
#[test]
fn synthetic_borrow_swap_repay_release_preserves_net_equity() {
    let f = Fixture::new(true, true);
    let c = f.client();
    let e = &f.e;
    let amount = SEED_ASSETS / 20;
    // A single bounded plan both reduces target error and builds a small, healthy short.
    let p = f.plan(
        vec![
            e,
            Action::Collateral(f.usdc.clone(), amount * 3),
            Action::Borrow(f.xlm.clone(), amount),
            Action::Swap(f.swap(&f.xlm, &f.usdc, amount)),
            Action::Swap(f.swap(&f.usdc, &f.reserve, amount * 2)),
        ],
        0,
    );
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    c.execute(&p);
    assert_eq!(c.total_assets(), SEED_ASSETS);
    assert_eq!(c.balance(&f.recipient), 0);
    assert!(c.holdings().iter().any(|h| h.debt == amount));
    let actions = vec![
        e,
        Action::Swap(f.swap(&f.usdc, &f.xlm, amount)),
        Action::Repay(f.xlm.clone(), amount),
        Action::Release(f.usdc.clone(), amount * 3),
    ];
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), 1u64, u64::MAX).into_val(e),
    );
    c.unwind(&actions, &1, &u64::MAX);
    assert_eq!(c.total_assets(), SEED_ASSETS);
    assert!(c
        .holdings()
        .iter()
        .all(|h| h.debt == 0 && h.collateral == 0));
}
#[test]
fn flagship_cannot_borrow_and_paused_vault_allows_safe_repayment() {
    let f = Fixture::new(true, false);
    let c = f.client();
    let p = f.plan(vec![&f.e, Action::Borrow(f.xlm.clone(), 100)], 0);
    f.auth(&f.executor, "execute", (p.clone(),).into_val(&f.e));
    assert_eq!(c.try_execute(&p), Err(Ok(Error::BorrowingDisabled.into())));
    let f = Fixture::new(true, true);
    let c = f.client();
    f.positions(0, SEED_ASSETS, 1000);
    f.donate(&f.xlm, 1000);
    f.mark(&f.xlm, PRICE_SCALE, false);
    f.auth(&f.guardian, "pause", ().into_val(&f.e));
    c.pause();
    f.auth(
        &f.executor,
        "repay",
        (f.xlm.clone(), 1000i128).into_val(&f.e),
    );
    c.repay(&f.xlm, &1000);
    assert_eq!(
        f.e.auths(),
        f.authorized(
            &f.executor,
            "repay",
            (f.xlm.clone(), 1000i128).into_val(&f.e)
        )
    );
    assert!(c.holdings().iter().all(|h| h.debt == 0));
}
#[test]
fn priced_unwind_restores_usdc() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.donate(&f.reserve, SEED_ASSETS / 10);
    let old = c.liquid_assets();
    let actions = vec![
        &f.e,
        Action::Swap(f.swap(&f.reserve, &f.usdc, SEED_ASSETS / 10)),
    ];
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), 0u64, u64::MAX).into_val(&f.e),
    );
    c.unwind(&actions, &0, &u64::MAX);
    assert_eq!(
        f.e.auths(),
        f.authorized(
            &f.executor,
            "unwind",
            (actions.clone(), 0u64, u64::MAX).into_val(&f.e)
        )
    );
    assert_eq!(c.liquid_assets(), old + SEED_ASSETS / 10);
    assert_eq!(c.state().nonce, 1);
    let borrow = vec![&f.e, Action::Borrow(f.xlm.clone(), 1)];
    f.auth(
        &f.executor,
        "unwind",
        (borrow.clone(), 1u64, 0u64).into_val(&f.e),
    );
    assert_eq!(
        c.try_unwind(&borrow, &1, &0),
        Err(Ok(Error::Expired.into()))
    );
    f.auth(
        &f.executor,
        "unwind",
        (borrow.clone(), 0u64, u64::MAX).into_val(&f.e),
    );
    assert_eq!(
        c.try_unwind(&borrow, &0, &u64::MAX),
        Err(Ok(Error::Replay.into()))
    );
}
#[test]
fn reject_expired_changed_or_unbounded_plans_before_custody_changes() {
    let f = Fixture::new(false, false);
    let c = f.client();
    let p = f.plan(
        vec![
            &f.e,
            Action::Swap(f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 40)),
        ],
        0,
    );
    for case in 0..5 {
        let mut bad = p.clone();
        let expected = match case {
            0 => {
                bad.deadline = 0;
                Error::Expired
            }
            1 => {
                bad.version = 2;
                Error::Replay
            }
            2 => {
                bad.epoch = 2;
                Error::Target
            }
            3 => {
                bad.actions = vec![&f.e];
                Error::Limit
            }
            _ => {
                bad.nonce = 1;
                Error::Replay
            }
        };
        f.auth(&f.executor, "execute", (bad.clone(),).into_val(&f.e));
        assert_eq!(c.try_execute(&bad), Err(Ok(expected.into())));
        assert_eq!(c.state().nonce, 0);
        assert_eq!(c.liquid_assets(), SEED_ASSETS);
    }
    let shares = f.deposit(SEED_ASSETS / 10);
    assert!(shares > 0);
    f.auth(&f.executor, "execute", (p.clone(),).into_val(&f.e));
    assert_eq!(c.try_execute(&p), Err(Ok(Error::Target.into())));
}
/// The cooldown check of `execute`: with `last_execution` = L > 0, a `cooldown` whose
/// sum with L does not fit in 32 bits is refused with `Limit`, as one that does fit and has not elapsed is, and back at
/// 1 the same plan shape executes. Each `configure`, `publish_target` and `execute` with its caller's exact
/// authorization.
fn cooldown_overflow(f: Fixture) {
    let c = f.client();
    let execute = |epoch: u64, output: &soroban_sdk::Address| {
        let mut t = f.target(0);
        t.epoch = epoch;
        f.auth(&f.executor, "publish_target", (t.clone(),).into_val(&f.e));
        let s = c.state();
        let p = Plan {
            target: c.publish_target(&t),
            epoch,
            nonce: s.nonce,
            version: s.version,
            deadline: t.expiry,
            actions: vec![
                &f.e,
                Action::Swap(f.swap(&f.usdc, output, SEED_ASSETS / 40)),
            ],
        };
        let args: soroban_sdk::Vec<soroban_sdk::Val> = (p.clone(),).into_val(&f.e);
        f.auth(&f.executor, "execute", args.clone());
        let r = c.try_execute(&p).map(|_| ()).map_err(|err| err.unwrap());
        if r.is_ok() {
            assert_eq!(f.e.auths(), f.authorized(&f.executor, "execute", args));
        }
        r
    };
    execute(1, &f.xlm).unwrap();
    let last = c.state().last_execution;
    assert!(last > 0);
    f.advance(5, 1);
    for (epoch, cooldown, expected) in [
        // The largest cooldown whose sum fits: not elapsed.
        (2, u32::MAX - last, Err(Error::Limit.into())),
        // The sum is 2^32: a trap before the change, which the `checked_add` now makes `Limit`.
        (3, u32::MAX - last + 1, Err(Error::Limit.into())),
        (4, u32::MAX, Err(Error::Limit.into())),
        (5, 1, Ok(())),
    ] {
        let mut config = c.config();
        config.cooldown = cooldown;
        f.auth(&f.admin, "configure", (config.clone(),).into_val(&f.e));
        c.configure(&config);
        let state = c.state();
        let cash = c.liquid_assets();
        assert_eq!(execute(epoch, &f.reserve), expected, "cooldown {cooldown}");
        if expected.is_err() {
            assert_eq!(c.state(), state);
            assert_eq!(c.liquid_assets(), cash);
        }
    }
    assert_eq!(c.state().nonce, 2);
}
#[test]
fn a_cooldown_whose_sum_with_the_last_execution_overflows_is_limit() {
    cooldown_overflow(Fixture::new(false, false));
}
#[test]
fn a_cooldown_whose_sum_with_the_last_execution_overflows_is_limit_in_the_release_wasm() {
    let f = Fixture::from_wasm(crate::testutils::VAULT_WASM, false, false);
    // The release build's seed is 1 USDC: the test build's seed in deposits sizes its swap as in the native test.
    f.deposit(SEED_ASSETS);
    cooldown_overflow(f);
}
#[test]
fn price_validity_insolvency_and_liquidity_views() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.deposit(SEED_ASSETS);
    f.donate(&f.xlm, 1000);
    for mark in [
        Mark {
            price: 0,
            timestamp: f.e.ledger().timestamp(),
        },
        Mark {
            price: PRICE_SCALE,
            timestamp: 1,
        },
        Mark {
            price: PRICE_SCALE,
            timestamp: u64::MAX,
        },
    ] {
        f.e.as_contract(&f.oracle, || f.e.storage().instance().set(&f.xlm, &mark));
        assert_eq!(c.try_total_assets(), Err(Ok(Error::Pricing.into())));
        assert_eq!(c.max_withdraw(&f.user), 0);
    }
    f.mark(&f.xlm, PRICE_SCALE, true);
    assert!(c.max_withdraw(&f.user) > 0);
    assert!(c.max_redeem(&f.user) > 0);
    assert!(c.max_mint(&f.user) > 0);
    assert_eq!(
        c.name(),
        soroban_sdk::String::from_str(&f.e, "Etesia Vault")
    );
    assert_eq!(c.symbol(), soroban_sdk::String::from_str(&f.e, "ETESIA"));
    let f = Fixture::new(true, true);
    f.positions(0, 0, SEED_ASSETS * 2);
    assert!(f.client().total_assets() < 0);
    assert_eq!(
        f.client().try_preview_deposit(&1),
        Err(Ok(Error::Insolvent.into()))
    );
}
#[test]
fn bounded_user_methods_reject_bad_quotes_and_expired_calls() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.deposit(SEED_ASSETS);
    f.e.mock_all_auths();
    let state = c.state();
    assert_eq!(
        c.try_deposit_bounded(&1, &f.user, &f.user, &f.user, &MAX_AMOUNT, &u64::MAX),
        Err(Ok(Error::Slippage.into()))
    );
    assert_eq!(
        c.try_mint_bounded(&100_000, &f.user, &f.user, &f.user, &0, &u64::MAX),
        Err(Ok(Error::Slippage.into()))
    );
    assert_eq!(
        c.try_withdraw_bounded(&1, &f.user, &f.user, &f.user, &0, &u64::MAX),
        Err(Ok(Error::Slippage.into()))
    );
    assert_eq!(
        c.try_redeem_bounded(&100_000, &f.user, &f.user, &f.user, &100, &u64::MAX),
        Err(Ok(Error::Slippage.into()))
    );
    assert_eq!(
        c.try_deposit_bounded(&1, &f.user, &f.user, &f.user, &1, &0),
        Err(Ok(Error::Expired.into()))
    );
    assert_eq!(state, c.state());
    c.extend_ttl(&vec![&f.e, f.user.clone()], &vec![&f.e, f.executor.clone()]);
    assert_eq!(c.try_convert_to_shares(&-1), Err(Ok(Error::Invalid.into())));
    assert_eq!(c.try_convert_to_assets(&-1), Err(Ok(Error::Invalid.into())));
}
#[test]
fn guardian_cancel_and_mature_resume() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.e.mock_all_auths();
    c.pause();
    let hash = c.announce(&Change::Resume);
    c.cancel(&hash);
    assert!(c.pending_change().is_none());
    assert_eq!(c.try_apply_change(&hash), Err(Ok(Error::Timelock.into())));
    let hash = c.announce(&Change::Resume);
    f.advance(0, ROLE_DELAY);
    c.apply_change(&hash);
    assert!(!c.state().paused);
    let invalid = Change::Fees(Fees {
        management_bps: 301,
        performance_bps: 1000,
        recipient: f.recipient.clone(),
    });
    assert_eq!(c.try_announce(&invalid), Err(Ok(Error::Invalid.into())));
}

#[test]
fn a_pending_reward_does_not_block_priced_flows_and_held_rewards_count_once() {
    use crate::testutils::{ReserveEmissionData, UserEmissionData};
    let f = Fixture::new(true, false);
    let c = f.client();
    let e = &f.e;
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
    assert_eq!(c.total_assets(), SEED_ASSETS * 11 / 10);
    assert!(c
        .try_redeem_in_kind(&1, &f.user, &f.user, &vec![e, 0, 0, 0, 0], &u64::MAX)
        .is_err());
    e.as_contract(&f.vault, || {
        let mut cfg = crate::storage::config(e);
        let i = cfg.assets.iter().position(|a| a.address == f.risk).unwrap() as u32;
        let mut a = cfg.assets.get(i).unwrap();
        a.kind = AssetKind::Reward;
        cfg.assets.set(i, a);
        e.storage()
            .instance()
            .set(&crate::storage::Key::Config, &cfg);
    });
    f.auth(&f.executor, "claim_rewards", ().into_val(e));
    assert_eq!(c.claim_rewards(), 0);
    f.donate(&f.risk, 123);
    assert_eq!(c.total_assets(), SEED_ASSETS * 11 / 10 + 123);
}
#[test]
fn unsafe_routes_and_hop_variants_are_rejected_before_pricing() {
    use soroban_sdk::{testutils::Address as _, Address, BytesN};
    let f = Fixture::new(false, false);
    let c = f.client();
    let e = &f.e;
    let p = f.plan(
        vec![e, Action::Swap(f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 40))],
        0,
    );
    // A stale XLM mark fails any check that needs a price: the route checks must not.
    f.mark(&f.xlm, PRICE_SCALE, false);
    let (usdc, xlm, pool) = (f.usdc.clone(), f.xlm.clone(), Address::generate(e));
    let foreign = Hop::Soroswap(SoroswapHop {
        pair: pool.clone(),
        token_in: usdc.clone(),
        token_out: xlm.clone(),
    });
    let others = [
        Hop::Aqua(AquaHop {
            steps: vec![
                e,
                (
                    vec![e, usdc.clone(), xlm.clone()],
                    BytesN::from_array(e, &[1; 32]),
                    xlm.clone(),
                ),
            ],
            token_in: usdc.clone(),
        }),
        Hop::Sushi(SushiHop {
            pool: pool.clone(),
            token_in: usdc.clone(),
            token_out: xlm.clone(),
            zero_for_one: true,
        }),
        Hop::Phoenix(PhoenixHop {
            pool: pool.clone(),
            token_in: usdc.clone(),
            token_out: xlm.clone(),
        }),
        Hop::Comet(CometHop {
            pool: pool.clone(),
            token_in: usdc.clone(),
            token_out: xlm.clone(),
        }),
    ];
    let amount = SEED_ASSETS / 40;
    let unknown = Address::generate(e);
    let mut cases = std::vec::Vec::new();
    for hop in others.iter().chain([&foreign]) {
        cases.push((
            vec![
                e,
                Route {
                    amount_in: amount,
                    hops: vec![e, hop.clone()],
                },
            ],
            Error::Unauthorized,
        ));
    }
    for path in [
        &[&usdc, &unknown, &xlm][..],
        &[&usdc, &usdc, &xlm],
        &[&usdc, &xlm, &f.risk, &xlm],
        &[&usdc, &f.risk, &f.reserve, &f.risk, &usdc, &xlm],
    ] {
        cases.push((vec![e, f.route(amount, path)], Error::Invalid));
    }
    let empty = Route {
        amount_in: amount,
        hops: vec![e],
    };
    cases.push((vec![e], Error::Invalid));
    cases.push((vec![e, empty], Error::Invalid));
    let mut many = vec![e];
    for _ in 0..16 {
        many.push_back(f.route(amount / 16, &[&usdc, &xlm]));
    }
    cases.push((many, Error::Invalid));
    for (routes, expected) in cases {
        let mut s = f.swap(&usdc, &xlm, amount);
        s.routes = routes;
        let mut bad = p.clone();
        bad.actions = vec![e, Action::Swap(s)];
        f.auth(&f.executor, "execute", (bad.clone(),).into_val(e));
        assert_eq!(c.try_execute(&bad), Err(Ok(expected.into())));
        assert_eq!(c.state().nonce, 0);
    }
    // Only an admissible route reaches the Reflector floor.
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    assert_eq!(c.try_execute(&p), Err(Ok(Error::Pricing.into())));
    f.mark(&f.xlm, PRICE_SCALE, true);
    let mut bad = p.clone();
    let mut s = f.swap(&usdc, &xlm, amount);
    s.minimum = 1;
    bad.actions = vec![e, Action::Swap(s)];
    f.auth(&f.executor, "execute", (bad.clone(),).into_val(e));
    assert_eq!(c.try_execute(&bad), Err(Ok(Error::Slippage.into())));
    assert_eq!(c.state().nonce, 0);
}
#[test]
fn repeated_individually_legal_unwinds_obey_aggregate_turnover() {
    let f = Fixture::new(false, false);
    let c = f.client();
    let e = &f.e;
    f.donate(&f.reserve, SEED_ASSETS);
    let amount = SEED_ASSETS / 5;
    let actions = vec![e, Action::Swap(f.swap(&f.reserve, &f.usdc, amount))];
    for nonce in 0..5u64 {
        f.auth(
            &f.executor,
            "unwind",
            (actions.clone(), nonce, u64::MAX).into_val(e),
        );
        c.unwind(&actions, &nonce, &u64::MAX);
    }
    f.donate(&f.reserve, amount);
    let state = c.state();
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), 5u64, u64::MAX).into_val(e),
    );
    assert_eq!(
        c.try_unwind(&actions, &5, &u64::MAX),
        Err(Ok(Error::Limit.into()))
    );
    assert_eq!(state, c.state());
    f.advance(0, 17_280);
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), 5u64, u64::MAX).into_val(e),
    );
    c.unwind(&actions, &5, &u64::MAX);
    assert_eq!(c.state().nonce, 6);
}
#[test]
fn swap_output_at_the_floor_binds_the_window_loss_limit() {
    // Turnover stays under its cap, so only the loss half of the window check can fail.
    let f = Fixture::new(false, false);
    let c = f.client();
    let e = &f.e;
    let s = f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 40);
    let loss = s.amount - s.minimum;
    e.as_contract(&f.router, || {
        e.storage()
            .instance()
            .set(&symbol_short!("output"), &s.minimum)
    });
    let p = f.plan(vec![e, Action::Swap(s.clone())], 0);
    for (max_loss_bps, expected) in [(2, Err(Ok(Error::Limit.into()))), (3, Ok(Ok(())))] {
        // 0.25 USDC lost on 1,000 USDC is 2.5 bps.
        e.as_contract(&f.vault, || {
            let mut config = crate::storage::config(e);
            config.max_loss_bps = max_loss_bps;
            e.storage()
                .instance()
                .set(&crate::storage::Key::Config, &config);
        });
        f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
        assert_eq!(c.try_execute(&p), expected);
    }
    assert_eq!((c.state().turnover, c.state().loss), (s.amount, loss));
}
#[test]
fn nonprofitable_fee_settlement_never_resets_mark_and_fractional_fees_accumulate() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    e.as_contract(&f.vault, || {
        let mut s = crate::storage::state(e);
        let mut fees = crate::storage::config(e).fees;
        let h = s.high_water;
        assert_eq!(crate::fees::performance(e, &mut s, &fees, 0), 0);
        assert_eq!(s.high_water, h);
        fees.performance_bps = 0;
        assert_eq!(
            crate::fees::performance(e, &mut s, &fees, SEED_ASSETS * 2),
            0
        );
        assert!(s.high_water > h);
        let mut tiny = s.clone();
        tiny.supply = 1;
        tiny.high_water = 0;
        fees.performance_bps = 1000;
        assert_eq!(crate::fees::performance(e, &mut tiny, &fees, 1), 0);
        assert_eq!(tiny.high_water, 0);
        assert!(crate::math::mul_div(e, i128::MAX, i128::MAX, i128::MAX, false) == i128::MAX);
    });
    for _ in 0..100 {
        f.advance(1, 0);
        f.auth(&f.executor, "checkpoint_fees", ().into_val(e));
        f.client().checkpoint_fees();
    }
    assert!(f.client().balance(&f.recipient) > 0);
    assert_eq!(f.client().state().last_fee, 1_000_100);
}
#[test]
fn health_guard_rejects_stale_pool_oracle_and_undercollateralized_positions() {
    let f = Fixture::new(true, true);
    let c = f.client();
    let e = &f.e;
    f.positions(0, SEED_ASSETS / 10, SEED_ASSETS / 10);
    f.donate(&f.reserve, SEED_ASSETS / 20);
    let actions = vec![
        e,
        Action::Swap(f.swap(&f.reserve, &f.usdc, SEED_ASSETS / 20)),
    ];
    let args: soroban_sdk::Vec<soroban_sdk::Val> = (actions.clone(), 0u64, u64::MAX).into_val(e);
    f.auth(&f.executor, "unwind", args.clone());
    assert_eq!(
        c.try_unwind(&actions, &0, &u64::MAX),
        Err(Ok(Error::Limit.into()))
    );
    f.positions(0, SEED_ASSETS / 2, SEED_ASSETS / 10);
    f.mark(&f.xlm, PRICE_SCALE, false);
    f.auth(&f.executor, "unwind", args);
    assert_eq!(
        c.try_unwind(&actions, &0, &u64::MAX),
        Err(Ok(Error::Pricing.into()))
    );
}

#[test]
fn shrinking_residual_blocks_allocations_until_pool_recovery_and_allows_reentry() {
    let f = Fixture::new(true, false);
    let c = f.client();
    let e = &f.e;
    let p = f.plan(
        vec![e, Action::Supply(f.usdc.clone(), SEED_ASSETS * 95 / 1000)],
        1000,
    );
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    c.execute(&p);
    f.advance(0, 1);
    let mut t = f.target(1000);
    t.epoch = 2;
    // Trend grows to 40%: residual is 55%, with 5.5% equity allowed in lending.
    for (i, a) in c.config().assets.iter().enumerate() {
        t.weights.set(
            i as u32,
            match a.kind {
                AssetKind::Settlement => 800,
                AssetKind::Xlm => 250,
                AssetKind::Risk => 4000,
                AssetKind::Reserve => 4950,
                _ => 0,
            },
        );
    }
    f.auth(&f.executor, "publish_target", (t.clone(),).into_val(e));
    let hash = c.publish_target(&t);
    let mut p = Plan {
        target: hash,
        epoch: 2,
        nonce: 1,
        version: 1,
        deadline: t.expiry,
        actions: vec![e, Action::Swap(f.swap(&f.usdc, &f.risk, SEED_ASSETS / 20))],
    };
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    assert_eq!(c.try_execute(&p), Err(Ok(Error::Limit.into())));
    p.actions = vec![e, Action::Withdraw(f.usdc.clone(), SEED_ASSETS * 4 / 100)];
    e.as_contract(&f.pool, || {
        e.storage().instance().set(&symbol_short!("frozen"), &true)
    });
    let state = c.state();
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    assert!(c.try_execute(&p).is_err());
    assert_eq!(c.state(), state);
    e.as_contract(&f.pool, || {
        e.storage().instance().set(&symbol_short!("frozen"), &false)
    });
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    c.execute(&p);
    assert_eq!(
        c.holdings()
            .iter()
            .find(|h| h.asset == f.usdc)
            .unwrap()
            .supply,
        SEED_ASSETS * 55 / 1000
    );
    // The executor completes recovery, then a fresh target permits re-entry.
    f.auth(
        &f.executor,
        "recover_supply",
        (f.usdc.clone(), SEED_ASSETS * 55 / 1000).into_val(e),
    );
    c.recover_supply(&f.usdc, &(SEED_ASSETS * 55 / 1000));
    f.advance(0, 1);
    t = f.target(1000);
    t.epoch = 3;
    f.auth(&f.executor, "publish_target", (t.clone(),).into_val(e));
    p.target = c.publish_target(&t);
    p.epoch = 3;
    p.nonce = 2;
    p.actions = vec![e, Action::Supply(f.usdc.clone(), SEED_ASSETS / 20)];
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    c.execute(&p);
}

#[test]
fn a_lossy_swap_may_leave_supply_above_the_limit_within_one_percent_of_it_until_it_is_withdrawn() {
    let f = Fixture::new(true, false);
    let c = f.client();
    let e = &f.e;
    let usdc = f.usdc.clone();
    let run = |epoch: u64, yield_bps: u32, actions: soroban_sdk::Vec<Action>| {
        f.advance(0, 1);
        let mut t = f.target(yield_bps);
        t.epoch = epoch;
        f.auth(&f.executor, "publish_target", (t.clone(),).into_val(e));
        let p = Plan {
            target: c.publish_target(&t),
            epoch,
            nonce: c.state().nonce,
            version: 1,
            deadline: t.expiry,
            actions,
        };
        f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
        c.try_execute(&p).map(|_| ()).map_err(|err| err.unwrap())
    };
    let supply = || {
        c.holdings()
            .iter()
            .find(|h| h.asset == usdc)
            .unwrap()
            .supply
    };
    let limit = || c.total_assets() * 95 / 1000; // the flat target's 9.5% limit
    let excess = || supply() - limit();
    // A swap into the reserve, marked at `price` basis points, that fills at its 1% floor.
    let swap = |amount: i128, price: i128| {
        let mut s = f.swap(&usdc, &f.reserve, amount);
        s.minimum = (amount * 9_900 + price - 1) / price;
        e.as_contract(&f.router, || {
            e.storage()
                .instance()
                .set(&symbol_short!("output"), &s.minimum)
        });
        Action::Swap(s)
    };
    // The keeper's position: the limit less its accrual margin.
    let margin = limit() / 100_000 + 1;
    assert_eq!(
        run(
            1,
            1000,
            vec![e, Action::Supply(usdc.clone(), limit() - margin)]
        ),
        Ok(())
    );
    // Each 19% swap loses 1.9 USDC and lowers the limit by 9.5% of it. Four of them leave the supply above the
    // lowered limit, within 1% of it.
    for (epoch, expected) in (2..6).zip([1_795_499, 3_600_499, 5_405_499, 7_210_499]) {
        assert_eq!(
            run(epoch, 1000, vec![e, swap(SEED_ASSETS / 100 * 19, 10_000)]),
            Ok(())
        );
        assert_eq!(excess(), expected);
    }
    assert_eq!(limit() / 100, 9_427_800);
    // Within the tolerance, new supply is still refused, even beside a swap that lowers the distance.
    assert_eq!(
        run(
            6,
            1000,
            vec![
                e,
                swap(SEED_ASSETS / 100, 10_000),
                Action::Supply(usdc.clone(), 1)
            ]
        ),
        Err(Error::Limit.into())
    );
    // A lower reserve mark brings the supply close to the tolerance: a swap that would cross it is refused, a smaller
    // one passes.
    f.mark(&f.reserve, PRICE_SCALE * 9_975 / 10_000, true);
    assert_eq!(excess(), 8_997_449);
    assert_eq!(
        run(7, 1000, vec![e, swap(SEED_ASSETS / 10, 9_975)]),
        Err(Error::Limit.into())
    );
    assert_eq!(
        run(8, 1000, vec![e, swap(SEED_ASSETS / 100, 9_975)]),
        Ok(())
    );
    assert_eq!((excess(), limit() / 100), (9_092_449, 9_408_980));
    // Beyond the tolerance only withdrawals pass, and a partial one may stay beyond it.
    f.mark(&f.reserve, PRICE_SCALE * 9_950 / 10_000, true);
    assert_eq!((excess(), limit() / 100), (10_902_971, 9_390_875));
    assert_eq!(
        run(9, 1000, vec![e, swap(SEED_ASSETS / 100, 9_950)]),
        Err(Error::Limit.into())
    );
    assert_eq!(
        run(10, 1000, vec![e, Action::Withdraw(usdc.clone(), 1_000_000)]),
        Ok(())
    );
    assert_eq!(excess(), 9_902_971);
    assert_eq!(
        run(
            11,
            1000,
            vec![e, Action::Withdraw(usdc.clone(), 9_902_971 + margin)]
        ),
        Ok(())
    );
    assert!(excess() < 0);
    // A target that allows no lending gives no tolerance: the parked supply blocks swaps until it is withdrawn,
    // and it can be withdrawn in parts.
    assert_eq!(
        run(12, 0, vec![e, swap(SEED_ASSETS / 100, 9_950)]),
        Err(Error::Limit.into())
    );
    let parked = supply();
    assert_eq!(
        run(13, 0, vec![e, Action::Withdraw(usdc.clone(), parked / 2)]),
        Ok(())
    );
    assert_eq!(
        run(14, 0, vec![e, Action::Withdraw(usdc.clone(), supply())]),
        Ok(())
    );
    assert_eq!(run(15, 0, vec![e, swap(SEED_ASSETS / 100, 9_950)]), Ok(()));
}

#[test]
fn prefunded_donations_cannot_rebootstrap_or_steal_rounding_from_bounded_deposits() {
    use soroban_sdk::{testutils::Address as _, token::StellarAssetClient, Address};
    let f = Fixture::new(false, false);
    let e = &f.e;
    let address = Address::generate(e);
    e.mock_all_auths();
    StellarAssetClient::new(e, &f.usdc).mint(&address, &SEED_ASSETS);
    e.register_at(
        &address,
        crate::Vault,
        (f.client().config(), f.admin.clone()),
    );
    let c = crate::VaultClient::new(e, &address);
    assert_eq!(c.total_supply(), SEED_ASSETS * SHARE_MULTIPLIER);
    assert_eq!(c.total_assets(), SEED_ASSETS * 2);
    let before = c.state();
    assert!(c
        .try_deposit_bounded(&1, &f.user, &f.user, &f.user, &SHARE_MULTIPLIER, &u64::MAX)
        .is_err());
    assert_eq!(before, c.state());
    let shares = c.deposit(&SEED_ASSETS, &f.user, &f.user, &f.user);
    let mark = c.state().high_water;
    c.redeem(&shares, &f.user, &f.user, &f.user);
    assert!(c.state().high_water >= mark);
    assert_eq!(c.balance(&address), SEED_ASSETS * SHARE_MULTIPLIER);
    assert!(c.try_transfer(&address, &f.user, &1).is_err());
    assert!(c.try_burn(&address, &1).is_err());
}

#[test]
fn the_release_build_takes_a_seed_of_1_usdc() {
    use soroban_sdk::{Address, Val, Vec};
    let (seed, shares) = (10_000_000i128, 10_000_000 * SHARE_MULTIPLIER);
    let f = Fixture::from_wasm(crate::testutils::VAULT_WASM, false, false);
    let (e, c) = (&f.e, f.client());
    assert_eq!(c.total_supply(), shares);
    assert_eq!(c.balance(&f.vault), shares);
    assert_eq!(c.total_assets(), seed);
    let config = c.config();
    // A WASM constructor runs below the host's create-contract call: its auths are not root auths.
    e.mock_all_auths_allowing_non_root_auth();
    let other = e.register(
        crate::testutils::VAULT_WASM,
        (config.clone(), f.admin.clone()),
    );
    let events = e.events().all().filter_by_contract(&other);
    let init: Vec<(Address, Vec<Val>, Val)> = vec![
        e,
        (
            other.clone(),
            (symbol_short!("mint"), &other, &other).into_val(e),
            shares.into_val(e),
        ),
        (
            other.clone(),
            (symbol_short!("init"), 2u32).into_val(e),
            (config, seed, shares).into_val(e),
        ),
    ];
    assert_eq!(events, init);
    let minted = f.deposit(seed * 10);
    assert_eq!(minted, seed * 10 * SHARE_MULTIPLIER);
    e.mock_all_auths();
    assert_eq!(c.redeem(&minted, &f.user, &f.user, &f.user), seed * 10);
    assert_eq!(c.total_supply(), shares);
}

#[test]
fn management_collection_frequency_has_the_documented_prorated_bound() {
    let yearly = Fixture::new(false, false);
    let daily = Fixture::new(false, false);
    yearly.advance(YEAR, 1);
    yearly.auth(&yearly.executor, "collect_fees", ().into_val(&yearly.e));
    yearly.client().collect_fees();
    for _ in 0..365 {
        daily.advance(YEAR / 365, 1);
        daily.auth(&daily.executor, "collect_fees", ().into_val(&daily.e));
        daily.client().collect_fees();
    }
    let y =
        yearly.client().balance(&yearly.recipient) as f64 / yearly.client().total_supply() as f64;
    let d = daily.client().balance(&daily.recipient) as f64 / daily.client().total_supply() as f64;
    assert!((y - 0.01).abs() < 1e-12);
    assert!((d - (1. - (1_f64 - 0.01 / 365.).powi(365))).abs() < 1e-12);
    assert!(y - d < 0.00005); // under 0.5 basis points of unchanged NAV per year
}

#[test]
fn ttl_extension_and_restored_snapshot_preserve_supply_nonce_mark_and_pending_change() {
    use crate::storage::{Key, TTL_EXTEND};
    use soroban_sdk::testutils::{storage::Instance, storage::Persistent};
    let f = Fixture::new(false, false);
    let e = &f.e;
    let c = f.client();
    f.deposit(SEED_ASSETS);
    let p = f.plan(
        vec![e, Action::Swap(f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 40))],
        0,
    );
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    c.execute(&p);
    e.mock_all_auths();
    c.approve(&f.user, &f.executor, &123, &999999);
    c.announce(&Change::Resume);
    c.extend_ttl(&vec![e, f.user.clone()], &vec![e, f.executor.clone()]);
    e.as_contract(&f.vault, || {
        assert!(e.storage().instance().get_ttl() >= TTL_EXTEND - 1);
        assert!(
            e.storage()
                .persistent()
                .get_ttl(&Key::Balance(f.user.clone()))
                >= TTL_EXTEND - 1
        );
    });
    let state = c.state();
    let snapshot = e.to_ledger_snapshot();
    let mut restored = snapshot.clone();
    restored.sequence_number += 4_000_000;
    // Model restoration by retaining archived entry payloads and renewing their TTL only.
    for (_, (_, ttl)) in restored.ledger_entries.iter_mut() {
        if ttl.is_some() {
            *ttl = Some(restored.sequence_number + TTL_EXTEND);
        }
    }
    for ((key, (data, _)), (new_key, (new_data, _))) in snapshot
        .ledger_entries
        .iter()
        .zip(restored.ledger_entries.iter())
    {
        assert_eq!(key, new_key);
        assert_eq!(data, new_data);
    }
    let r = soroban_sdk::Env::from_ledger_snapshot(restored);
    use std::string::ToString;
    let vault = soroban_sdk::Address::from_str(&r, &f.vault.to_string().to_string());
    let user = soroban_sdk::Address::from_str(&r, &f.user.to_string().to_string());
    let executor = soroban_sdk::Address::from_str(&r, &f.executor.to_string().to_string());
    r.as_contract(&vault, || {
        assert_eq!(crate::storage::state(&r), state);
        assert!(crate::storage::balance(&r, &user) > 0);
        assert_eq!(crate::storage::allowance(&r, &user, &executor), 0); // original expiry is preserved
        assert!(r.storage().instance().has(&Key::Pending));
        assert!(r.storage().instance().has(&Key::Target));
    });
}

#[test]
fn reward_claim_measures_custody_and_rejects_false_report_atomically() {
    let f = Fixture::new(true, false);
    let e = &f.e;
    let c = f.client();
    e.as_contract(&f.vault, || {
        let mut config = crate::storage::config(e);
        let i = config
            .assets
            .iter()
            .position(|a| a.address == f.risk)
            .unwrap() as u32;
        let mut asset = config.assets.get(i).unwrap();
        asset.kind = AssetKind::Reward;
        config.assets.set(i, asset);
        e.storage()
            .instance()
            .set(&crate::storage::Key::Config, &config);
    });
    e.as_contract(&f.pool, || {
        e.storage()
            .instance()
            .set(&symbol_short!("claim"), &123i128);
        e.storage()
            .instance()
            .set(&symbol_short!("reward"), &f.risk);
        e.storage()
            .instance()
            .set(&symbol_short!("badclaim"), &1i128);
    });
    f.auth(&f.executor, "claim_rewards", ().into_val(e));
    assert_eq!(c.try_claim_rewards(), Err(Ok(Error::Rewards.into())));
    assert_eq!(TokenClient::new(e, &f.risk).balance(&f.vault), 0);
    e.as_contract(&f.pool, || {
        e.storage()
            .instance()
            .set(&symbol_short!("badclaim"), &0i128)
    });
    f.auth(&f.executor, "claim_rewards", ().into_val(e));
    assert_eq!(c.claim_rewards(), 123);
    assert_eq!(
        e.auths(),
        f.authorized(&f.executor, "claim_rewards", ().into_val(e))
    );
    assert_eq!(c.total_assets(), SEED_ASSETS + 123);
    f.auth(&f.executor, "claim_rewards", ().into_val(e));
    assert_eq!(c.claim_rewards(), 0);
    assert_eq!(c.total_assets(), SEED_ASSETS + 123);
}

#[test]
fn unwind_can_reduce_an_overweight_position_in_bounded_steps() {
    let f = Fixture::new(false, false);
    f.donate(&f.risk, SEED_ASSETS * 2);
    let amount = SEED_ASSETS * 3 / 5;
    let actions = vec![&f.e, Action::Swap(f.swap(&f.risk, &f.usdc, amount))];
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), 0u64, u64::MAX).into_val(&f.e),
    );
    f.client().unwind(&actions, &0, &u64::MAX);
    assert_eq!(f.client().total_assets(), SEED_ASSETS * 3);
    assert_eq!(
        TokenClient::new(&f.e, &f.risk).balance(&f.vault),
        SEED_ASSETS * 14 / 10
    );
    assert_eq!(f.client().state().nonce, 1);
}

#[test]
fn cash_flows_adjust_budget_capital_without_resetting_consumed_turnover() {
    let f = Fixture::new(false, false);
    let shares = f.deposit(SEED_ASSETS);
    let c = f.client();
    assert_eq!(c.state().window_equity, SEED_ASSETS * 2);
    f.donate(&f.risk, SEED_ASSETS / 10);
    let actions = vec![
        &f.e,
        Action::Swap(f.swap(&f.risk, &f.usdc, SEED_ASSETS / 10)),
    ];
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), 0u64, u64::MAX).into_val(&f.e),
    );
    c.unwind(&actions, &0, &u64::MAX);
    let before = c.state();
    f.e.mock_all_auths();
    let out = c.redeem(&(shares / 2), &f.user, &f.user, &f.user);
    assert_eq!(c.state().window_equity, before.window_equity - out);
    assert_eq!(c.state().turnover, before.turnover);
    assert_eq!(c.state().nonce, before.nonce);
}

#[test]
fn multihop_split_routes_reject_intermediate_inflows_and_preserve_existing_holdings() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    f.donate(&f.risk, 100);
    let amount = SEED_ASSETS / 40;
    let mut swap = f.swap(&f.usdc, &f.xlm, amount);
    swap.routes = vec![
        e,
        f.route(amount / 2, &[&f.usdc, &f.risk, &f.xlm]),
        f.route(amount / 2, &[&f.usdc, &f.xlm]),
    ];
    let p = f.plan(vec![e, Action::Swap(swap)], 0);
    // The vault authorizes no intermediate transfer, so any intermediate change is a failure.
    e.as_contract(&f.router, || {
        e.storage()
            .instance()
            .set(&symbol_short!("inflow"), &f.risk)
    });
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    assert_eq!(f.client().try_execute(&p), Err(Ok(Error::Slippage.into())));
    assert_eq!(TokenClient::new(e, &f.risk).balance(&f.vault), 100);
    e.as_contract(&f.router, || {
        e.storage().instance().remove(&symbol_short!("inflow"))
    });
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    f.client().execute(&p);
    assert_eq!(TokenClient::new(e, &f.risk).balance(&f.vault), 100);
    assert_eq!(TokenClient::new(e, &f.xlm).balance(&f.vault), amount);
}

#[test]
fn extreme_inputs_and_fee_intermediates_fail_atomically_instead_of_wrapping() {
    let f = Fixture::new(false, false);
    let c = f.client();
    f.e.mock_all_auths();
    let before = c.state();
    assert_eq!(
        c.try_deposit(&i128::MAX, &f.user, &f.user, &f.user),
        Err(Ok(Error::Invalid.into()))
    );
    assert_eq!(before, c.state());
    f.donate(&f.usdc, 1_000_000_000_000_000_000_000);
    let cash = c.liquid_assets();
    f.auth(&f.executor, "collect_fees", ().into_val(&f.e));
    assert_eq!(c.try_collect_fees(), Err(Ok(Error::Overflow.into())));
    assert_eq!(before, c.state());
    assert_eq!(cash, c.liquid_assets());
}

#[test]
fn recovery_rejects_excess_debt_purchases_and_unrepaid_tokens_while_paused() {
    for case in 0..5 {
        let f = Fixture::new(true, true);
        let e = &f.e;
        let c = f.client();
        let amount = SEED_ASSETS / 20;
        f.positions(0, amount * 3, if case == 0 { 1 } else { amount });
        f.donate(&f.reserve, amount * 2);
        if case == 2 {
            f.donate(&f.xlm, amount / 2);
        }
        f.auth(&f.guardian, "pause", ().into_val(e));
        c.pause();
        e.mock_auths(&[]);
        let state = c.state();
        let holdings = c.holdings();
        // Increased cash must not disguise oversized or unconsumed purchases,
        // including cases where repayment tokens are already held.
        let mut actions = vec![
            e,
            Action::Swap(f.swap(&f.reserve, &f.usdc, amount * 2)),
            Action::Swap(f.swap(&f.usdc, &f.xlm, amount)),
        ];
        if case == 3 {
            actions.push_back(Action::Repay(f.xlm.clone(), amount / 2));
        }
        if case == 4 {
            e.as_contract(&f.router, || {
                e.storage()
                    .instance()
                    .set(&symbol_short!("output"), &(amount * 2));
            });
        }
        f.auth(
            &f.executor,
            "unwind",
            (actions.clone(), 0u64, u64::MAX).into_val(e),
        );
        assert_eq!(
            c.try_unwind(&actions, &0, &u64::MAX),
            Err(Ok(Error::Limit.into()))
        );
        assert_eq!(c.state(), state);
        assert_eq!(c.holdings(), holdings);
    }
}

#[test]
fn recovery_consumes_only_the_missing_repayment_assets() {
    let f = Fixture::new(true, true);
    let e = &f.e;
    let c = f.client();
    let amount = SEED_ASSETS / 20;
    f.positions(0, amount * 3, amount);
    f.donate(&f.xlm, amount / 2);
    let actions = vec![
        e,
        Action::Swap(f.swap(&f.usdc, &f.xlm, amount / 2)),
        Action::Repay(f.xlm.clone(), amount),
    ];
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), 0u64, u64::MAX).into_val(e),
    );
    c.unwind(&actions, &0, &u64::MAX);
    let xlm = c.holdings().iter().find(|h| h.asset == f.xlm).unwrap();
    assert_eq!((xlm.spot, xlm.debt), (0, 0));
}

#[test]
fn recovery_allows_partial_deleveraging_while_limits_remain_breached() {
    let f = Fixture::new(true, true);
    let e = &f.e;
    let c = f.client();
    f.positions(0, SEED_ASSETS, SEED_ASSETS);
    f.auth(&f.guardian, "pause", ().into_val(e));
    c.pause();
    e.mock_auths(&[]);
    let equity = c.total_assets();
    let actions = vec![
        e,
        Action::Swap(f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 10)),
        Action::Repay(f.xlm.clone(), SEED_ASSETS / 10),
    ];
    for nonce in 0..2u64 {
        f.auth(
            &f.executor,
            "unwind",
            (actions.clone(), nonce, u64::MAX).into_val(e),
        );
        c.unwind(&actions, &nonce, &u64::MAX);
    }
    assert_eq!(c.total_assets(), equity);
    let debt = c.holdings().iter().find(|h| h.asset == f.xlm).unwrap().debt;
    assert_eq!(debt, SEED_ASSETS * 8 / 10);
    assert!(debt > equity / 2);
    assert_eq!(c.state().nonce, 2);
}

#[test]
fn recovery_rejects_deleveraging_that_worsens_pool_health() {
    let f = Fixture::new(true, true);
    let e = &f.e;
    let c = f.client();
    // Health 1.152, then 1.138 after the legs: above the pool's own floor of 1.00001, below `min_health_bps`.
    f.positions(0, SEED_ASSETS * 9 / 5, SEED_ASSETS);
    let before = c.holdings();
    let state = c.state();
    let actions = vec![
        e,
        Action::Swap(f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 10)),
        Action::Repay(f.xlm.clone(), SEED_ASSETS / 10),
        Action::Release(f.usdc.clone(), SEED_ASSETS / 5),
    ];
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), 0u64, u64::MAX).into_val(e),
    );
    assert_eq!(
        c.try_unwind(&actions, &0, &u64::MAX),
        Err(Ok(Error::Limit.into()))
    );
    assert_eq!(c.holdings(), before);
    assert_eq!(c.state(), state);
}

#[test]
fn reward_assets_cannot_be_bought_but_can_be_realized() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let c = f.client();
    e.as_contract(&f.vault, || {
        let mut config = crate::storage::config(e);
        let i = config
            .assets
            .iter()
            .position(|a| a.address == f.risk)
            .unwrap() as u32;
        let mut asset = config.assets.get(i).unwrap();
        asset.kind = AssetKind::Reward;
        config.assets.set(i, asset);
        e.storage()
            .instance()
            .set(&crate::storage::Key::Config, &config);
    });
    let amount = SEED_ASSETS / 5;
    let p = f.plan(
        vec![
            e,
            Action::Swap(f.swap(&f.usdc, &f.reserve, amount)),
            Action::Swap(f.swap(&f.usdc, &f.risk, amount)),
        ],
        0,
    );
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    let state = c.state();
    let before = c.holdings();
    assert_eq!(c.try_execute(&p), Err(Ok(Error::Invalid.into())));
    assert_eq!(c.state(), state);
    assert_eq!(c.holdings(), before);
    f.donate(&f.risk, amount);
    let actions = vec![e, Action::Swap(f.swap(&f.risk, &f.usdc, amount))];
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), 0u64, u64::MAX).into_val(e),
    );
    c.unwind(&actions, &0, &u64::MAX);
    assert_eq!(TokenClient::new(e, &f.risk).balance(&f.vault), 0);
}

#[test]
fn recovery_rejects_less_debt_when_losses_increase_leverage() {
    let f = Fixture::new(true, true);
    let e = &f.e;
    let c = f.client();
    f.positions(0, SEED_ASSETS, SEED_ASSETS);
    f.donate(&f.reserve, SEED_ASSETS / 10);
    f.donate(&f.xlm, SEED_ASSETS / 10000);
    e.as_contract(&f.router, || {
        e.storage()
            .instance()
            .set(&symbol_short!("output"), &(SEED_ASSETS * 99 / 1000));
    });
    let before = c.holdings();
    let actions = vec![
        e,
        Action::Swap(f.swap(&f.reserve, &f.usdc, SEED_ASSETS / 10)),
        Action::Repay(f.xlm.clone(), SEED_ASSETS / 10000),
    ];
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), 0u64, u64::MAX).into_val(e),
    );
    assert_eq!(
        c.try_unwind(&actions, &0, &u64::MAX),
        Err(Ok(Error::Limit.into()))
    );
    assert_eq!(c.holdings(), before);
    assert_eq!(c.state().nonce, 0);
}

#[test]
fn ordinary_execution_cannot_use_the_partial_deleveraging_exception() {
    let f = Fixture::new(true, true);
    let e = &f.e;
    let c = f.client();
    f.positions(0, SEED_ASSETS, SEED_ASSETS);
    let p = f.plan(
        vec![
            e,
            Action::Swap(f.swap(&f.usdc, &f.xlm, SEED_ASSETS / 10)),
            Action::Repay(f.xlm.clone(), SEED_ASSETS / 10),
        ],
        0,
    );
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    let before = c.holdings();
    assert_eq!(c.try_execute(&p), Err(Ok(Error::Limit.into())));
    assert_eq!(c.holdings(), before);
    assert_eq!(c.state().nonce, 0);
}

#[test]
fn golden_vault_and_share_token_events() {
    // Off-chain decoders rely on these exact topics and data.
    use crate::blend::{PoolClient, Positions};
    use soroban_sdk::{map, Address, Symbol, Val, Vec};
    let f = Fixture::new(true, false);
    let (e, c, v, user) = (&f.e, f.client(), &f.vault, &f.user);
    // Events are read before `expected` makes its own view calls.
    let check = |expected: &dyn Fn() -> std::vec::Vec<(Vec<Val>, Val)>| {
        let events = e.events().all().filter_by_contract(v);
        let mut all = Vec::new(e);
        for (topics, data) in expected() {
            all.push_back((v.clone(), topics, data));
        }
        assert_eq!(events, all);
    };
    let fees = |s: &State, start: u64| {
        (
            (symbol_short!("fees"), 1u32).into_val(e),
            (
                0i128,
                0i128,
                start,
                s.last_fee,
                s.high_water,
                c.config().fees,
            )
                .into_val(e),
        )
    };
    // The constructor's events, from a second vault with the same config.
    let config = c.config();
    e.mock_all_auths();
    let other = e.register(crate::Vault, (config.clone(), f.admin.clone()));
    let events = e.events().all().filter_by_contract(&other);
    e.mock_auths(&[]);
    let seed = SEED_ASSETS * SHARE_MULTIPLIER;
    let init: Vec<(Address, Vec<Val>, Val)> = vec![
        e,
        (
            other.clone(),
            (symbol_short!("mint"), &other, &other).into_val(e),
            seed.into_val(e),
        ),
        (
            other.clone(),
            (symbol_short!("init"), 2u32).into_val(e),
            (config, SEED_ASSETS, seed).into_val(e),
        ),
    ];
    assert_eq!(events, init);
    let t0 = c.state().last_fee;
    let shares = f.deposit(SEED_ASSETS);
    check(&|| {
        std::vec![
            fees(&c.state(), t0),
            (
                (symbol_short!("mint"), v, user).into_val(e),
                shares.into_val(e)
            ),
            (
                (symbol_short!("deposit"), user, user, user).into_val(e),
                map![
                    e,
                    (symbol_short!("assets"), SEED_ASSETS),
                    (symbol_short!("shares"), shares)
                ]
                .into_val(e),
            ),
        ]
    });
    e.mock_all_auths();
    c.approve(user, &f.admin, &shares, &200);
    let burned = c.withdraw(&100, &f.admin, user, &f.admin);
    check(&|| {
        std::vec![
            fees(&c.state(), t0),
            (
                (symbol_short!("burn"), user).into_val(e),
                burned.into_val(e)
            ),
            (
                (symbol_short!("withdraw"), &f.admin, &f.admin, user).into_val(e),
                map![
                    e,
                    (symbol_short!("assets"), 100i128),
                    (symbol_short!("shares"), burned)
                ]
                .into_val(e),
            ),
        ]
    });
    c.transfer(user, &f.admin, &7);
    check(&|| {
        std::vec![(
            (symbol_short!("transfer"), user, &f.admin).into_val(e),
            7i128.into_val(e),
        )]
    });
    c.approve(user, &f.executor, &9, &200);
    check(&|| {
        std::vec![(
            (Symbol::new(e, "approve"), user, &f.executor).into_val(e),
            (9i128, 200u32).into_val(e),
        )]
    });
    let amount = SEED_ASSETS * 95 / 1000;
    let t = f.target(1000);
    f.auth(&f.executor, "publish_target", (t.clone(),).into_val(e));
    let hash = c.publish_target(&t);
    check(&|| {
        std::vec![(
            (symbol_short!("target"), 2u32).into_val(e),
            (hash.clone(), t.clone()).into_val(e),
        )]
    });
    let p = Plan {
        target: hash,
        epoch: t.epoch,
        nonce: 0,
        version: 1,
        deadline: t.expiry,
        actions: vec![e, Action::Supply(f.usdc.clone(), amount)],
    };
    let empty = Positions {
        liabilities: map![e],
        collateral: map![e],
        supply: map![e],
    };
    let before = c.total_assets();
    f.auth(&f.executor, "execute", (p.clone(),).into_val(e));
    c.execute(&p);
    let supplied = || PoolClient::new(e, &f.pool).get_positions(v);
    check(&|| {
        std::vec![
            fees(&c.state(), t0),
            (
                (symbol_short!("position"), 1u32).into_val(e),
                (0u32, &f.usdc, amount, empty.clone(), supplied()).into_val(e),
            ),
            (
                (symbol_short!("plan"), 1u32).into_val(e),
                (
                    0u64,
                    p.target.clone(),
                    before,
                    c.total_assets(),
                    c.state().turnover
                )
                    .into_val(e),
            ),
        ]
    });
    let before = c.total_assets();
    let positions = supplied();
    let withdraw = vec![e, Action::Withdraw(f.usdc.clone(), amount)];
    f.auth(
        &f.executor,
        "unwind",
        (withdraw.clone(), 1u64, u64::MAX).into_val(e),
    );
    c.unwind(&withdraw, &1, &u64::MAX);
    check(&|| {
        std::vec![
            fees(&c.state(), t0),
            (
                (symbol_short!("position"), 1u32).into_val(e),
                (1u32, &f.usdc, amount, positions.clone(), empty.clone()).into_val(e),
            ),
            (
                (symbol_short!("unwind"), 1u32).into_val(e),
                (1u64, before, c.total_assets()).into_val(e),
            ),
        ]
    });
    e.mock_all_auths();
    c.pause();
    check(&|| std::vec![((symbol_short!("pause"), 1u32).into_val(e), true.into_val(e))]);
    let hash = c.announce(&Change::Resume);
    check(&|| {
        std::vec![(
            (symbol_short!("announce"), 1u32).into_val(e),
            c.pending_change().unwrap().into_val(e),
        )]
    });
    c.cancel(&hash);
    check(&|| {
        std::vec![(
            (symbol_short!("cancel"), 1u32).into_val(e),
            hash.clone().into_val(e),
        )]
    });
    let hash = c.announce(&Change::Resume);
    let pending = c.pending_change().unwrap();
    f.advance(0, ROLE_DELAY);
    c.apply_change(&hash);
    check(&|| {
        std::vec![(
            (symbol_short!("config"), 1u32).into_val(e),
            (2u32, pending.clone()).into_val(e),
        )]
    });
    f.donate(&f.xlm, SEED_ASSETS / 5);
    f.mark(&f.xlm, PRICE_SCALE, false);
    e.mock_all_auths();
    let minima = Vec::from_array(e, [0i128; 4]);
    let paid = c.redeem_in_kind(&7, &f.admin, &f.admin, &minima, &u64::MAX);
    check(&|| {
        let s = c.state();
        std::vec![
            fees(&s, t0),
            (
                (symbol_short!("burn"), &f.admin).into_val(e),
                7i128.into_val(e)
            ),
            (
                (symbol_short!("waiver"), 1u32).into_val(e),
                // The settled supply, before the burn.
                (&f.admin, 7i128, s.supply + 7, s.high_water).into_val(e),
            ),
            (
                (symbol_short!("basket"), 1u32).into_val(e),
                (&f.admin, &f.admin, 7i128, paid.clone()).into_val(e),
            ),
        ]
    });
    e.as_contract(v, || {
        let mut config = crate::storage::config(e);
        let i = config
            .assets
            .iter()
            .position(|a| a.address == f.risk)
            .unwrap() as u32;
        let mut asset = config.assets.get(i).unwrap();
        asset.kind = AssetKind::Reward;
        config.assets.set(i, asset);
        e.storage()
            .instance()
            .set(&crate::storage::Key::Config, &config);
    });
    e.as_contract(&f.pool, || {
        e.storage()
            .instance()
            .set(&symbol_short!("claim"), &123i128);
        e.storage()
            .instance()
            .set(&symbol_short!("reward"), &f.risk);
    });
    c.claim_rewards();
    check(&|| {
        std::vec![(
            (symbol_short!("rewards"), 1u32).into_val(e),
            (&f.risk, 123i128).into_val(e),
        )]
    });
}
