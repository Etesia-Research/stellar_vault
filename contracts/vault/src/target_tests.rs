extern crate std;
use crate::{
    execution::{desired, residual, yield_limit},
    storage::Key,
    testutils::{router_venue, Fixture},
    types::{AssetKind::*, *},
};
use serde_json::Value;
use soroban_sdk::{
    map, symbol_short,
    testutils::Address as _,
    vec,
    xdr::{Limits, ReadXdr, ScVal, ToXdr, WriteXdr},
    Address, BytesN, Env, IntoVal, Vec,
};

type Outcome = Result<(), soroban_sdk::Error>;

fn fixture() -> Value {
    serde_json::from_str(include_str!("../../../fixtures/d7-target-v2.json")).unwrap()
}
fn hex(bytes: &[u8]) -> std::string::String {
    bytes.iter().map(|b| std::format!("{b:02x}")).collect()
}
fn bytes32(e: &Env, v: &Value) -> BytesN<32> {
    let s = v.as_str().unwrap();
    BytesN::from_array(
        e,
        &core::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()),
    )
}
fn weights(e: &Env, v: &Value) -> Vec<i32> {
    Vec::from_iter(
        e,
        v.as_array()
            .unwrap()
            .iter()
            .map(|w| i32::try_from(w.as_i64().unwrap()).unwrap()),
    )
}
/// The crate's `Target` from a fixture vector's `target`.
fn target(e: &Env, t: &Value) -> Target {
    let address = |v: &Value| Address::from_str(e, v.as_str().unwrap());
    Target {
        network: bytes32(e, &t["network"]),
        vault: address(&t["vault"]),
        epoch: t["epoch"].as_u64().unwrap(),
        expiry: t["expiry"].as_u64().unwrap(),
        model: bytes32(e, &t["model"]),
        dataset: bytes32(e, &t["dataset"]),
        holdings: bytes32(e, &t["holdings"]),
        assets: Vec::from_iter(e, t["assets"].as_array().unwrap().iter().map(address)),
        weights: weights(e, &t["weights"]),
        yield_bps: u32::try_from(t["yield_bps"].as_u64().unwrap()).unwrap(),
        equity: t["equity"].as_i64().unwrap().into(),
        supply: t["supply"].as_i64().unwrap().into(),
    }
}
fn configure(f: &Fixture, change: impl FnOnce(&mut Config)) {
    f.e.as_contract(&f.vault, || {
        let mut c = crate::storage::config(&f.e);
        change(&mut c);
        f.e.storage().instance().set(&Key::Config, &c);
    });
}
/// Applies the `borrowing`, `max_debt_bps` and `pool_assets` of a fixture context, or of a rejection's override, to
/// the vault of `context()`, whose assets are the fixture context's in the same order.
fn apply(f: &Fixture, context: &Value) {
    let fixture = fixture();
    let assets = fixture["context"]["assets"].as_array().unwrap();
    configure(f, |c| {
        for (key, value) in context.as_object().unwrap() {
            match key.as_str() {
                "borrowing" => c.borrowing = value.as_bool().unwrap(),
                "max_debt_bps" => c.max_debt_bps = u32::try_from(value.as_u64().unwrap()).unwrap(),
                "pool_assets" => {
                    c.pool_assets = Vec::from_iter(
                        &f.e,
                        value.as_array().unwrap().iter().map(|a| {
                            let i = assets.iter().position(|x| x["address"] == *a).unwrap();
                            c.assets.get(i as u32).unwrap().address
                        }),
                    )
                }
                "assets" => (),
                other => panic!("unknown context key {other}"),
            }
        }
    });
}
/// A vault configured as the fixture's `context`: its four assets' kinds in address order are Risk, Settlement,
/// Reserve, Xlm; borrowing is on with `max_debt_bps` 3,000; the pool lists USDC and XLM.
fn context() -> Fixture {
    let fixture = fixture();
    let kinds: std::vec::Vec<AssetKind> = fixture["context"]["assets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| match a["kind"].as_str().unwrap() {
            "Risk" => Risk,
            "Settlement" => Settlement,
            "Reserve" => Reserve,
            "Xlm" => Xlm,
            other => panic!("unknown kind {other}"),
        })
        .collect();
    // The token addresses come from the test generator: skip addresses until they sort in the context's order.
    for skip in 0..1_000 {
        let e = Env::default();
        e.cost_estimate().budget().reset_unlimited();
        for _ in 0..skip {
            Address::generate(&e);
        }
        let f = Fixture::with_venue(e, true, true, router_venue);
        if f.client()
            .config()
            .assets
            .iter()
            .map(|a| a.kind)
            .eq(kinds.clone())
        {
            apply(&f, &fixture["context"]);
            return f;
        }
    }
    panic!("no fixture in the context's order");
}
/// The weights of `f`'s assets in configured order, by kind; a kind not named weighs 0.
fn by_kind(f: &Fixture, weights: &[(AssetKind, i32)]) -> Vec<i32> {
    Vec::from_iter(
        &f.e,
        f.client().config().assets.iter().map(|a| {
            weights
                .iter()
                .find(|(k, _)| *k == a.kind)
                .map_or(0, |(_, w)| *w)
        }),
    )
}
/// Publishes `weights` and `yield_bps` in a target bound to the vault as it is now, fees settled, at the next epoch.
fn publish(
    f: &Fixture,
    weights: Vec<i32>,
    yield_bps: u32,
) -> Result<BytesN<32>, soroban_sdk::Error> {
    f.auth(&f.executor, "collect_fees", ().into_val(&f.e));
    f.client().collect_fees();
    let mut t = f.target(0);
    t.epoch =
        f.e.as_contract(&f.vault, || {
            f.e.storage().instance().get::<_, Target>(&Key::Target)
        })
        .map_or(1, |old| old.epoch + 1);
    t.weights = weights;
    t.yield_bps = yield_bps;
    f.auth(&f.executor, "publish_target", (t.clone(),).into_val(&f.e));
    f.client()
        .try_publish_target(&t)
        .map(|hash| hash.unwrap())
        .map_err(|err| err.unwrap())
}
/// A plan of `actions` against a newly published target of `weights`, without yield supply.
fn plan(f: &Fixture, weights: &[(AssetKind, i32)], actions: Vec<Action>) -> Plan {
    let hash = publish(f, by_kind(f, weights), 0).unwrap();
    let (s, t) = (f.client().state(), f.client().target());
    Plan {
        target: hash,
        epoch: t.epoch,
        nonce: s.nonce,
        version: s.version,
        deadline: t.expiry,
        actions,
    }
}
fn execute(f: &Fixture, p: &Plan) -> Outcome {
    f.auth(&f.executor, "execute", (p.clone(),).into_val(&f.e));
    f.client()
        .try_execute(p)
        .map(|_| ())
        .map_err(|err| err.unwrap())
}
/// The flat target of `Fixture::target(0)`.
const FLAT: [(AssetKind, i32); 3] = [(Settlement, 250), (Xlm, 250), (Reserve, 9_500)];
/// Collateral, Borrow, Swap: a short of `borrowed` XLM against `collateral` USDC, its proceeds kept as USDC.
fn open(f: &Fixture, collateral: i128, borrowed: i128) -> Vec<Action> {
    vec![
        &f.e,
        Action::Collateral(f.usdc.clone(), collateral),
        Action::Borrow(f.xlm.clone(), borrowed),
        Action::Swap(f.swap(&f.xlm, &f.usdc, borrowed)),
    ]
}
/// The pool's health quotient for the vault: risk-weighted collateral × 10,000 / risk-weighted debt.
fn health(f: &Fixture) -> i128 {
    let (collateral, debt) = f.e.as_contract(&f.vault, || crate::blend::health(&f.e));
    collateral * BPS / debt
}

