//! simmem: the recording-mode simulation of one Soroban transaction, run as stellar-rpc 30.0.0's preflight runs it
//! (cmd/stellar-rpc/lib/preflight/src/shared.rs and internal/methods/simulate_transaction.go at 13e5351), against the
//! ledger entries of one ledger read from a node's RPC, reporting the instructions and memory the simulation metered.
//!
//! usage: simmem --rpc <url> --tx <base64 TransactionEnvelope | @file> [--lift | --lift-shadow]
//!
//! --lift raises the budget's instruction and memory limits to LIFT_INSTRUCTIONS and LIFT_MEMORY; every other input is
//! the network's; its assembled envelope declares at most the network's instructions. Prints one JSON object; exits 0 when the simulation ran (see `ok`), 2 when it could not run.
//!
//! `shadow`: the shadow budget's limits and use, read from a second recording-mode invocation in the same process, on
//! the same snapshot, ledger and PRNG seed, with a budget built as `NetworkConfig::create_budget` builds it (the
//! simulation creates its budget internally and exposes no shadow figure); `shadow.same_main_figures` says whether that
//! pass metered the same instructions and memory as the simulation. The shadow budget meters what the host does
//! "for free" in recording mode (diagnostic events; the module parse of each VM instantiation, charged as a cache hit);
//! an error inside the parse is returned (host/frame.rs, `with_observable_shadow_mode`), so an exhausted shadow budget fails
//! the simulation with Error(Budget, ExceededLimit).
//!
//! --lift-shadow: the network's instruction and memory limits, and the shadow limits that --lift gives
//! (10 x LIFT_INSTRUCTIONS, 2 x LIFT_MEMORY). Only the recording-mode invocation runs (no assembled envelope, no
//! adjusted resources): it answers whether a simulation that fails by default passes when only the shadow is raised.

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use soroban_env_host::budget::Budget;
use soroban_env_host::e2e_invoke::{invoke_host_function_in_recording_mode, RecordingInvocationAuthMode};
use soroban_env_host::storage::{EntryWithLiveUntil, SnapshotSource};
use soroban_env_host::xdr::{
    AccountEntry, AccountEntryExt, AccountEntryExtensionV1, AccountEntryExtensionV1Ext, AccountEntryExtensionV2,
    AccountEntryExtensionV2Ext, AccountEntryExtensionV3, AccountId, ConfigSettingId, ExtensionPoint, FeeBumpTransactionInnerTx,
    Liabilities, SponsorshipDescriptor, TimePoint, LedgerEntry, LedgerEntryData, LedgerEntryExt, LedgerKey,
    LedgerKeyConfigSetting, MuxedAccount, OperationBody, PublicKey, ReadXdr, ScErrorCode, ScErrorType,
    SorobanAuthorizationEntry, SorobanTransactionData, SorobanTransactionDataExt, TransactionEnvelope, TransactionExt,
    VecM, WriteXdr,
};
use soroban_env_host::{HostError, LedgerInfo, DEFAULT_XDR_RW_LIMITS};
use soroban_simulation::simulation::{simulate_invoke_host_function_op, SimulationAdjustmentConfig};
use soroban_simulation::NetworkConfig;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

