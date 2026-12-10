extern crate std;
use super::*;
use etesia_vault::testutils::{invoked, refused, wasm_functions, wasm_imports};
use soroban_sdk::{
    contract, contractimpl, symbol_short,
    testutils::{
        storage::Instance, Address as _, AuthorizedFunction, AuthorizedInvocation, Events, Ledger,
        MockAuth, MockAuthInvoke,
    },
    vec, Executable, IntoVal, Map, Symbol, TryFromVal, Val,
};

#[contract]
struct FeedFixture;
#[contractimpl]
impl FeedFixture {
    pub fn base(e: Env) -> FeedAsset {
        e.storage().instance().get(&symbol_short!("base")).unwrap()
    }
    pub fn decimals(e: Env) -> u32 {
        e.storage()
            .instance()
            .get(&symbol_short!("decimals"))
            .unwrap_or(14)
    }
    pub fn resolution(e: Env) -> u32 {
        e.storage()
            .instance()
            .get(&symbol_short!("res"))
            .unwrap_or(300)
    }
    pub fn lastprice(e: Env, asset: FeedAsset) -> Option<PriceData> {
        e.storage().instance().get(&asset)
    }
}
const PRICING_WASM: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/etesia_pricing.wasm");
const PRICING_WASM_2: &[u8] =
    include_bytes!("../../../target/upgrade/pricing-2/etesia_pricing.wasm");

struct Fixture {
    e: Env,
    provider: Address,
    authority: Address,
    c: Config,
}
impl Fixture {
    fn new(conversion: bool) -> Self {
        Self::build(conversion, None)
    }
    /// The direct-feed fixture of `new` around a provider registered from a WASM build.
    fn from_wasm(wasm: &[u8]) -> Self {
        Self::build(false, Some(wasm))
    }
    fn build(conversion: bool, wasm: Option<&[u8]>) -> Self {
        let e = Env::default();
        e.cost_estimate().budget().reset_unlimited();
        e.ledger().with_mut(|l| {
            l.timestamp = 1000;
            l.sequence_number = 100;
            l.max_entry_ttl = 3_110_400;
        });
        let admin = Address::generate(&e);
        let usdc = e
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        let asset = e.register_stellar_asset_contract_v2(admin).address();
        let feed = e.register(FeedFixture, ());
        let base = if conversion {
            FeedAsset::Other(symbol_short!("USD"))
        } else {
            FeedAsset::Stellar(usdc.clone())
        };
        e.as_contract(&feed, || {
            e.storage().instance().set(&symbol_short!("base"), &base)
        });
        let numerator = Feed {
            contract: feed.clone(),
            asset: FeedAsset::Stellar(asset.clone()),
            base: base.clone(),
            decimals: 14,
            resolution: 300,
            max_age: 300,
        };
        let denominator = conversion.then(|| Feed {
            contract: feed,
            asset: FeedAsset::Stellar(usdc.clone()),
            base,
            decimals: 14,
            resolution: 300,
            max_age: 300,
        });
        let c = Config {
            usdc,
            sources: vec![
                &e,
                Source {
                    asset,
                    numerator,
                    denominator: Vec::from_slice(&e, denominator.as_slice()),
                },
            ],
        };
        let authority = Address::generate(&e);
        let provider = match wasm {
            Some(w) => e.register(w, (c.clone(), authority.clone())),
            None => e.register(Pricing, (c.clone(), authority.clone())),
        };
        let f = Self {
            e,
            provider,
            authority,
            c,
        };
        f.price(100 * SCALE, 1000);
        if let Some(d) = f.s().denominator.first() {
            f.write_feed(&d, SCALE * 100, 1000);
        }
        f
    }
    fn client(&self) -> PricingClient<'_> {
        PricingClient::new(&self.e, &self.provider)
    }
    fn s(&self) -> Source {
        self.c.sources.get(0).unwrap()
    }
    fn asset(&self) -> Address {
        self.s().asset
    }
    fn write_feed(&self, f: &Feed, price: i128, timestamp: u64) {
        self.e.as_contract(&f.contract, || {
            self.e
                .storage()
                .instance()
                .set(&f.asset, &PriceData { price, timestamp })
        });
    }
    fn price(&self, price: i128, timestamp: u64) {
        self.write_feed(&self.s().numerator, price * 100, timestamp);
    }
    fn advance(&self, seconds: u64) {
        self.e.ledger().with_mut(|l| {
            l.timestamp += seconds;
            l.sequence_number += 1;
        });
    }
    fn error(&self, err: Error) {
        let d = self.client().diagnose(&self.asset());
        assert_eq!(d.error, err as u32);
        assert_eq!(
            d.mark,
            Mark {
                price: 0,
                timestamp: 0
            }
        );
        assert!(self.client().try_mark(&self.asset()).is_err());
    }
}