#[test]
fn the_fixture_vectors_encode_byte_for_byte_and_hash_as_the_vault_hashes_them() {
    let f = Fixture::new(false, false);
    let e = &f.e;
    let fixture = fixture();
    assert_eq!(fixture["tag"], "target_v2");
    let vectors = fixture["vectors"].as_array().unwrap();
    assert_eq!(vectors.len(), 7);
    for v in vectors {
        let t = target(e, &v["target"]);
        let bytes: std::vec::Vec<u8> = (symbol_short!("target_v2"), t.clone())
            .to_xdr(e)
            .iter()
            .collect();
        let golden = ScVal::from_xdr_base64(v["xdr"].as_str().unwrap(), Limits::none()).unwrap();
        assert_eq!(
            bytes,
            WriteXdr::to_xdr(&golden, Limits::none()).unwrap(),
            "{}",
            v["name"]
        );
        assert_eq!(bytes.len(), 728, "{}", v["name"]);
        assert_eq!(
            hex(&f.client().target_hash(&t).to_array()),
            v["sha256"].as_str().unwrap(),
            "{}",
            v["name"]
        );
    }
}

#[test]
fn the_fixture_vectors_publish_and_each_rejection_fails_with_target_for_its_rule() {
    let f = context();
    let e = &f.e;
    let fixture = fixture();
    let base = f.client().config();
    for v in fixture["vectors"].as_array().unwrap() {
        let t = &v["target"];
        let yield_bps = u32::try_from(t["yield_bps"].as_u64().unwrap()).unwrap();
        assert!(
            publish(&f, weights(e, &t["weights"]), yield_bps).is_ok(),
            "{}",
            v["name"]
        );
    }
    let rejections = fixture["rejections"].as_array().unwrap();
    assert_eq!(rejections.len(), 11);
    for r in rejections {
        configure(&f, |c| *c = base.clone());
        apply(&f, &r["context"]);
        let yield_bps = u32::try_from(r["yield_bps"].as_u64().unwrap()).unwrap();
        assert_eq!(
            publish(&f, weights(e, &r["weights"]), yield_bps),
            Err(Error::Target.into()),
            "{} breaks {}",
            r["name"],
            r["rule"]
        );
    }
}