const USAGE: &str = "usage: simmem --rpc <url> --tx <base64 TransactionEnvelope | @file> [--lift | --lift-shadow]";
/// soroban-simulation 30.0.0 network_config.rs: CPU_SHADOW_LIMIT_FACTOR, MEMORY_SHADOW_LIMIT_FACTOR.
const CPU_SHADOW_FACTOR: u64 = 10;
const MEMORY_SHADOW_FACTOR: u64 = 2;
/// preflight.go `defaultBaseReserve`: the RPC passes this constant, not the ledger header's base reserve.
const BASE_RESERVE: u32 = 5_000_000;
/// --lift limits: far above mainnet's 400,000,000 instructions and 41,943,040 bytes, and below u32::MAX, which the
/// simulation's metered figures must fit in.
const LIFT_INSTRUCTIONS: i64 = 4_000_000_000;
const LIFT_MEMORY: u32 = 4_000_000_000;
/// lib.rs `SIMULATION_THREAD_STACK_SIZE`.
const STACK: usize = 100 * 1024 * 1024;
/// Tries to read every entry at one ledger before giving up (the node closes a ledger every second).
const ATTEMPTS: u32 = 30;
/// Diagnostic events printed with a failure.
const TAIL: usize = 10;
/// The settings `NetworkConfig::load_from_snapshot` reads.
const SETTINGS: [ConfigSettingId; 10] = [
    ConfigSettingId::ContractComputeV0,
    ConfigSettingId::ContractLedgerCostV0,
    ConfigSettingId::ContractLedgerCostExtV0,
    ConfigSettingId::ContractHistoricalDataV0,
    ConfigSettingId::ContractEventsV0,
    ConfigSettingId::ContractBandwidthV0,
    ConfigSettingId::StateArchival,
    ConfigSettingId::ContractCostParamsCpuInstructions,
    ConfigSettingId::ContractCostParamsMemoryBytes,
    ConfigSettingId::LiveSorobanStateSizeWindow,
];

type Res<T> = Result<T, String>;

struct Rpc {
    url: String,
    agent: ureq::Agent,
}

impl Rpc {
    fn call(&self, method: &str, params: Value) -> Res<Value> {
        let response: Value = self
            .agent
            .post(&self.url)
            .send_json(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
            .map_err(|e| format!("{method}: {e}"))?
            .into_json()
            .map_err(|e| format!("{method}: {e}"))?;
        if let Some(error) = response.get("error") {
            return Err(format!("{method}: {error}"));
        }
        response.get("result").cloned().ok_or_else(|| format!("{method}: no result"))
    }
}

fn from_b64<T: ReadXdr>(s: &str) -> Res<T> {
    let bytes = B64.decode(s.trim()).map_err(|e| e.to_string())?;
    T::from_xdr(bytes, DEFAULT_XDR_RW_LIMITS).map_err(|e| e.to_string())
}

fn to_b64(v: &impl WriteXdr) -> String {
    B64.encode(v.to_xdr(DEFAULT_XDR_RW_LIMITS).expect("XDR encoding"))
}

fn xdr_len(v: &impl WriteXdr) -> usize {
    v.to_xdr(DEFAULT_XDR_RW_LIMITS).expect("XDR encoding").len()
}

fn number(v: &Value, what: &str) -> Res<u64> {
    v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).ok_or_else(|| format!("no {what} in RPC response"))
}

/// The entries of one ledger, read from the node's RPC on demand (`getLedgerEntries`) and handed to the simulation
/// as the RPC's own snapshot source hands them (ledgerentries.coreLedgerEntryGetter and preflight.SnapshotSourceGet):
/// a missing entry is None; the live-until ledger is the one core reports, 0 for an archived entry, None when core
/// reports none (classic entries).
struct NodeSnapshot {
    rpc: Rc<Rpc>,
    ledger: u32,
    entries: RefCell<BTreeMap<LedgerKey, Option<EntryWithLiveUntil>>>,
    /// Set when the RPC answered from another ledger: the attempt is void and is repeated.
    moved: Cell<bool>,
    failure: RefCell<Option<String>>,
    fetched: Cell<usize>,
}

impl NodeSnapshot {
    /// Reads `keys` into the cache; false if the RPC answered from another ledger.
    fn fetch(&self, keys: &[LedgerKey]) -> Res<bool> {
        for chunk in keys.chunks(200) {
            let encoded: Vec<String> = chunk.iter().map(to_b64).collect();
            let result = self.rpc.call("getLedgerEntries", json!({ "keys": encoded }))?;
            if number(&result["latestLedger"], "latestLedger")? != u64::from(self.ledger) {
                self.moved.set(true);
                return Ok(false);
            }
            let mut found = BTreeMap::new();
            for e in result["entries"].as_array().ok_or("getLedgerEntries: no entries")? {
                let data: LedgerEntryData = from_b64(e["xdr"].as_str().ok_or("getLedgerEntries: no xdr")?)?;
                let ext: LedgerEntryExt = match e.get("extXdr").and_then(Value::as_str) {
                    Some(s) => from_b64(s)?,
                    None => LedgerEntryExt::V0,
                };
                let entry = LedgerEntry {
                    last_modified_ledger_seq: number(&e["lastModifiedLedgerSeq"], "lastModifiedLedgerSeq")? as u32,
                    data,
                    ext,
                };
                let live_until = e.get("liveUntilLedgerSeq").map(|v| number(v, "liveUntilLedgerSeq")).transpose()?;
                let key = e["key"].as_str().ok_or("getLedgerEntries: no key")?.to_string();
                found.insert(key, (Rc::new(entry), live_until.map(|v| v as u32)));
            }
            let mut entries = self.entries.borrow_mut();
            for (key, enc) in chunk.iter().zip(&encoded) {
                entries.insert(key.clone(), found.remove(enc));
            }
            self.fetched.set(self.fetched.get() + chunk.len());
        }
        Ok(true)
    }
}