#[test]
fn direct_mark_is_the_reflector_price() {
    let f = Fixture::new(false);
    let d = f.client().diagnose(&f.asset());
    assert_eq!((d.error, d.numerator.len(), d.denominator.len()), (0, 1, 0));
    assert_eq!(
        f.client().mark(&f.asset()),
        Mark {
            price: 100 * SCALE,
            timestamp: 1000
        }
    );
    assert_eq!(d.mark, f.client().mark(&f.asset()));
    f.price(110 * SCALE, 1000);
    assert_eq!(f.client().mark(&f.asset()).price, 110 * SCALE);
}
#[test]
fn conversion_nonunit_denominator_and_all_leg_age_checks() {
    let f = Fixture::new(true);
    let den = f.s().denominator.first().unwrap();
    f.write_feed(&den, 125_000_000_000_000, 990);
    f.price(125 * SCALE, 1000);
    // The mark is only as fresh as its oldest leg.
    assert_eq!(
        f.client().mark(&f.asset()),
        Mark {
            price: 100 * SCALE,
            timestamp: 990
        }
    );
    assert_eq!(f.client().diagnose(&f.asset()).denominator.len(), 1);
    f.write_feed(&den, 125_000_000_000_000, 1012);
    f.error(Error::Future);
    f.write_feed(&den, 125_000_000_000_000, 699);
    f.error(Error::Stale);
    f.write_feed(&den, 0, 1000);
    f.error(Error::Invalid);
    f.e.as_contract(&den.contract, || {
        f.e.storage().instance().remove(&den.asset)
    });
    f.error(Error::Missing);
    f.write_feed(&den, 125_000_000_000_000, 1000);
    assert_eq!(f.client().mark(&f.asset()).price, 100 * SCALE);
    f.write_feed(&den, 1, 1000);
    f.price(i128::MAX / 100, 1000);
    f.error(Error::Overflow);
}
#[test]
fn source_failures_do_not_use_cached_marks() {
    let f = Fixture::new(false);
    for (price, time, error) in [
        (0, 1000, Error::Invalid),
        (-1, 1000, Error::Invalid),
        (100 * SCALE, 1012, Error::Future),
        (100 * SCALE, 699, Error::Stale),
    ] {
        f.price(price, time);
        f.error(error);
    }
    f.price(100 * SCALE, 1000);
    f.e.as_contract(&f.s().numerator.contract, || {
        f.e.storage()
            .instance()
            .set(&symbol_short!("decimals"), &13u32)
    });
    // The feed's metadata is checked at construction and migration only: a read does not see this change (A113).
    assert_eq!(f.client().diagnose(&f.asset()).error, 0);
    f.e.as_contract(&f.s().numerator.contract, || {
        f.e.storage()
            .instance()
            .set(&symbol_short!("decimals"), &14u32)
    });
    assert_eq!(f.client().mark(&f.asset()).price, 100 * SCALE);
    assert!(f.client().try_mark(&Address::generate(&f.e)).is_err());
    assert!(f.client().try_diagnose(&Address::generate(&f.e)).is_err());
    let usdc = f.client().mark(&f.c.usdc);
    assert_eq!((usdc.price, usdc.timestamp), (SCALE, 1000));
    // Missing source method fails closed, with a bounded reason code.
    let bad = Feed {
        contract: f.c.usdc.clone(),
        ..f.s().numerator
    };
    assert_eq!(sources::feed(&f.e, &bad), Err(Error::Invocation));
}
#[test]
fn age_boundary_and_config_loss() {
    let f = Fixture::new(false);
    f.advance(300);
    assert_eq!(f.client().mark(&f.asset()).timestamp, 1000); // Exactly 300.
    f.advance(1);
    f.error(Error::Stale);
    f.price(100 * SCALE, 1301);
    assert_eq!(f.client().mark(&f.asset()).timestamp, 1301);
    let hash = f.client().config_hash();
    assert_eq!(f.client().config(), f.c);
    assert_eq!(hash, f.client().config_hash());
    f.e.as_contract(&f.provider, || {
        f.e.storage().instance().remove(&Key::Config)
    });
    assert!(f.client().try_mark(&f.asset()).is_err());
}
#[test]
fn decimal_vectors_and_wide_arithmetic() {
    let e = Env::default();
    assert_eq!(
        math::ratio(&e, 125_000_000, 6, 1_250_000_000, 9),
        Ok(100 * SCALE)
    );
    assert_eq!(
        math::ratio(&e, 107_451_712_398_738, 14, 1, 0),
        Ok(1_074_517_123_987)
    );
    assert_eq!(
        math::ratio(&e, 1_000_000_000_000_000_000, 18, 1, 0),
        Ok(SCALE)
    );
    assert_eq!(math::ratio(&e, i128::MAX, 18, i128::MAX, 18), Ok(SCALE));
    assert_eq!(math::ratio(&e, i128::MAX, 0, 1, 18), Err(Error::Overflow));
    assert_eq!(math::ratio(&e, 1, 18, i128::MAX, 0), Err(Error::Invalid));
    assert_eq!(math::ratio(&e, 1, 19, 1, 0), Err(Error::Invalid));
}
fn rejects(f: &Fixture, c: Config) {
    refuses(f, c, Error::Config);
}
fn refuses(f: &Fixture, c: Config, error: Error) {
    // Call the constructor inside a fresh contract frame to inspect typed errors.
    f.e.as_contract(&f.provider, || {
        assert_eq!(
            Pricing::__constructor(f.e.clone(), c.clone(), f.authority.clone()),
            Err(error)
        )
    });
    // A migration refuses the same configuration and writes nothing.
    f.set_schema(0);
    let storage = f.instance();
    f.auth(&f.authority, "migrate", (c.clone(),).into_val(&f.e));
    assert_eq!(f.client().try_migrate(&c), Err(Ok(error)));
    assert_eq!(f.instance(), storage);
}
#[test]
fn configuration_rejects_invalid_limits_and_conversion_identity() {
    let f = Fixture::new(false);
    for case in 0..6 {
        let mut c = f.c.clone();
        let mut s = f.s();
        match case {
            0 => s.numerator.max_age = 0,
            1 => s.numerator.max_age = 3601,
            2 => s.numerator.decimals = 19,
            3 => s.numerator.base = FeedAsset::Other(symbol_short!("USD")),
            4 => s.numerator.resolution = 0,
            _ => s.asset = c.usdc.clone(),
        }
        c.sources.set(0, s);
        rejects(&f, c);
    }
    let mut c = f.c.clone();
    c.sources.push_back(f.s());
    rejects(&f, c);
    let mut c = f.c.clone();
    c.sources = Vec::new(&f.e);
    rejects(&f, c);
    let mut c = f.c.clone();
    let mut s = f.s();
    s.denominator = vec![&f.e, s.numerator.clone(), s.numerator.clone()];
    c.sources.set(0, s);
    rejects(&f, c);
    let mut c = f.c.clone();
    for _ in 0..7 {
        let mut s = f.s();
        s.asset = Address::generate(&f.e);
        c.sources.push_back(s);
    }
    rejects(&f, c);
    let f = Fixture::new(true);
    for case in 0..3 {
        let mut c = f.c.clone();
        let mut s = f.s();
        let mut d = s.denominator.first().unwrap();
        match case {
            0 => d.base = FeedAsset::Stellar(c.usdc.clone()),
            1 => d.asset = FeedAsset::Other(symbol_short!("USD")),
            _ => d.max_age = 0,
        }
        s.denominator = vec![&f.e, d];
        c.sources.set(0, s);
        rejects(&f, c);
    }
}