#[test]
fn the_fixture_residual_yield_limit_and_desired_values_are_the_contracts() {
    let f = context();
    let e = &f.e;
    for v in fixture()["vectors"].as_array().unwrap() {
        let t = target(e, &v["target"]);
        let x = &v["expect"];
        e.as_contract(&f.vault, || {
            let assets = crate::storage::config(e).assets;
            assert_eq!(
                residual(&assets, &t),
                x["residual_bps"].as_i64().unwrap(),
                "{}",
                v["name"]
            );
            assert_eq!(
                yield_limit(e, &t, t.equity),
                i128::from(x["yield_limit"].as_i64().unwrap()),
                "{}",
                v["name"]
            );
            let expected = x["desired"].as_array().unwrap();
            assert_eq!(expected.len(), 4);
            for (i, d) in expected.iter().enumerate() {
                assert_eq!(
                    desired(e, t.equity, t.weights.get(i as u32).unwrap()),
                    i128::from(d.as_i64().unwrap()),
                    "{} asset {i}",
                    v["name"]
                );
            }
        });
    }
}

#[test]
fn a_reward_weight_other_than_zero_is_refused() {
    let f = Fixture::new(false, false);
    configure(&f, |c| {
        let i = c.assets.iter().position(|a| a.kind == Risk).unwrap() as u32;
        let mut a = c.assets.get(i).unwrap();
        a.kind = Reward;
        c.assets.set(i, a);
    });
    let refused: Outcome = Err(Error::Target.into());
    for (w, expected) in [(1, refused), (-1, refused), (0, Ok(()))] {
        let weights = by_kind(
            &f,
            &[
                (Reward, w),
                (Settlement, 250),
                (Xlm, 250),
                (Reserve, 9_500 - w),
            ],
        );
        assert_eq!(publish(&f, weights, 0).map(|_| ()), expected, "{w}");
    }
}