impl SnapshotSource for NodeSnapshot {
    fn get(&self, key: &Rc<LedgerKey>) -> Result<Option<EntryWithLiveUntil>, HostError> {
        if let Some(v) = self.entries.borrow().get(key.as_ref()) {
            return Ok(v.clone());
        }
        match self.fetch(std::slice::from_ref(key.as_ref())) {
            Ok(true) => Ok(self.entries.borrow()[key.as_ref()].clone()),
            Ok(false) => Err((ScErrorType::Storage, ScErrorCode::InternalError).into()),
            Err(e) => {
                *self.failure.borrow_mut() = Some(e);
                Err((ScErrorType::Storage, ScErrorCode::InternalError).into())
            }
        }
    }
}

/// soroban-simulation 30.0.0 `SimulationSnapshotSource` (crate-private there), copied: account entries get the
/// extensions Core adds before the host runs, which changes read bytes and instructions.
struct AccountExtSnapshot {
    inner: Rc<dyn SnapshotSource>,
    cache: RefCell<BTreeMap<LedgerKey, Option<EntryWithLiveUntil>>>,
}

impl SnapshotSource for AccountExtSnapshot {
    fn get(&self, key: &Rc<LedgerKey>) -> Result<Option<EntryWithLiveUntil>, HostError> {
        if let Some(e) = self.cache.borrow().get(key.as_ref()) {
            return Ok(e.clone());
        }
        let entry = self.inner.get(key)?;
        if let Some((e, live_until)) = &entry {
            if let LedgerEntryData::Account(_) = &e.data {
                let mut updated = (**e).clone();
                if let LedgerEntryData::Account(acc) = &mut updated.data {
                    update_account_entry(acc);
                }
                let out = Some((Rc::new(updated), *live_until));
                self.cache.borrow_mut().insert(key.as_ref().clone(), out.clone());
                return Ok(out);
            }
        }
        Ok(entry)
    }
}

fn update_account_entry(account: &mut AccountEntry) {
    match &mut account.ext {
        AccountEntryExt::V0 => {
            let mut ext = AccountEntryExtensionV1 { liabilities: Liabilities { buying: 0, selling: 0 }, ext: AccountEntryExtensionV1Ext::V0 };
            fill_account_ext_v2(&mut ext, account.signers.len());
            account.ext = AccountEntryExt::V1(ext);
        }
        AccountEntryExt::V1(ext) => fill_account_ext_v2(ext, account.signers.len()),
    }
}

fn fill_account_ext_v2(ext_v1: &mut AccountEntryExtensionV1, signers: usize) {
    match &mut ext_v1.ext {
        AccountEntryExtensionV1Ext::V0 => {
            let mut ext = AccountEntryExtensionV2 {
                num_sponsored: 0,
                num_sponsoring: 0,
                signer_sponsoring_i_ds: vec![SponsorshipDescriptor(None); signers].try_into().unwrap_or_default(),
                ext: AccountEntryExtensionV2Ext::V0,
            };
            fill_account_ext_v3(&mut ext);
            ext_v1.ext = AccountEntryExtensionV1Ext::V2(ext);
        }
        AccountEntryExtensionV1Ext::V2(ext) => fill_account_ext_v3(ext),
    }
}