/// The conversion fixture's configuration with one leg's feed replaced: by a feed whose `base`, `decimals` or
/// `resolution` answer differs from the configured value, or, for `"none"`, by a contract without the feed functions.
/// Each with the error that the constructor and a migration give.
fn bad_feeds(f: &Fixture) -> std::vec::Vec<(Config, Error)> {
    let mut out = std::vec::Vec::new();
    for leg in 0..2 {
        for field in ["base", "decimals", "res", "none"] {
            let mut contract = f.c.usdc.clone();
            if field != "none" {
                contract = f.e.register(FeedFixture, ());
                f.e.as_contract(&contract, || {
                    let s = f.e.storage().instance();
                    s.set(&symbol_short!("base"), &f.s().numerator.base);
                    match field {
                        "base" => s.set(
                            &symbol_short!("base"),
                            &FeedAsset::Other(symbol_short!("EUR")),
                        ),
                        "decimals" => s.set(&symbol_short!("decimals"), &13u32),
                        _ => s.set(&symbol_short!("res"), &60u32),
                    }
                });
            }
            let mut c = f.c.clone();
            let mut s = f.s();
            if leg == 0 {
                s.numerator.contract = contract;
            } else {
                let mut d = s.denominator.first().unwrap();
                d.contract = contract;
                s.denominator = vec![&f.e, d];
            }
            c.sources.set(0, s);
            let error = if field == "none" {
                Error::Invocation
            } else {
                Error::Identity
            };
            out.push((c, error));
        }
    }
    out
}
#[test]
fn construction_and_migration_refuse_a_feed_whose_metadata_differs_or_that_does_not_answer() {
    let f = Fixture::new(true);
    for (c, error) in bad_feeds(&f) {
        refuses(&f, c, error);
    }
}
#[test]
fn migration_on_the_next_build_refuses_a_feed_whose_metadata_differs() {
    let f = Fixture::build(true, Some(PRICING_WASM));
    let p = f.client();
    let new = f.upload(PRICING_WASM_2);
    f.e.mock_all_auths();
    p.upgrade(&new);
    let storage = f.instance();
    for (c, error) in bad_feeds(&f) {
        f.auth(&f.authority, "migrate", (c.clone(),).into_val(&f.e));
        assert_eq!(p.try_migrate(&c), Err(Ok(error)));
        assert_eq!(f.instance(), storage);
    }
    f.auth(&f.authority, "migrate", (f.c.clone(),).into_val(&f.e));
    p.migrate(&f.c);
    assert_eq!(p.schema_version(), 2);
}
#[test]
fn reads_call_lastprice_only_once_per_leg() {
    let f = Fixture::new(true);
    let feed = f.s().numerator.contract;
    // Both legs of the fixture read the one feed contract.
    let lastprice = || {
        [
            f.s().numerator.asset,
            f.s().denominator.first().unwrap().asset,
        ]
        .map(|a| {
            let a: Val = a.into_val(&f.e);
            (
                std::string::String::from("lastprice"),
                soroban_sdk::xdr::ScVal::try_from_val(&f.e, &a).unwrap(),
            )
        })
        .to_vec()
    };
    let mark = f.client().mark(&f.asset());
    assert_eq!(invoked(&f.e, &feed), lastprice());
    let d = f.client().diagnose(&f.asset());
    assert_eq!(invoked(&f.e, &feed), lastprice());
    assert_eq!((d.error, d.mark.clone()), (0, mark.clone()));
    // A change of the feed's metadata after construction is not seen by a read (A113).
    f.e.as_contract(&feed, || {
        let s = f.e.storage().instance();
        s.set(
            &symbol_short!("base"),
            &FeedAsset::Other(symbol_short!("EUR")),
        );
        s.set(&symbol_short!("decimals"), &13u32);
        s.set(&symbol_short!("res"), &60u32);
    });
    assert_eq!(f.client().mark(&f.asset()), mark);
    assert_eq!(invoked(&f.e, &feed), lastprice());
    assert_eq!(f.client().diagnose(&f.asset()), d);
}