#[test]
fn only_xlm_can_be_short_and_each_weight_bound_holds_at_its_edge() {
    let refused: Outcome = Err(Error::Target.into());
    // Borrowing on with `max_debt_bps` 5,000: XLM may go down to 250 − 5,000.
    let f = Fixture::new(true, true);
    for (name, weights, yield_bps, expected) in [
        (
            "short risk",
            &[(Risk, -1), (Settlement, 250), (Xlm, 250), (Reserve, 9_501)][..],
            0,
            refused,
        ),
        (
            "short reserve",
            &[(Settlement, 9_751), (Xlm, 250), (Reserve, -1)],
            0,
            refused,
        ),
        (
            "short usdc",
            &[(Settlement, -1), (Xlm, 250), (Reserve, 9_751)],
            0,
            refused,
        ),
        (
            "usdc below its floor",
            &[(Settlement, 249), (Xlm, 250), (Reserve, 9_501)],
            0,
            refused,
        ),
        (
            "xlm below the debt bound",
            &[(Settlement, 250), (Xlm, -4_751), (Reserve, 14_501)],
            0,
            refused,
        ),
        // Every rule holds, and the reserve weight is above 10,000.
        (
            "xlm at the debt bound",
            &[(Settlement, 250), (Xlm, -4_750), (Reserve, 14_500)],
            0,
            Ok(()),
        ),
        (
            "xlm above its cap",
            &[(Settlement, 250), (Xlm, 4_001), (Reserve, 5_749)],
            0,
            refused,
        ),
        (
            "xlm at its cap",
            &[(Settlement, 250), (Xlm, 4_000), (Reserve, 5_750)],
            0,
            Ok(()),
        ),
        (
            "risk above its cap",
            &[
                (Risk, 4_001),
                (Settlement, 250),
                (Xlm, 250),
                (Reserve, 5_499),
            ],
            0,
            refused,
        ),
        (
            "risk at its cap",
            &[
                (Risk, 4_000),
                (Settlement, 250),
                (Xlm, 250),
                (Reserve, 5_500),
            ],
            0,
            Ok(()),
        ),
        (
            "sum below 10,000",
            &[(Settlement, 250), (Xlm, 250), (Reserve, 9_499)],
            0,
            refused,
        ),
        (
            "sum above 10,000",
            &[(Settlement, 250), (Xlm, 250), (Reserve, 9_501)],
            0,
            refused,
        ),
        // A sum far beyond 32 bits is a breach of the sum rule, not an overflow.
        (
            "sum beyond i32",
            &[(Settlement, i32::MAX), (Xlm, 250), (Reserve, i32::MAX)],
            0,
            refused,
        ),
        // The yield share of the residual, 9,500 × 999 / 10,000 = 949.05, rounds down to 949.
        (
            "usdc below its yield share",
            &[(Settlement, 1_198), (Xlm, 250), (Reserve, 8_552)],
            999,
            refused,
        ),
        (
            "usdc at its yield share",
            &[(Settlement, 1_199), (Xlm, 250), (Reserve, 8_551)],
            999,
            Ok(()),
        ),
        (
            "usdc above its yield share",
            &[(Settlement, 1_700), (Xlm, 250), (Reserve, 8_050)],
            999,
            Ok(()),
        ),
    ] {
        assert_eq!(
            publish(&f, by_kind(&f, weights), yield_bps).map(|_| ()),
            expected,
            "{name}"
        );
    }
    // Borrowing off: XLM may not go below its 250 bps buffer.
    let f = Fixture::new(false, false);
    for (name, xlm, expected) in [
        ("short xlm", -1, refused),
        ("xlm below its buffer", 249, refused),
        ("xlm at its buffer", 250, Ok(())),
    ] {
        let weights = by_kind(&f, &[(Settlement, 250), (Xlm, xlm), (Reserve, 9_750 - xlm)]);
        assert_eq!(publish(&f, weights, 0).map(|_| ()), expected, "{name}");
    }
}

