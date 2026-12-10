use crate::{
    blend::PoolClient,
    pricing,
    storage::{self, Key},
    types::*,
    Vault, VaultArgs, VaultClient,
};
use soroban_sdk::{
    contractimpl, panic_with_error, symbol_short, Address, BytesN, ContractExecutable, Env,
    FromVal, Map, Symbol, Val,
};

#[inline(never)]
fn rewrite(e: &Env, old: &Config, new: &Config) {
    crate::validate(e, new);
    if new.usdc != old.usdc
        || new.admin != old.admin
        || new.executor != old.executor
        || new.guardian != old.guardian
        || new.fees != old.fees
    {
        panic_with_error!(e, Error::Invalid);
    }
    // With `borrowing` off a release and the health read refuse: it is not switched off with a position open.
    if let (true, false, Some(pool)) = (old.borrowing, new.borrowing, &old.pool) {
        let p = PoolClient::new(e, pool).get_positions(&e.current_contract_address());
        if !p.collateral.is_empty() || !p.liabilities.is_empty() {
            panic_with_error!(e, Error::Invalid);
        }
    }
    if new.assets != old.assets || new.pool != old.pool || new.pool_assets != old.pool_assets {
        // Unclaimed rewards are not a position: they do not block a change.
        for h in pricing::holdings(e).iter() {
            let kept = new.assets.iter().any(|a| a.address == h.asset);
            let pooled = new.pool == old.pool && new.pool_assets.contains(&h.asset);
            if (!kept && h.spot != 0)
                || (!pooled && (h.supply != 0 || h.collateral != 0 || h.debt != 0))
            {
                panic_with_error!(e, Error::Invalid);
            }
        }
    }
    e.storage().instance().set(&Key::Config, new);
    // A published target indexes its weights by the asset list, and its weight rules were checked against the old
    // borrowing flag, debt bound, pool and pool assets, so the executor must publish again.
    if new.assets != old.assets
        || new.borrowing != old.borrowing
        || new.max_debt_bps != old.max_debt_bps
        || new.pool != old.pool
        || new.pool_assets != old.pool_assets
    {
        e.storage().instance().remove(&Key::Target);
    }
    // A plan built under the old configuration no longer applies.
    let mut s = storage::state(e);
    s.version = s
        .version
        .checked_add(1)
        .unwrap_or_else(|| panic_with_error!(e, Error::Overflow));
    storage::save(e, &s);
    #[allow(deprecated)]
    e.events()
        .publish((symbol_short!("configure"), 2u32), (s.version, new.clone()));
}

#[contractimpl]
impl Vault {
    // Decodes no stored value whose shape a release may change: this must run on the storage of an earlier and of a
    // later release, or a migration that fails could not be rolled back by a second upgrade.
    pub fn upgrade(e: Env, new_wasm_hash: BytesN<32>) {
        // Not `enter`: an upgrade must run while a migration is pending.
        storage::guard(&e);
        storage::admin(&e).require_auth();
        storage::unlocked(&e);
        e.deployer()
            .update_current_contract(ContractExecutable::Wasm(new_wasm_hash.clone()));
        #[allow(deprecated)]
        e.events()
            .publish((symbol_short!("upgrade"), 1u32), new_wasm_hash);
        storage::leave(&e);
    }
    pub fn lock(e: Env) {
        // Gated: a lock with a migration pending would be final.
        storage::enter(&e);
        storage::config(&e).admin.require_auth();
        storage::unlocked(&e);
        e.storage().instance().set(&Key::Locked, &true);
        #[allow(deprecated)]
        e.events().publish((symbol_short!("lock"), 1u32), true);
        storage::leave(&e);
    }
    pub fn migrate(e: Env, config: Config) {
        // Not `enter`: this is what clears a pending migration.
        storage::guard(&e);
        storage::admin(&e).require_auth();
        storage::unlocked(&e);
        let from = storage::schema(&e);
        // Code older than the stored layout: only `upgrade` runs.
        if from > SCHEMA {
            panic_with_error!(&e, Error::Schema);
        }
        if from < SCHEMA {
            let old = if from < 2 {
                // Schema 1's `Config` lacks `aqua_pools` and `max_health_bps`: it is read by field name and the two
                // are taken from the new configuration. Schema 1's target is target v1, which no later code reads
                // (S6): it is removed without being decoded.
                let mut old: Map<Symbol, Val> = e.storage().instance().get(&Key::Config).unwrap();
                old.set(Symbol::new(&e, "aqua_pools"), config.aqua_pools.to_val());
                old.set(
                    Symbol::new(&e, "max_health_bps"),
                    config.max_health_bps.into(),
                );
                e.storage().instance().remove(&Key::Target);
                let old = Config::from_val(&e, old.as_val());
                // `rewrite` reads the holdings, which decode the stored `Config`.
                e.storage().instance().set(&Key::Config, &old);
                old
            } else {
                storage::config(&e)
            };
            rewrite(&e, &old, &config);
            e.storage().instance().set(&Key::Schema, &SCHEMA);
            #[allow(deprecated)]
            e.events()
                .publish((symbol_short!("migrate"), 1u32), (from, SCHEMA));
        }
        storage::leave(&e);
    }
    pub fn configure(e: Env, config: Config) {
        storage::enter(&e);
        let old = storage::config(&e);
        old.admin.require_auth();
        storage::unlocked(&e);
        rewrite(&e, &old, &config);
        storage::leave(&e);
    }
    pub fn locked(e: Env) -> bool {
        storage::locked(&e)
    }
    pub fn schema_version(e: Env) -> u32 {
        storage::schema(&e)
    }
    // Ungated: the address that may upgrade, which `upgrade` reads the same way on every stored schema.
    pub fn authority(e: Env) -> Address {
        storage::admin(&e)
    }
    pub fn executor(e: Env) -> Address {
        storage::ready(&e);
        storage::config(&e).executor
    }
}