fn funded_vault(f: &Fixture) -> (Address, Address) {
    use etesia_vault::{
        types::{Asset, AssetKind, Config as VaultConfig, Fees, SEED_ASSETS},
        Vault,
    };
    use soroban_sdk::token::StellarAssetClient;
    let e = &f.e;
    e.mock_all_auths();
    let admin = Address::generate(e);
    let user = Address::generate(e);
    // SAC admin is provided by testutils for issuance; ordinary token transfers remain real.
    e.mock_all_auths();
    StellarAssetClient::new(e, &f.c.usdc).mint(&admin, &(SEED_ASSETS * 10));
    StellarAssetClient::new(e, &f.c.usdc).mint(&user, &(SEED_ASSETS * 10));
    let xlm = e
        .register_stellar_asset_contract_v2(admin.clone())
        .address();
    let mut assets = std::vec![
        Asset {
            address: f.c.usdc.clone(),
            decimals: 7,
            kind: AssetKind::Settlement
        },
        Asset {
            address: xlm,
            decimals: 7,
            kind: AssetKind::Xlm
        },
        Asset {
            address: f.asset(),
            decimals: 7,
            kind: AssetKind::Reserve
        }
    ];
    assets.sort_by(|a, b| a.address.cmp(&b.address));
    let c = VaultConfig {
        assets: Vec::from_slice(e, &assets),
        usdc: f.c.usdc.clone(),
        oracle: f.provider.clone(),
        router: Address::generate(e),
        route_contracts: Vec::new(e),
        aqua_pools: Vec::new(e),
        pool: None,
        pool_assets: Vec::new(e),
        admin: admin.clone(),
        executor: admin.clone(),
        guardian: admin.clone(),
        fees: Fees {
            management_bps: 100,
            performance_bps: 1000,
            recipient: admin.clone(),
        },
        borrowing: false,
        max_price_age: 300,
        max_slippage_bps: 100,
        max_leg_bps: 2000,
        max_turnover_bps: 10000,
        max_loss_bps: 200,
        cooldown: 1,
        max_debt_bps: 0,
        min_health_bps: 12500,
        max_health_bps: 30_000,
    };
    let vault = e.register(Vault, (c, admin.clone()));
    (vault, user)
}