#[test]
fn a_short_opens_with_collateral_borrow_swap_and_closes_with_swap_repay_release() {
    let f = Fixture::new(true, true);
    let (e, c) = (&f.e, f.client());
    let (collateral, borrowed) = (SEED_ASSETS * 15 / 100, SEED_ASSETS / 20);
    // A 5% net short in XLM: the target's desired XLM value is −5% of equity. The Collateral leg runs before
    // there is debt; the checks run on the state the plan leaves.
    let p = plan(
        &f,
        &[(Settlement, 10_500), (Xlm, -500)],
        open(&f, collateral, borrowed),
    );
    assert_eq!(execute(&f, &p), Ok(()));
    let xlm = c.holdings().iter().find(|h| h.asset == f.xlm).unwrap();
    let usdc = c.holdings().iter().find(|h| h.asset == f.usdc).unwrap();
    assert_eq!((xlm.spot, xlm.debt), (0, borrowed));
    assert_eq!(
        (usdc.spot, usdc.collateral),
        (SEED_ASSETS - collateral + borrowed, collateral)
    );
    assert_eq!(c.total_assets(), SEED_ASSETS);
    f.advance(0, 1);
    let p = plan(
        &f,
        &[(Settlement, 10_000)],
        vec![
            e,
            Action::Swap(f.swap(&f.usdc, &f.xlm, borrowed)),
            Action::Repay(f.xlm.clone(), borrowed),
            Action::Release(f.usdc.clone(), collateral),
        ],
    );
    assert_eq!(execute(&f, &p), Ok(()));
    assert!(c
        .holdings()
        .iter()
        .all(|h| h.debt == 0 && h.collateral == 0));
    assert_eq!(c.total_assets(), SEED_ASSETS);
}

#[test]
fn a_plan_that_posts_collateral_must_leave_health_at_most_the_ceiling() {
    // Here health is 6,400 × collateral / debt: collateral and liability factors of 0.8, marks of one.
    let collateral = SEED_ASSETS * 15 / 100;
    for (borrowed, expected) in [
        (SEED_ASSETS * 32 / 1000, Outcome::Ok(())),
        (SEED_ASSETS * 31 / 1000, Err(Error::Limit.into())),
    ] {
        let f = Fixture::new(true, true);
        let w = i32::try_from(borrowed * 10_000 / SEED_ASSETS).unwrap();
        let p = plan(
            &f,
            &[(Settlement, 10_000 + w), (Xlm, -w)],
            open(&f, collateral, borrowed),
        );
        assert_eq!(execute(&f, &p), expected);
        if expected.is_ok() {
            assert_eq!(health(&f), i128::from(f.client().config().max_health_bps));
        }
    }
}

#[test]
fn a_plan_that_posts_collateral_must_leave_debt() {
    let f = Fixture::new(true, true);
    // The swap lowers the distance; the collateral is left without debt.
    let p = plan(
        &f,
        &FLAT,
        vec![
            &f.e,
            Action::Collateral(f.usdc.clone(), SEED_ASSETS / 10),
            Action::Swap(f.swap(&f.usdc, &f.reserve, SEED_ASSETS / 10)),
        ],
    );
    assert_eq!(execute(&f, &p), Err(Error::Limit.into()));
}

#[test]
fn collateral_left_without_debt_or_above_the_ceiling_by_a_plan_without_collateral_is_not_refused() {
    // Swap and Repay close the debt and leave the collateral, for a later Release.
    let f = Fixture::new(true, true);
    let debt = SEED_ASSETS / 100;
    f.positions(0, SEED_ASSETS / 10, debt);
    let p = plan(
        &f,
        &FLAT,
        vec![
            &f.e,
            Action::Swap(f.swap(&f.usdc, &f.xlm, debt)),
            Action::Repay(f.xlm.clone(), debt),
        ],
    );
    assert_eq!(execute(&f, &p), Ok(()));
    let usdc = f
        .client()
        .holdings()
        .iter()
        .find(|h| h.asset == f.usdc)
        .unwrap();
    let xlm = f
        .client()
        .holdings()
        .iter()
        .find(|h| h.asset == f.xlm)
        .unwrap();
    assert_eq!((usdc.collateral, xlm.debt), (SEED_ASSETS / 10, 0));
    // Health far above the ceiling, left by a plan that posts no collateral.
    let f = Fixture::new(true, true);
    f.positions(0, SEED_ASSETS / 2, SEED_ASSETS / 100);
    assert!(health(&f) > i128::from(f.client().config().max_health_bps));
    let p = plan(
        &f,
        &FLAT,
        vec![
            &f.e,
            Action::Swap(f.swap(&f.usdc, &f.reserve, SEED_ASSETS / 10)),
        ],
    );
    assert_eq!(execute(&f, &p), Ok(()));
}