fn fill_account_ext_v3(ext_v2: &mut AccountEntryExtensionV2) {
    if let AccountEntryExtensionV2Ext::V0 = ext_v2.ext {
        ext_v2.ext = AccountEntryExtensionV2Ext::V3(AccountEntryExtensionV3 { ext: ExtensionPoint::V0, seq_ledger: 0, seq_time: TimePoint(0) });
    }
}

/// One recording-mode invocation with a budget of the given limits (cost parameters the network's).
struct Pass {
    error: Option<String>,
    instructions: u64,
    memory: u64,
    shadow: Value,
    diagnostic_events: Vec<soroban_env_host::xdr::DiagnosticEvent>,
}

#[allow(clippy::too_many_arguments)]
fn shadow_pass(
    snapshot: Rc<dyn SnapshotSource>,
    config: &NetworkConfig,
    limits: (u64, u64, u64, u64),
    ledger_info: &LedgerInfo,
    host_fn: &soroban_env_host::xdr::HostFunction,
    auth_mode: RecordingInvocationAuthMode,
    source: &AccountId,
    seed: [u8; 32],
) -> Res<Pass> {
    let (cpu, mem, cpu_shadow, mem_shadow) = limits;
    let budget = Budget::try_from_configs_with_shadow_limits(
        cpu, mem, cpu_shadow, mem_shadow, config.cpu_cost_params.clone(), config.memory_cost_params.clone(),
    )
    .map_err(|e| format!("{e:?}"))?;
    let snapshot: Rc<dyn SnapshotSource> = Rc::new(AccountExtSnapshot { inner: snapshot, cache: RefCell::default() });
    let mut diagnostic_events = vec![];
    let result = invoke_host_function_in_recording_mode(
        &budget, true, host_fn, source, auth_mode, ledger_info.clone(), snapshot, seed, &mut diagnostic_events,
    );
    let error = match &result {
        Ok(r) => r.invoke_result.as_ref().err().map(|e| format!("{:?}", e.error)),
        Err(e) => Some(format!("{:?}", e.error)),
    };
    // The budget's Debug output is the only place the shadow counters are exposed:
    // "Shadow cpu limit: X; used: Y" and "Shadow mem limit: X; used: Y".
    let text = format!("{budget:?}");
    let read = |prefix: &str| -> Res<(u64, u64)> {
        let line = text.lines().find(|l| l.starts_with(prefix)).ok_or(format!("no '{prefix}' in the budget"))?;
        let (limit, used) = line[prefix.len()..].split_once("; used: ").ok_or("budget line format")?;
        Ok((limit.trim().parse().map_err(|_| "shadow limit")?, used.trim().parse().map_err(|_| "shadow used")?))
    };
    let (cpu_limit, cpu_used) = read("Shadow cpu limit: ")?;
    let (mem_limit, mem_used) = read("Shadow mem limit: ")?;
    let exceeded = match (cpu_used > cpu_limit, mem_used > mem_limit) {
        (true, true) => json!("instructions+memory"),
        (true, false) => json!("instructions"),
        (false, true) => json!("memory"),
        (false, false) => Value::Null,
    };
    Ok(Pass {
        error,
        instructions: budget.get_cpu_insns_consumed().map_err(|e| format!("{e:?}"))?,
        memory: budget.get_mem_bytes_consumed().map_err(|e| format!("{e:?}"))?,
        shadow: json!({"instructions_limit": cpu_limit, "instructions_used": cpu_used, "memory_limit": mem_limit,
                       "memory_used": mem_used, "exceeded": exceeded}),
        diagnostic_events,
    })
}

fn account_id(m: &MuxedAccount) -> AccountId {
    AccountId(PublicKey::PublicKeyTypeEd25519(match m {
        MuxedAccount::Ed25519(k) => k.clone(),
        MuxedAccount::MuxedEd25519(m) => m.ed25519.clone(),
    }))
}