#[test]
fn new_vault_uses_provider_and_failures_preserve_state() {
    use etesia_vault::{types::SEED_ASSETS, VaultClient};
    use soroban_sdk::token::StellarAssetClient;
    let f = Fixture::new(false);
    let e = &f.e;
    let (vault, user) = funded_vault(&f);
    let v = VaultClient::new(e, &vault);
    // Unheld unpriceable assets do not block deposits.
    f.price(0, 1000);
    let shares = v.deposit(&10_000_000, &user, &user, &user);
    StellarAssetClient::new(e, &f.asset()).mint(&vault, &10_000_000);
    let state = v.state();
    let holdings = v.holdings();
    let events = e.events().all();
    let balance = v.balance(&user);
    assert!(v.try_deposit(&10_000_000, &user, &user, &user).is_err());
    assert!(v.try_redeem(&shares, &user, &user, &user).is_err());
    assert_eq!(v.state(), state);
    assert_eq!(v.holdings(), holdings);
    assert_eq!(v.balance(&user), balance);
    assert_eq!(e.events().all(), events);
    f.price(100 * SCALE, 1000);
    assert_eq!(
        v.total_assets(),
        SEED_ASSETS + 10_000_000 + 100 * 10_000_000
    );
    v.redeem(&shares, &user, &user, &user);
    f.advance(301);
    assert!(v.try_total_assets().is_err());
    assert!(!v.state().paused);
    assert_eq!(v.max_deposit(&user), 0);
}

#[test]
fn python_rust_exact_rational_vectors() {
    let e = Env::default();
    for line in include_str!("../../../fixtures/d3-ratio.csv")
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let v: std::vec::Vec<i128> = line.split(',').map(|n| n.parse().unwrap()).collect();
        assert_eq!(
            math::ratio(&e, v[0], v[1] as u32, v[2], v[3] as u32),
            Ok(v[4])
        );
    }
}

#[test]
fn source_recovery_does_not_clear_guardian_pause_and_basket_survives() {
    use etesia_vault::VaultClient;
    use soroban_sdk::token::StellarAssetClient;
    let f = Fixture::new(false);
    let (vault, user) = funded_vault(&f);
    let v = VaultClient::new(&f.e, &vault);
    let shares = v.deposit(&100_000_000, &user, &user, &user);
    StellarAssetClient::new(&f.e, &f.asset()).mint(&vault, &10_000_000);
    v.pause();
    f.price(0, 1000);
    assert!(v.try_total_assets().is_err());
    f.price(100 * SCALE, 1000);
    assert!(v.total_assets() > 0);
    assert!(v.state().paused);
    assert!(v.try_deposit(&10_000_000, &user, &user, &user).is_err());
    f.advance(301);
    assert!(v.try_redeem(&shares, &user, &user, &user).is_err());
    let high_water = v.state().high_water;
    let out = v.redeem_in_kind(
        &shares,
        &user,
        &user,
        &vec![&f.e, 0, 0, 0],
        &(f.e.ledger().timestamp() + 10),
    );
    assert!(out.iter().any(|n| n > 0));
    assert_eq!(v.balance(&user), 0);
    assert_eq!(v.state().high_water, high_water);
}

#[test]
fn feed_update_timing_exposes_residual_stale_mark_arbitrage() {
    use etesia_vault::VaultClient;
    use soroban_sdk::token::StellarAssetClient;
    let f = Fixture::new(false);
    let (vault, user) = funded_vault(&f);
    let v = VaultClient::new(&f.e, &vault);
    StellarAssetClient::new(&f.e, &f.asset()).mint(&vault, &100_000_000);
    // Reflector can lag the economic price; age bounds are not a latency defense.
    let mut gains = std::vec![];
    for old in [100, 110, 120] {
        f.advance(61);
        f.price(old * SCALE, f.e.ledger().timestamp());
        let shares = v.deposit(&100_000_000, &user, &user, &user);
        f.advance(61);
        f.price((old + 10) * SCALE, f.e.ledger().timestamp());
        let received = v.redeem(&shares, &user, &user, &user);
        assert!(received > 100_000_000);
        gains.push(received - 100_000_000);
    }
    std::println!(
        "three lagging-mark entry/exit gains in USDC atoms: {:?}",
        gains
    );
}