#[test]
fn with_borrowing_on_risk_and_xlm_are_each_capped_at_40_percent_of_equity_gross() {
    for kind in [Risk, Xlm] {
        // Equity of 1.5 × SEED_ASSETS after the donation: the cap is 0.6 × SEED_ASSETS.
        for (bought, expected) in [
            (SEED_ASSETS / 10, Outcome::Ok(())),
            (SEED_ASSETS * 15 / 100, Err(Error::Limit.into())),
        ] {
            let f = Fixture::new(true, true);
            let asset = if kind == Risk { &f.risk } else { &f.xlm };
            f.donate(asset, SEED_ASSETS / 2);
            let reserve = if kind == Risk { 5_500 } else { 5_750 };
            let p = plan(
                &f,
                &[
                    (kind.clone(), 4_000),
                    (Settlement, 250),
                    (Xlm, 250),
                    (Reserve, reserve),
                ],
                vec![&f.e, Action::Swap(f.swap(&f.usdc, asset, bought))],
            );
            assert_eq!(execute(&f, &p), expected, "{kind:?} {bought}");
        }
    }
}

#[test]
fn collateral_names_usdc_and_borrow_names_xlm_and_release_and_repay_reduce_any_pool_position() {
    let f = Fixture::new(true, true);
    let (e, c) = (&f.e, f.client());
    // Every pool asset is posted and owed, so each opening leg below fails on the asset it names only.
    let (posted, owed) = (SEED_ASSETS / 10, SEED_ASSETS / 100);
    e.as_contract(&f.pool, || {
        let p = crate::blend::Positions {
            supply: map![e],
            collateral: map![e, (0, posted), (1, posted), (2, posted)],
            liabilities: map![e, (0, owed), (1, owed), (2, owed)],
        };
        e.storage().persistent().set(&f.vault, &p);
    });
    let n = SEED_ASSETS / 1000;
    // The releases leave every net value as it was: the swap toward the target lowers the distance.
    let base = plan(
        &f,
        &FLAT,
        vec![
            e,
            Action::Release(f.xlm.clone(), n),
            Action::Release(f.risk.clone(), n),
            Action::Swap(f.swap(&f.usdc, &f.reserve, SEED_ASSETS / 10)),
        ],
    );
    for (name, action) in [
        ("collateral xlm", Action::Collateral(f.xlm.clone(), n)),
        ("collateral risk", Action::Collateral(f.risk.clone(), n)),
        ("borrow usdc", Action::Borrow(f.usdc.clone(), n)),
        ("borrow risk", Action::Borrow(f.risk.clone(), n)),
    ] {
        let p = Plan {
            actions: vec![e, action],
            ..base.clone()
        };
        assert_eq!(execute(&f, &p), Err(Error::Invalid.into()), "{name}");
    }
    let held = |asset: &Address| c.holdings().iter().find(|h| h.asset == *asset).unwrap();
    for asset in [&f.xlm, &f.risk] {
        assert_eq!(held(asset).collateral, posted);
    }
    assert_eq!(execute(&f, &base), Ok(()));
    for asset in [&f.xlm, &f.risk] {
        assert_eq!(held(asset).collateral, posted - n);
    }
    f.donate(&f.risk, n);
    for asset in [&f.usdc, &f.risk] {
        assert_eq!(held(asset).debt, owed);
        f.auth(&f.executor, "repay", (asset.clone(), n).into_val(e));
        assert_eq!(c.try_repay(asset, &n), Ok(Ok(())));
        assert_eq!(held(asset).debt, owed - n);
    }
}