/// The envelope with the simulation's transaction data and recorded auth, its fee raised by the minimum resource fee
/// (as the SDKs' assembleTransaction does), unsigned; declared instructions capped at `max_instructions`. None for a
/// fee-bump envelope.
fn assemble(
    envelope: &TransactionEnvelope,
    data: &SorobanTransactionData,
    auth: &[SorobanAuthorizationEntry],
    recording: bool,
    max_instructions: u32,
) -> Option<String> {
    let TransactionEnvelope::Tx(e) = envelope else { return None };
    let mut e = e.clone();
    e.tx.fee = e.tx.fee.saturating_add(u32::try_from(data.resource_fee).ok()?);
    let mut data = data.clone();
    data.resources.instructions = data.resources.instructions.min(max_instructions);
    e.tx.ext = TransactionExt::V1(data);
    if recording {
        let mut operations = e.tx.operations.to_vec();
        if let OperationBody::InvokeHostFunction(op) = &mut operations[0].body {
            op.auth = auth.to_vec().try_into().ok()?;
        }
        e.tx.operations = operations.try_into().ok()?;
    }
    e.signatures = VecM::default();
    Some(to_b64(&TransactionEnvelope::Tx(e)))
}

fn run(args: &[String]) -> Res<Value> {
    let (mut url, mut tx, mut lift, mut lift_shadow) = (None, None, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--rpc" => url = it.next().cloned(),
            "--tx" => tx = it.next().cloned(),
            "--lift" => lift = true,
            "--lift-shadow" => lift_shadow = true,
            _ => return Err(format!("unknown argument {a}; {USAGE}")),
        }
    }
    let (url, tx) = (url.ok_or(USAGE)?, tx.ok_or(USAGE)?);
    if lift && lift_shadow {
        return Err(USAGE.into());
    }
    let tx = match tx.strip_prefix('@') {
        Some(path) => std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?,
        None => tx,
    };
    let envelope: TransactionEnvelope = from_b64(&tx)?;
    let transaction = match &envelope {
        TransactionEnvelope::Tx(e) => &e.tx,
        TransactionEnvelope::TxFeeBump(e) => match &e.tx.inner_tx {
            FeeBumpTransactionInnerTx::Tx(inner) => &inner.tx,
        },
        TransactionEnvelope::TxV0(_) => return Err("a v0 envelope cannot carry a Soroban operation".into()),
    };
    if transaction.operations.len() != 1 {
        return Err("Transaction contains more than one operation".into());
    }
    let op = &transaction.operations[0];
    let OperationBody::InvokeHostFunction(invoke) = &op.body else {
        return Err("only an InvokeHostFunction operation is simulated".into());
    };
    let source = account_id(op.source_account.as_ref().unwrap_or(&transaction.source_account));
    // simulateTransaction without `authMode`: enforce the operation's auth entries if it has any, else record
    // (non-root auth disabled); `useUpgradedAuth` absent, so recorded credentials are v1 `Address`.
    let recording = invoke.auth.is_empty();

    let rpc = Rc::new(Rpc { url, agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).build() });
    let passphrase = rpc.call("getNetwork", json!({}))?["passphrase"].as_str().ok_or("getNetwork: no passphrase")?.to_string();
    let mut known: Vec<LedgerKey> = SETTINGS
        .iter()
        .map(|id| LedgerKey::ConfigSetting(LedgerKeyConfigSetting { config_setting_id: *id }))
        .collect();
    for attempt in 1..=ATTEMPTS {
        // The RPC's ledger for a simulation: its latest ledger, with that ledger's protocol and close time, and every
        // entry read at it.
        let latest = rpc.call("getLatestLedger", json!({}))?;
        let ledger = number(&latest["sequence"], "sequence")? as u32;
        let protocol = number(&latest["protocolVersion"], "protocolVersion")? as u32;
        let close_time = number(&latest["closeTime"], "closeTime")?;
        if protocol != soroban_env_host::meta::INTERFACE_VERSION.protocol {
            return Err(format!("protocol {protocol}: this build mirrors the RPC's current host only (protocol {})",
                soroban_env_host::meta::INTERFACE_VERSION.protocol));
        }
        let snapshot = Rc::new(NodeSnapshot {
            rpc: rpc.clone(),
            ledger,
            entries: RefCell::default(),
            moved: Cell::new(false),
            failure: RefCell::default(),
            fetched: Cell::new(0),
        });
        if !snapshot.fetch(&known)? {
            continue;
        }
        let mut network_config = NetworkConfig::load_from_snapshot(snapshot.as_ref()).map_err(|e| format!("{e:?}"))?;
        let network_instructions = u32::try_from(network_config.tx_max_instructions).map_err(|e| e.to_string())?;
        let network_limits = json!({"instructions": network_config.tx_max_instructions, "memory_bytes": network_config.tx_memory_limit});
        if lift {
            network_config.tx_max_instructions = LIFT_INSTRUCTIONS;
            network_config.tx_memory_limit = LIFT_MEMORY;
        }
        let mut ledger_info = LedgerInfo {
            protocol_version: protocol,
            sequence_number: ledger,
            timestamp: close_time,
            network_id: Sha256::digest(passphrase.as_bytes()).into(),
            base_reserve: BASE_RESERVE,
            ..Default::default()
        };
        network_config.fill_config_fields_in_ledger_info(&mut ledger_info);
        // The default `instructionLeeway` is 0 (go-stellar-sdk v0.8.0), so the default adjustment stands.
        let adjustment = SimulationAdjustmentConfig::default_adjustment();
        let auth_mode = || {
            if recording {
                RecordingInvocationAuthMode::recording(true, false)
            } else {
                RecordingInvocationAuthMode::Enforcing(invoke.auth.to_vec())
            }
        };
        let seed: [u8; 32] = rand::random();
        let cpu = network_config.tx_max_instructions as u64;
        let mem = u64::from(network_config.tx_memory_limit);
        if lift_shadow {
            let limits = (cpu, mem, (LIFT_INSTRUCTIONS as u64) * CPU_SHADOW_FACTOR, u64::from(LIFT_MEMORY) * MEMORY_SHADOW_FACTOR);
            let pass = shadow_pass(snapshot.clone(), &network_config, limits, &ledger_info, &invoke.host_function, auth_mode(), &source, seed)?;
            if let Some(e) = snapshot.failure.borrow_mut().take() {
                return Err(e);
            }
            if snapshot.moved.get() {
                known = snapshot.entries.borrow().keys().cloned().collect();
                continue;
            }
            let mut out = json!({
                "ok": pass.error.is_none(), "mode": "lift-shadow", "instructions": pass.instructions, "memory_bytes": pass.memory,
                "ledger": ledger, "protocol": protocol, "close_time": close_time,
                "limits": {"instructions": cpu, "memory_bytes": mem, "network": network_limits},
                "shadow": pass.shadow, "auth_mode": if recording { "record" } else { "enforce" },
                "host": format!("soroban-env-host {} / soroban-simulation 30.0.0", soroban_env_host::VERSION.pkg),
                "attempts": attempt, "ledger_entries_fetched": snapshot.fetched.get(), "diagnostic_events": pass.diagnostic_events.len(),
            });
            if let Some(e) = pass.error {
                out["error"] = json!(e);
                let tail = &pass.diagnostic_events[pass.diagnostic_events.len().saturating_sub(TAIL)..];
                out["last_diagnostic_events"] = serde_json::to_value(tail).map_err(|e| e.to_string())?;
            }
            return Ok(out);
        }
        let result = simulate_invoke_host_function_op(
            snapshot.clone(),
            &network_config,
            &adjustment,
            &ledger_info,
            invoke.host_function.clone(),
            auth_mode(),
            &source,
            seed,
            true, // --preflight-enable-debug defaults to true
        );
        if let Some(e) = snapshot.failure.borrow_mut().take() {
            return Err(e);
        }
        if snapshot.moved.get() {
            known = snapshot.entries.borrow().keys().cloned().collect();
            continue;
        }
        let result = result.map_err(|e| format!("{e:?}"))?;
        // The shadow figures: the same invocation again, with the budget create_budget builds from this config.
        let limits = (cpu, mem, cpu.saturating_mul(CPU_SHADOW_FACTOR), mem.saturating_mul(MEMORY_SHADOW_FACTOR));
        let pass = shadow_pass(snapshot.clone(), &network_config, limits, &ledger_info, &invoke.host_function, auth_mode(), &source, seed)?;
        if let Some(e) = snapshot.failure.borrow_mut().take() {
            return Err(e);
        }
        if snapshot.moved.get() {
            known = snapshot.entries.borrow().keys().cloned().collect();
            continue;
        }
        let mut shadow = pass.shadow;
        shadow["same_main_figures"] = json!(pass.instructions == result.simulated_instructions as u64
            && pass.memory == u64::from(result.simulated_memory)
            && pass.error.is_none() == result.invoke_result.is_ok());
        shadow["pass"] = json!({"instructions": pass.instructions, "memory_bytes": pass.memory, "error": pass.error});

        let mut out = json!({
            "ok": result.invoke_result.is_ok(),
            "mode": if lift { "lift" } else { "default" },
            "instructions": result.simulated_instructions,
            "memory_bytes": result.simulated_memory,
            "ledger": ledger,
            "protocol": protocol,
            "close_time": close_time,
            "limits": {
                "instructions": network_config.tx_max_instructions,
                "memory_bytes": network_config.tx_memory_limit,
                // Budget::try_from_configs_with_shadow_limits, as NetworkConfig::create_budget sets them
                "shadow_instructions": (network_config.tx_max_instructions as u64).saturating_mul(10),
                "shadow_memory_bytes": u64::from(network_config.tx_memory_limit).saturating_mul(2),
                "network": network_limits,
            },
            "auth_mode": if recording { "record" } else { "enforce" },
            "host": format!("soroban-env-host {} / soroban-simulation 30.0.0", soroban_env_host::VERSION.pkg),
            "attempts": attempt,
            "ledger_entries_fetched": snapshot.fetched.get(),
            "diagnostic_events": result.diagnostic_events.len(),
            "shadow": shadow,
        });
        match &result.invoke_result {
            Ok(value) => {
                let data = result.transaction_data.as_ref().ok_or("no transaction data for a successful simulation")?;
                let r = &data.resources;
                let events: usize = result.contract_events.iter().map(xdr_len).sum();
                out["adjusted"] = json!({
                    "instructions": r.instructions,
                    "disk_read_bytes": r.disk_read_bytes,
                    "write_bytes": r.write_bytes,
                    "footprint_read_only": r.footprint.read_only.len(),
                    "footprint_read_write": r.footprint.read_write.len(),
                    "archived_entries": match &data.ext {
                        SorobanTransactionDataExt::V1(v) => v.archived_soroban_entries.len(),
                        SorobanTransactionDataExt::V0 => 0,
                    },
                });
                out["min_resource_fee"] = json!(data.resource_fee);
                out["contract_events"] = json!({
                    "count": result.contract_events.len(),
                    "xdr_bytes": events,
                    "with_return_value_bytes": events + xdr_len(value),
                });
                out["return_value"] = json!(to_b64(value));
                out["transaction_data"] = json!(to_b64(data));
                out["auth"] = json!(result.auth.iter().map(to_b64).collect::<Vec<_>>());
                // A declared instruction count above the network's maximum is refused at submission, so with --lift the
                // envelope declares at most the maximum (its fee stays the one computed for the uncapped count). In the
                // default mode it is left as the RPC returns it.
                let max_instructions = if lift { network_instructions } else { u32::MAX };
                out["assembled_envelope"] = json!(assemble(&envelope, data, &result.auth, recording, max_instructions));
                out["assembled_instructions"] = json!(r.instructions.min(max_instructions));
            }
            Err(e) => {
                out["error"] = json!(format!("{:?}", e.error));
                out["error_debug"] = json!(format!("{e:?}"));
                let tail = &result.diagnostic_events[result.diagnostic_events.len().saturating_sub(TAIL)..];
                out["last_diagnostic_events"] = serde_json::to_value(tail).map_err(|e| e.to_string())?;
            }
        }
        return Ok(out);
    }
    Err(format!("the node's ledger moved during each of {ATTEMPTS} attempts to read every entry at one ledger"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || run(&args))
        .expect("simulation thread")
        .join()
        .unwrap_or_else(|_| Err("panic during simulation".into()));
    match out {
        Ok(v) => println!("{}", serde_json::to_string_pretty(&v).expect("JSON")),
        Err(e) => {
            println!("{}", json!({ "ok": false, "error": e }));
            std::process::exit(2);
        }
    }
}