#[test]
fn usdc_symbol_conversion_leg_is_accepted() {
    let f = Fixture::new(true);
    let mut c = f.c.clone();
    let mut s = f.s();
    let mut d = s.denominator.first().unwrap();
    d.asset = FeedAsset::Other(symbol_short!("USDC"));
    s.denominator = vec![&f.e, d.clone()];
    c.sources.set(0, s);
    let provider = f.e.register(Pricing, (c, f.authority.clone()));
    let p = PricingClient::new(&f.e, &provider);
    assert_eq!(
        p.config()
            .sources
            .get(0)
            .unwrap()
            .denominator
            .first()
            .unwrap(),
        d
    );
    f.write_feed(&d, SCALE * 100, 1000);
    assert_eq!(p.mark(&f.asset()).price, 100 * SCALE);
}

#[test]
fn restored_snapshot_preserves_configuration() {
    use soroban_sdk::testutils::storage::Instance;
    use std::string::ToString;
    let f = Fixture::new(false);
    f.e.as_contract(&f.provider, || {
        assert!(f.e.storage().instance().get_ttl() >= TTL / 2);
    });
    let expected = f.client().config_hash().to_array();
    let mut snapshot = f.e.to_ledger_snapshot();
    snapshot.sequence_number += TTL + 1;
    snapshot.timestamp += 86400;
    for (_, (_, ttl)) in snapshot.ledger_entries.iter_mut() {
        if ttl.is_some() {
            *ttl = Some(snapshot.sequence_number + TTL);
        }
    }
    let restored = Env::from_ledger_snapshot(snapshot);
    restored.cost_estimate().budget().reset_unlimited();
    let provider = Address::from_str(&restored, &f.provider.to_string().to_string());
    restored.as_contract(&provider, || {
        assert_eq!(
            Pricing::config_hash(restored.clone()).unwrap().to_array(),
            expected
        );
    });
}

impl Fixture {
    fn auth(&self, who: &Address, function: &str, args: Vec<Val>) {
        self.e.mock_auths(&[MockAuth {
            address: who,
            invoke: &MockAuthInvoke {
                contract: &self.provider,
                fn_name: function,
                args,
                sub_invokes: &[],
            },
        }]);
    }
    /// Asserts that the last call used exactly the authority's entry for `function(args)`.
    fn authorized(&self, function: &str, args: Vec<Val>) {
        assert_eq!(
            self.e.auths(),
            std::vec![(
                self.authority.clone(),
                AuthorizedInvocation {
                    function: AuthorizedFunction::Contract((
                        self.provider.clone(),
                        Symbol::new(&self.e, function),
                        args
                    )),
                    sub_invocations: std::vec![],
                }
            )]
        );
    }
    /// Calls an entry point by name and returns the error the host reports, auth failures included.
    fn call(&self, function: &str, args: Vec<Val>) -> Result<(), soroban_sdk::Error> {
        self.e
            .try_invoke_contract::<Val, soroban_sdk::Error>(
                &self.provider,
                &Symbol::new(&self.e, function),
                args,
            )
            .map(|_| ())
            .map_err(|e| e.unwrap())
    }
    /// One call of every entry point but the constructor, with valid arguments, in an order where each succeeds.
    fn calls(&self, wasm_hash: &BytesN<32>) -> std::vec::Vec<(&'static str, Vec<Val>)> {
        let e = &self.e;
        std::vec![
            ("config", Vec::new(e)),
            ("config_hash", Vec::new(e)),
            ("diagnose", (self.asset(),).into_val(e)),
            ("mark", (self.asset(),).into_val(e)),
            ("authority", Vec::new(e)),
            ("locked", Vec::new(e)),
            ("schema_version", Vec::new(e)),
            ("upgrade", (wasm_hash.clone(),).into_val(e)),
            ("migrate", (self.c.clone(),).into_val(e)),
            ("lock", Vec::new(e)),
        ]
    }
    /// Asserts the provider's events of the last call: the one `(name, data)` given, or none.
    fn published(&self, event: Option<(Symbol, Val)>) {
        let mut expected: Vec<(Address, Vec<Val>, Val)> = Vec::new(&self.e);
        if let Some((name, data)) = event {
            expected.push_back((self.provider.clone(), (name, 1u32).into_val(&self.e), data));
        }
        assert_eq!(
            self.e.events().all().filter_by_contract(&self.provider),
            expected
        );
    }
    fn instance(&self) -> Map<Val, Val> {
        self.e
            .as_contract(&self.provider, || self.e.storage().instance().all())
    }
    fn set_schema(&self, schema: u32) {
        self.e.as_contract(&self.provider, || {
            self.e.storage().instance().set(&Key::Schema, &schema)
        });
    }
    fn upload(&self, wasm: &[u8]) -> BytesN<32> {
        self.e.deployer().upload_contract_wasm(wasm)
    }
}