#[test]
fn without_an_xlm_asset_risk_weights_above_9_500_give_a_zero_yield_limit_that_refuses_supply() {
    let f = Fixture::new(true, false);
    let e = &f.e;
    // XLM and the reserve asset become Risk: no Xlm asset, three Risk assets and no Reserve. The oracle fixture marks
    // every asset at one whatever its kind.
    configure(&f, |c| {
        c.assets = Vec::from_iter(
            e,
            c.assets.iter().map(|mut a| {
                if a.kind != Settlement {
                    a.kind = Risk;
                }
                a
            }),
        );
    });
    // Each Risk weight is 3,250, under its 4,000 cap, so the Risk weights sum to 9,750.
    let hash = publish(&f, by_kind(&f, &[(Settlement, 250), (Risk, 3_250)]), 1_000).unwrap();
    let (s, t) = (f.client().state(), f.client().target());
    e.as_contract(&f.vault, || {
        assert_eq!(residual(&crate::storage::config(e).assets, &t), 0);
        assert_eq!(yield_limit(e, &t, t.equity), 0);
    });
    let swap = Plan {
        target: hash,
        epoch: t.epoch,
        nonce: s.nonce,
        version: s.version,
        deadline: t.expiry,
        actions: vec![e, Action::Swap(f.swap(&f.usdc, &f.risk, SEED_ASSETS / 10))],
    };
    // The swap lowers the distance by more than the supply raises it, so the supply is refused by the yield cap of
    // zero and not by the distance rule; the same swap alone passes.
    let supply = Plan {
        actions: vec![
            e,
            Action::Swap(f.swap(&f.usdc, &f.risk, SEED_ASSETS / 10)),
            Action::Supply(f.usdc.clone(), SEED_ASSETS / 100),
        ],
        ..swap.clone()
    };
    assert_eq!(execute(&f, &supply), Err(Error::Limit.into()));
    assert_eq!(execute(&f, &swap), Ok(()));
}

#[test]
fn while_paused_unwind_releases_collateral_in_another_pool_asset_only_with_a_swap_of_it_to_usdc() {
    let f = Fixture::new(true, true);
    let (e, c) = (&f.e, f.client());
    // Collateral in the risk asset (pool index 2), as schema 1 accepted, and no debt.
    e.as_contract(&f.pool, || {
        let p = crate::blend::Positions {
            supply: map![e],
            collateral: map![e, (2, SEED_ASSETS / 10)],
            liabilities: map![e],
        };
        e.storage().persistent().set(&f.vault, &p);
    });
    f.auth(&f.guardian, "pause", ().into_val(e));
    c.pause();
    let held = || c.holdings().iter().find(|h| h.asset == f.risk).unwrap();
    let (risk, cash) = (held(), c.liquid_assets());
    let n = SEED_ASSETS / 1000;
    // A release alone reduces no debt or supply and raises no spot USDC.
    let release = vec![e, Action::Release(f.risk.clone(), n)];
    f.auth(
        &f.executor,
        "unwind",
        (release.clone(), 0u64, u64::MAX).into_val(e),
    );
    assert_eq!(
        c.try_unwind(&release, &0, &u64::MAX),
        Err(Ok(Error::Limit.into()))
    );
    let actions = vec![
        e,
        Action::Release(f.risk.clone(), n),
        Action::Swap(f.swap(&f.risk, &f.usdc, n)),
    ];
    f.auth(
        &f.executor,
        "unwind",
        (actions.clone(), 0u64, u64::MAX).into_val(e),
    );
    assert_eq!(c.try_unwind(&actions, &0, &u64::MAX), Ok(Ok(())));
    let after = held();
    assert_eq!(
        (after.collateral, after.spot),
        (risk.collateral - n, risk.spot)
    );
    // The router fixture pays out what it takes in.
    assert_eq!(c.liquid_assets(), cash + n);
    assert!(c.state().paused);
}