#[test]
fn configuration_and_marks_are_equal_before_and_after_an_upgrade() {
    use etesia_vault::VaultClient;
    use soroban_sdk::token::StellarAssetClient;
    let f = Fixture::from_wasm(PRICING_WASM);
    let p = f.client();
    let (vault, _) = funded_vault(&f);
    StellarAssetClient::new(&f.e, &f.asset()).mint(&vault, &10_000_000);
    let v = VaultClient::new(&f.e, &vault);
    let read = || {
        let marks: std::vec::Vec<_> =
            f.c.sources
                .iter()
                .map(|s| (p.mark(&s.asset), p.diagnose(&s.asset)))
                .collect();
        (
            p.config(),
            p.config_hash(),
            marks,
            p.mark(&f.c.usdc),
            p.authority(),
            p.locked(),
        )
    };
    let before = read();
    let total = v.total_assets();
    let old = f.upload(PRICING_WASM);
    let new = f.upload(PRICING_WASM_2);
    assert_eq!(f.provider.executable(), Some(Executable::Wasm(old)));
    assert_eq!(p.schema_version(), 1);
    let storage = f.instance();
    f.auth(&f.authority, "upgrade", (new.clone(),).into_val(&f.e));
    p.upgrade(&new);
    f.published(Some((symbol_short!("upgrade"), new.clone().into_val(&f.e))));
    assert_eq!(f.provider.executable(), Some(Executable::Wasm(new)));
    assert_eq!(f.instance(), storage);
    f.auth(&f.authority, "migrate", (f.c.clone(),).into_val(&f.e));
    p.migrate(&f.c);
    assert_eq!(p.schema_version(), 2);
    assert_eq!(read(), before);
    assert_eq!(v.total_assets(), total);
}

#[test]
fn between_an_upgrade_and_its_migration_every_priced_call_refuses() {
    let f = Fixture::from_wasm(PRICING_WASM);
    let e = &f.e;
    let new = f.upload(PRICING_WASM_2);
    e.mock_all_auths();
    f.client().upgrade(&new);
    let priced = [
        ("config", Vec::new(e)),
        ("config_hash", Vec::new(e)),
        ("diagnose", (f.asset(),).into_val(e)),
        ("mark", (f.asset(),).into_val(e)),
        ("mark", (f.c.usdc.clone(),).into_val(e)),
        ("lock", Vec::new(e)),
    ];
    for (name, args) in priced.clone() {
        assert_eq!(f.call(name, args), Err(Error::Schema.into()), "{name}");
    }
    f.client().migrate(&f.c);
    for (name, args) in priced {
        assert_eq!(f.call(name, args), Ok(()), "{name}");
    }
}

#[test]
fn an_unauthorized_upgrade_lock_or_migrate_reverts() {
    // Native code, so that deleting a rule from the source fails this test; the positive `lock` runs on the build.
    let f = Fixture::new(false);
    let e = &f.e;
    let stranger = Address::generate(e);
    let hash = f.upload(PRICING_WASM);
    let restricted = [
        ("upgrade", (hash.clone(),).into_val(e)),
        ("migrate", (f.c.clone(),).into_val(e)),
        ("lock", Vec::new(e)),
    ];
    for (name, args) in restricted.clone() {
        e.mock_auths(&[]);
        refused(e, f.call(name, args.clone()), &f.authority);
        f.auth(&stranger, name, args.clone());
        refused(e, f.call(name, args), &f.authority);
    }
    // A pending migration, so that the authorized `migrate` writes.
    f.set_schema(0);
    let [upgrade, migrate, lock] = restricted;
    for (name, args) in [migrate, upgrade, lock] {
        f.auth(&f.authority, name, args.clone());
        assert_eq!(f.call(name, args.clone()), Ok(()), "{name}");
        f.authorized(name, args);
    }
    assert_eq!(f.provider.executable(), Some(Executable::Wasm(hash)));
    assert_eq!(
        (f.client().schema_version(), f.client().locked()),
        (1, true)
    );
}

#[test]
fn migration_rewrites_the_source_mappings_and_refuses_usdc_and_every_other_write() {
    // The constructor's rejection cases are refused by `migrate` too: see `rejects`.
    let f = Fixture::new(true);
    let p = f.client();
    f.set_schema(0);
    assert_eq!(p.try_config(), Err(Ok(Error::Schema)));
    let storage = f.instance();
    // Another USDC with a conversion leg named by symbol, which the constructor's checks accept.
    let mut s = f.s();
    let mut d = s.denominator.first().unwrap();
    d.asset = FeedAsset::Other(symbol_short!("USDC"));
    s.denominator = vec![&f.e, d];
    let other = Config {
        usdc: Address::generate(&f.e),
        sources: vec![&f.e, s],
    };
    f.auth(&f.authority, "migrate", (other.clone(),).into_val(&f.e));
    assert_eq!(p.try_migrate(&other), Err(Ok(Error::Config)));
    assert_eq!(f.instance(), storage);
    let mut c = f.c.clone();
    let mut s = f.s();
    s.numerator.max_age = 600;
    c.sources.set(0, s.clone());
    s.asset = Address::generate(&f.e);
    c.sources.push_back(s);
    f.auth(&f.authority, "migrate", (c.clone(),).into_val(&f.e));
    p.migrate(&c);
    f.published(Some((
        symbol_short!("migrate"),
        (0u32, SCHEMA).into_val(&f.e),
    )));
    let mut expected = storage.clone();
    expected.set(Key::Config.into_val(&f.e), c.clone().into_val(&f.e));
    expected.set(Key::Schema.into_val(&f.e), SCHEMA.into_val(&f.e));
    assert_eq!(f.instance(), expected);
    assert_eq!(p.config(), c);
    assert_eq!(p.authority(), f.authority);
    f.auth(&f.authority, "migrate", (f.c.clone(),).into_val(&f.e));
    p.migrate(&f.c);
    f.published(None);
    assert_eq!(f.instance(), expected);
}

#[test]
fn after_lock_every_upgrade_and_migration_reverts_and_the_flag_stays() {
    let f = Fixture::new(false);
    let p = f.client();
    let hash = f.upload(PRICING_WASM_2);
    f.auth(&f.authority, "lock", Vec::new(&f.e));
    p.lock();
    f.published(Some((symbol_short!("lock"), true.into_val(&f.e))));
    f.e.mock_all_auths();
    for (name, args) in f.calls(&hash) {
        let refused = ["upgrade", "migrate", "lock"].contains(&name);
        let expected = if refused {
            Err(Error::Locked.into())
        } else {
            Ok(())
        };
        assert_eq!(f.call(name, args), expected, "{name}");
        assert!(p.locked());
    }
    assert_eq!(p.mark(&f.asset()).price, 100 * SCALE);
    f.e.as_contract(&f.provider, || {
        assert_eq!(f.e.storage().instance().get(&Key::Locked), Some(true))
    });
}

#[test]
fn no_function_replaces_the_authority() {
    assert_eq!(
        wasm_functions(PRICING_WASM),
        [
            "__constructor",
            "authority",
            "config",
            "config_hash",
            "diagnose",
            "lock",
            "locked",
            "mark",
            "migrate",
            "schema_version",
            "upgrade"
        ]
    );
    let f = Fixture::from_wasm(PRICING_WASM);
    let hash = f.upload(PRICING_WASM_2);
    f.e.mock_all_auths();
    let mut called: std::vec::Vec<_> = f.calls(&hash).iter().map(|(name, _)| *name).collect();
    called.push("__constructor");
    called.sort();
    assert_eq!(called, wasm_functions(PRICING_WASM));
    for (name, args) in f.calls(&hash) {
        assert_eq!(f.call(name, args), Ok(()), "{name}");
        assert_eq!(f.client().authority(), f.authority);
    }
}

#[test]
fn the_only_executable_change_is_the_wasm_update_inside_upgrade() {
    use std::string::String;
    let host = |field: &str| (String::from("l"), String::from(field));
    for wasm in [PRICING_WASM, PRICING_WASM_2] {
        let imports = wasm_imports(wasm);
        assert!(imports.contains(&host("6")));
        assert!(!imports.contains(&host("j")) && !imports.contains(&host("h")));
    }
    let sources = [
        include_str!("lib.rs"),
        include_str!("sources.rs"),
        include_str!("math.rs"),
        include_str!("types.rs"),
    ];
    let updates: std::vec::Vec<_> = sources
        .iter()
        .map(|s| s.matches("update_current_contract").count())
        .collect();
    assert_eq!(updates, [1, 0, 0, 0]);
    assert!(sources.iter().all(|s| !s.contains("executable_refs")));
}

#[test]
fn a_stored_schema_ahead_of_the_code_only_lets_upgrade_run() {
    let f = Fixture::new(false);
    let p = f.client();
    let hash = f.upload(PRICING_WASM_2);
    f.e.mock_all_auths();
    f.set_schema(SCHEMA + 1);
    for (name, args) in f.calls(&hash) {
        if name == "upgrade" {
            continue;
        }
        // The three ungated views still answer.
        let expected = if ["authority", "locked", "schema_version"].contains(&name) {
            Ok(())
        } else {
            Err(Error::Schema.into())
        };
        assert_eq!(f.call(name, args), expected, "{name}");
    }
    p.upgrade(&hash);
    // Build 2 reads the layout stored as 2.
    assert_eq!((p.schema_version(), p.config()), (2, f.c.clone()));
}
