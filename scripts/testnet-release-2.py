#!/usr/bin/env python3
"""Testnet only: release v0.2.0-rc.2 on the deployment of scripts/testnet-release.py. Mode comet deploys an Etesia Comet pool
of USDC and XLM (with one USDC payment to etesia-admin for its USDC side); mode provider moves the pricing provider to the
release 2 code; mode upgrade moves the vault to the release 2 code, migrates it to schema 2 with the release 2 configuration
and compares its state before and after; mode defindex deploys the DeFindex adapter, creates a DeFindex vault on the official
testnet factory with the adapter as its only strategy, binds the adapter, deposits and invests. The code is uploaded from the
release assets in artifacts/local/release-v0.2.0-rc.2/, never from a local build; each file's SHA-256 must equal its line in
deploy/releases/SHA256SUMS, and the upgraded or deployed instances must run exactly that hash.
Run from the vault root: python3 scripts/testnet-release-2.py <comet|provider|upgrade|defindex|manifest|status> [--yes].

Without --yes a mode prints its plan and sends nothing. The step framework, state file, command log and receipts are
those of scripts/testnet-stack.py (step keys r2_*): a step's hashes are saved before inclusion is checked, and a rerun
checks them instead of sending again. With ETESIA_TESTNET_INSTANCE set (see testnet-stack.py) the adapter, executor, DeFindex
names and manifest are the instance's, the Comet pool is the flagship's (mode comet refuses), and the manifest names the
release each contract runs.
"""
from fractions import Fraction
import hashlib
import importlib.util
import json
from pathlib import Path
import sys

spec = importlib.util.spec_from_file_location("testnet_release", Path(__file__).resolve().parent / "testnet-release.py")
r1 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(r1)  # its __main__ guard keeps its main from running
stack = r1.stack  # the stack module r1 loaded: one state dictionary for the steps of both scripts
state, view, CliError, ADMIN, S, INSTANCE = stack.state, stack.view, stack.CliError, stack.ADMIN, stack.S, stack.INSTANCE

RELEASE, COMMIT = "v0.2.0-rc.2", "7ad422621c7b35cb500343413c709d8165be5a15"
r1.RELEASE, r1.ASSETS = RELEASE, stack.OUT / f"release-{RELEASE}"  # read by r1's listed, file_hash, asset_row, upload and deployment
FLAGSHIP = stack.ROOT / "deploy/testnet/t3-vault-r2.json"  # an instance reads the flagship's Comet record from it
OUTPUT = stack.ROOT / INSTANCE["manifests"]["release_2"] if INSTANCE else FLAGSHIP  # the release 1 manifest r1.OUTPUT is read for its hash, never written
USAGE = "usage: testnet-release-2.py <comet|provider|upgrade|defindex|manifest|status> [--yes]"
MODES = ("upgrade", "defindex") if INSTANCE else ("comet", "provider", "upgrade", "defindex")  # an instance uses the flagship's Comet pool and upgrades its provider later (testnet-rehearsal.py pricing)
PRICING_WASM, VAULT_WASM, ADAPTER_WASM = "etesia-pricing.wasm", "etesia-vault.wasm", "etesia-defindex-adapter.wasm"
ADMIN_ADDRESS, PROVIDER, VAULT, USDC, XLM, DEPOSITOR = r1.ADMIN_ADDRESS, r1.PROVIDER, r1.VAULT, r1.USDC, r1.XLM, r1.DEPOSITOR
EXECUTOR = INSTANCE["identities"]["executor"]["name"] if INSTANCE else "etesia-executor"  # the DeFindex Rebalance Manager
stack.EXPECTED[EXECUTOR] = r1.EXECUTOR  # read by the key check
COMET_ALIAS, ADAPTER_ALIAS = "etesia-t3-comet-usdc-xlm", INSTANCE["aliases"]["adapter"]["alias"] if INSTANCE else "etesia-adapter-r2"  # deployed by etesia-admin at salt sha256(alias)
COMET_USDC, COMET_WEIGHTS, COMET_FEE = 200 * S, ["5000000", "5000000"], "30000"  # 50:50, 0.3%; the XLM side follows the feed
FRESH = 600  # seconds: the feed round the Comet pool is seeded from
MAX_HEALTH_BPS = 17_500
AQUA_ROUTER = "CBCFTQSPDBAIZ6R6PJQKSQWKNKWH2QIV3I4J72SHWBIK3ADRRAM5A6GD"
AQUA_HASHES = ["9ac7a9cde23ac2ada11105eeaa42e43c2ea8332ca0aa8f41f58d7160274d718e", "b2e02fcfca6c96f8ad5cbd84e7784a777b36d9c96a2459402c4f458462aab7f0"]
AQUA_POOLS = [[[USDC, XLM], h] for h in AQUA_HASHES]
assert r1.raw(USDC) < r1.raw(XLM), "an Aquarius token set must be in ascending order of contract id bytes"
ALLOWANCE, ALLOWANCE_LEDGERS = 1000, 500_000  # carried across the upgrade by the comparison
DFX_FACTORY = "CDSCWE4GLNBYYTES2OCYDFQA2LLY4RBIAX6ZI32VSUXD7GO6HRPO4A32"  # the official DeFindex testnet factory
DFX_FACTORY_CODE, DFX_VAULT_CODE = "baba1e5e12e7f83b49f6f2b6b17f7bc672e38c08dca74f77d66d569c522cfec8", "f345228dca59c6605789620e9ec62ff4847a0927c33dac7581a955fe746016be"
# The testnet DeFindex vault code (f345228d) traps in its constructor on a name longer than 20 characters (found by simulation of the factory call).
DFX_NAME, DFX_SYMBOL, DFX_STRATEGY = (INSTANCE["defindex"][k] for k in ("name", "symbol", "strategy")) if INSTANCE else ("Etesia via DeFindex", "etDFX", "Etesia vault")
DFX_DEPOSIT = 5 * S
ROLE_VIEWS = {"0": "get_emergency_manager", "1": "get_fee_receiver", "2": "get_manager", "3": "get_rebalance_manager"}


def feed():
    """The external feed's last USDC and XLM rounds, and the latest ledger."""
    ledger, now = stack.latest()
    return {"USDC": view(r1.EXTERNAL, "lastprice", asset={"Other": "USDC"}), "XLM": view(r1.EXTERNAL, "lastprice", asset={"Other": "XLM"}),
            "ledger": ledger, "close_time": now}


def fresh(r):
    return bool(r["USDC"] and r["XLM"]) and r["USDC"]["timestamp"] == r["XLM"]["timestamp"] and r["close_time"] - r["USDC"]["timestamp"] <= FRESH


def comet_xlm(r):
    return COMET_USDC * int(r["USDC"]["price"]) // int(r["XLM"]["price"])


def comet_tokens():
    """get_tokens(); None while the pool is not deployed or not initialised (get_tokens traps then)."""
    if stack.executable(COMET)[0] is None:
        return None
    try:
        return view(COMET, "get_tokens")
    except CliError:
        return None


def admin_usdc():
    return stack.balance(ADMIN_ADDRESS, r1.USDC_CLASSIC)


def paid():
    # After init the admin holds less than the USDC side again: a rerun must not pay when the step was skipped.
    return comet_tokens() is not None or (isinstance(held := admin_usdc(), int) and held >= COMET_USDC)


def comet_steps():
    liquidity = stack.EXPECTED[stack.LIQUIDITY]
    pay = {"key": "r2_pay_admin_usdc", "signer": stack.LIQUIDITY, "optional": True, "effect": paid,
           "text": f"tx new payment {stack.units(COMET_USDC)} USDC to {ADMIN} {ADMIN_ADDRESS}, only if the Comet pool is not initialised and {ADMIN} holds less "
                   f"than {stack.units(COMET_USDC)}; balances now: {stack.LIQUIDITY} {stack.shown(stack.balance(liquidity, r1.USDC_CLASSIC))}, {ADMIN} {stack.shown(admin_usdc())} USDC",
           "inputs": lambda: {"to": ADMIN_ADDRESS, "asset": r1.USDC_CLASSIC, "amount": COMET_USDC},
           "run": lambda i: (None, stack.command(["tx", "new", "payment", "--source-account", stack.LIQUIDITY, "--destination", i["to"],
                                                  "--asset", i["asset"], "--amount", str(i["amount"]), "--network", "testnet"])[1])}

    def init_inputs():
        r = feed()
        if not fresh(r):
            sys.exit(f"r2_comet_init: the feed rounds {r} are not one round at most {FRESH} s old; nothing sent")
        return {"contract": COMET, "round": r, "args": {"controller": ADMIN_ADDRESS, "tokens": [USDC, XLM], "weights": COMET_WEIGHTS,
                                                         "balances": [str(COMET_USDC), str(comet_xlm(r))], "swap_fee": COMET_FEE}}

    def init_after():
        record = state["r2_comet_init"]
        if "after" not in record:
            r = feed()
            balances = {t: int(view(COMET, "get_balance", token=t)) for t in (USDC, XLM)}
            pool, mark = Fraction(balances[USDC], balances[XLM]), Fraction(int(r["XLM"]["price"]), int(r["USDC"]["price"]))
            record["after"] = {"controller": view(COMET, "get_controller"), "tokens": view(COMET, "get_tokens"), "balances": balances,
                               "swap_fee": view(COMET, "get_swap_fee"), "round": r,
                               "xlm_in_usdc": {"pool": float(pool), "feed": float(mark), "difference_bps": float((pool / mark - 1) * 10_000)}}
            stack.save()
        a = record["after"]
        print("comet", json.dumps(a, indent=2), flush=True)
        if a["controller"] != ADMIN_ADDRESS or abs(a["xlm_in_usdc"]["difference_bps"]) > 100:
            sys.exit(f"r2_comet_init: controller {a['controller']}, pool price of XLM {a['xlm_in_usdc']['difference_bps']:.2f} bps from the feed's (at most 100)")
    r = feed()
    side = f"{stack.units(comet_xlm(r))} XLM (at the feed round now: USDC {r['USDC']}, XLM {r['XLM']}; re-read when sent)" if fresh(r) else "? XLM (no fresh round now)"
    return [pay, stack.deployment("r2_comet_deploy", COMET_ALIAS, "comet", {}),
            {"key": "r2_comet_init", "signer": ADMIN, "effect": lambda: comet_tokens() is not None, "inputs": init_inputs, "after": init_after,
             "run": lambda i: stack.invoke(COMET, "init", source=ADMIN, **i["args"]),
             "text": f"{COMET} init controller {ADMIN_ADDRESS}, tokens [USDC {USDC}, XLM {XLM}], balances {stack.units(COMET_USDC)} USDC and {side}, "
                     f"weights {COMET_WEIGHTS}, swap_fee {COMET_FEE}"}]


def comet_checks():
    r, initialised = feed(), comet_tokens() is not None
    xlm, source = stack.balance(ADMIN_ADDRESS, "native"), stack.balance(stack.EXPECTED[stack.LIQUIDITY], r1.USDC_CLASSIC)
    need = comet_xlm(r) + 100 * S if fresh(r) else None
    pending = "r2_pay_admin_usdc" not in state and not paid()
    return [(f"feed {r1.EXTERNAL} lastprice USDC {r['USDC']}, XLM {r['XLM']} at close time {r['close_time']}: one round, at most {FRESH} s old", initialised or fresh(r)),
            (f"{ADMIN} holds {stack.shown(xlm)} XLM; the XLM side + 100 needs {stack.units(need) if need else '?'}" + ("; the pool is initialised" if initialised else ""),
             initialised or (need is not None and isinstance(xlm, int) and xlm >= need)),
            (f"{stack.LIQUIDITY} holds {stack.shown(source)} USDC; the payment step needs {stack.units(COMET_USDC * pending)}",
             not pending or (isinstance(source, int) and source >= COMET_USDC))]


def provider_reads():
    return {**{k: view(PROVIDER, k) for k in ("config", "authority", "locked", "schema_version")}, "executable": stack.executable(PROVIDER)[0], "ledger": stack.latest()[0]}


def provider_steps():
    digest = r1.listed(PRICING_WASM)

    def after():
        record = state["r2_provider_upgrade"]
        if "after" not in record:
            record["after"] = provider_reads()
            stack.save()
        b, a = record["before"], record["after"]
        expected = {**{k: b[k] for k in ("config", "authority", "locked")}, "schema_version": 1, "executable": digest}
        if problems := [f"{k}: before {b[k]}, after {a[k]}, expected {v}" for k, v in expected.items() if a[k] != v]:
            sys.exit(f"r2_provider_upgrade: the provider reads differ: {problems}")
    return [r1.upload("r2_pricing_upload", PRICING_WASM),
            {"key": "r2_provider_upgrade", "signer": ADMIN, "effect": lambda: stack.executable(PROVIDER)[0] == digest, "after": after,
             "inputs": lambda: {"contract": PROVIDER, "args": {"new_wasm_hash": digest}, "before": provider_reads()},
             "run": lambda i: stack.invoke(PROVIDER, "upgrade", source=ADMIN, **i["args"]),
             "text": f"{PROVIDER} upgrade new_wasm_hash {digest} ({PRICING_WASM}); reads config, authority, locked, schema_version and the code before and after"}]


def provider_marks():
    """The provider's marks against the feeds, read and judged as testnet-release.py's provider_marks; saved under r2_provider_marks."""
    for _ in range(2):  # a feed round may land between the two reads
        marks = {s: view(PROVIDER, "mark", asset=a) for s, a in (("tAQUA", r1.TAQUA), ("tRESERVE", r1.TRESERVE), ("XLM", XLM))}
        mark_feed = view(r1.STAND_IN["contract"], "lastprice", asset=r1.STAND_IN["asset"])
        if marks["tAQUA"]["timestamp"] == mark_feed["timestamp"]:
            break
    record = {"marks": marks, "feed": mark_feed, "ledger": stack.latest()[0]}
    print("provider marks", json.dumps(record, indent=2), flush=True)
    if not (int(marks["tRESERVE"]["price"]) == 10**12 and int(marks["XLM"]["price"]) > 0 and marks["tAQUA"]["timestamp"] == mark_feed["timestamp"]
            and int(marks["tAQUA"]["price"]) == int(mark_feed["price"]) // 100):
        sys.exit("provider marks differ from the feeds")
    state["r2_provider_marks"] = record
    stack.save()


def config_2():
    c = r1.VAULT_CONFIG
    return {**c, "max_health_bps": MAX_HEALTH_BPS, "route_contracts": [*c["route_contracts"], COMET], "aqua_pools": AQUA_POOLS}


def target():
    """The stored target; None when there is none (the view refuses with Error::Target, #15)."""
    try:
        return view(VAULT, "target")
    except CliError as error:
        if "Error(Contract, #15)" in str(error):
            return None
        raise


def vault_reads():
    d = stack.EXPECTED[DEPOSITOR]
    return {**{k: view(VAULT, k) for k in ("config", "state", "schema_version", "locked", "authority", "pending_change", "total_supply", "total_assets")},
            "target": target(), "shares": {name: view(VAULT, "balance", id=a) for name, a in (("vault", VAULT), (ADMIN, ADMIN_ADDRESS), (DEPOSITOR, d))},
            "allowance": view(VAULT, "allowance", **{"from": d, "spender": ADMIN_ADDRESS}),
            "tokens": {a["address"]: view(a["address"], "balance", id=VAULT) for a in r1.ORDER},
            "positions": view(r1.POOL, "get_positions", address=VAULT), "executable": stack.executable(VAULT)[0], "ledger": stack.latest()[0]}


def snapshot(key):
    """The vault's state, saved once under `key`; a rerun never overwrites it."""
    if key not in state:
        state[key] = vault_reads()
        stack.save()
    return state[key]


def aqua_pools():
    return view(AQUA_ROUTER, "get_pools", tokens=[USDC, XLM])


def upgrade_steps():
    d, digest = stack.EXPECTED[DEPOSITOR], r1.listed(VAULT_WASM)
    allowance = lambda: int(view(VAULT, "allowance", **{"from": d, "spender": ADMIN_ADDRESS}))

    def upgrade_inputs():
        snapshot("r2_before")  # after r2_allowance, before the first transaction that changes the vault's code or configuration
        return {"contract": VAULT, "args": {"new_wasm_hash": digest}}

    def upgrade_after():
        record = state["r2_vault_upgrade"]
        if "after" not in record:
            try:
                refusal = f"answered {json.dumps(view(VAULT, 'config'))}"
            except CliError as error:
                refusal = "refused: " + str(error).strip().splitlines()[-1]
            record["after"] = {"executable": stack.executable(VAULT)[0], "schema_version": view(VAULT, "schema_version"), "authority": view(VAULT, "authority"),
                               "config": refusal, "ledger": stack.latest()[0]}
            stack.save()
        a = record["after"]
        print("after the upgrade", json.dumps(a, indent=2), flush=True)
        if (a["executable"], a["schema_version"], a["authority"]) != (digest, 1, ADMIN_ADDRESS) or not a["config"].startswith("refused"):
            sys.exit(f"r2_vault_upgrade: expected code {digest}, schema_version 1, authority {ADMIN_ADDRESS} and config() refused")

    def migrate_run(i):
        try:
            view(VAULT, "migrate", **i["args"])
        except CliError as error:
            sys.exit(f"r2_vault_migrate: the simulation (--send=no) failed; nothing sent:\n{error}")
        return stack.invoke(VAULT, "migrate", source=ADMIN, **i["args"])

    def migrate_after():
        a = snapshot("r2_after")
        if (a["schema_version"], a["config"], a["target"]) != (2, config_2(), None):
            sys.exit(f"r2_vault_migrate: after the migration schema_version {a['schema_version']}, config "
                     f"{'equal to' if a['config'] == config_2() else 'not equal to'} the release 2 configuration, target {a['target']}")
    return [{"key": "r2_allowance", "signer": DEPOSITOR, "optional": True, "effect": lambda: "r2_before" in state or allowance() > 0,
             "inputs": lambda: {"contract": VAULT, "args": {"from": d, "spender": ADMIN_ADDRESS, "amount": ALLOWANCE, "expiration_ledger": stack.latest()[0] + ALLOWANCE_LEDGERS}},
             "run": lambda i: stack.invoke(VAULT, "approve", source=DEPOSITOR, **i["args"]),
             "text": f"{VAULT} approve from {DEPOSITOR} {d}, spender {ADMIN} {ADMIN_ADDRESS}, amount {ALLOWANCE}, expiration_ledger latest + {ALLOWANCE_LEDGERS}; "
                     f"only if the allowance reads 0 and r2_before is not saved"},
            r1.upload("r2_vault_upload", VAULT_WASM),
            {"key": "r2_vault_upgrade", "signer": ADMIN, "effect": lambda: stack.executable(VAULT)[0] == digest, "inputs": upgrade_inputs, "after": upgrade_after,
             "run": lambda i: stack.invoke(VAULT, "upgrade", source=ADMIN, **i["args"]),
             "text": f"{VAULT} upgrade new_wasm_hash {digest} ({VAULT_WASM}), after the vault's state is saved under r2_before"},
            {"key": "r2_vault_migrate", "signer": ADMIN, "effect": lambda: view(VAULT, "schema_version") == 2, "after": migrate_after, "run": migrate_run,
             "inputs": lambda: {"contract": VAULT, "args": {"config": config_2()}, "aqua_router_pools": aqua_pools()},
             "text": f"{VAULT} migrate, sent only if its simulation (--send=no) succeeds; config {json.dumps(config_2(), separators=(',', ':'))}"}]


def upgrade_checks():
    deployed = stack.executable(VAULT)[0] is not None
    schema, locked, authority = (view(VAULT, k) for k in ("schema_version", "locked", "authority")) if deployed else ("not deployed",) * 3
    pools, tokens, positions = aqua_pools(), comet_tokens(), view(r1.POOL, "get_positions", address=VAULT)
    balances = {t: int(view(COMET, "get_balance", token=t)) for t in tokens or []}
    return [r1.asset_row(VAULT_WASM),
            (f"vault schema_version() {schema}, locked() {locked}, authority() {authority}; expected 1 (2 once migrated), false, {ADMIN_ADDRESS}",
             schema in (1, 2) and locked is False and authority == ADMIN_ADDRESS),
            (f"Aquarius router {AQUA_ROUTER} get_pools([USDC, XLM]) {pools}; expected exactly the keys {AQUA_HASHES}", sorted(pools) == sorted(AQUA_HASHES)),
            (f"Comet pool {COMET} get_tokens() {tokens}, get_balance {balances}; expected initialised with USDC and XLM",
             sorted(tokens or []) == sorted([USDC, XLM]) and all(v > 0 for v in balances.values())),
            (f"Blend pool {r1.POOL} get_positions(vault) liabilities {positions['liabilities']}; expected none", not positions["liabilities"])]


def compare():
    """r2_before against r2_after, as a table saved under r2_comparison; exit non-zero if a row is not as expected."""
    b, a, digest = state["r2_before"], state["r2_after"], r1.listed(VAULT_WASM)
    changed = {"max_health_bps": MAX_HEALTH_BPS, "route_contracts": [*b["config"]["route_contracts"], COMET], "aqua_pools": AQUA_POOLS}
    rows = [(k, b[k], a[k], "equal", a[k] == b[k]) for k in ("locked", "authority", "pending_change", "total_supply", "allowance", "positions")]
    rows += [(f"{group} {k}", b[group][k], a[group].get(k), "equal", a[group].get(k) == v) for group in ("shares", "tokens") for k, v in b[group].items()]
    rows += [(f"state.{k}", v, a["state"][k], "equal", a["state"][k] == v) for k, v in b["state"].items() if k != "version"]
    rows += [("schema_version", b["schema_version"], a["schema_version"], "1 to 2", (b["schema_version"], a["schema_version"]) == (1, 2)),
             ("state.version", b["state"]["version"], a["state"]["version"], "plus one", a["state"]["version"] == b["state"]["version"] + 1),
             ("config", {k: b["config"].get(k) for k in changed}, {k: a["config"].get(k) for k in changed}, "before plus exactly these three changes",
              a["config"] == {**b["config"], **changed}),
             ("target", b["target"], a["target"], "absent after", a["target"] is None),
             ("executable", b["executable"], a["executable"], f"the listed hash {digest}", a["executable"] == digest)]
    for name, before, after, expected, ok in rows:
        print(f"  {'ok' if ok else 'NOT AS EXPECTED'}: {name} ({expected}): before {json.dumps(before)}, after {json.dumps(after)}")
    recorded = {k: [b[k], a[k]] for k in ("total_assets", "ledger")}
    print(f"  recorded, not judged: total_assets {recorded['total_assets']}, ledgers {recorded['ledger']}", flush=True)
    state["r2_comparison"] = {"rows": [{"name": n, "before": x, "after": y, "expected": e, "ok": ok} for n, x, y, e, ok in rows], "recorded": recorded}
    stack.save()
    if not all(ok for *_, ok in rows):
        sys.exit("the comparison of the vault before and after the upgrade has rows not as expected")


def dfx():
    """The DeFindex vault: the return value of r2_defindex_create; None before."""
    return state.get("r2_defindex_create", {}).get("returned")


def adapter_parent():
    """parent(); None while the adapter is not deployed or not bound (parent() refuses then)."""
    try:
        return view(ADAPTER, "parent")
    except CliError:
        return None


def adapter_balance():
    try:
        return int(view(ADAPTER, "balance", **{"from": dfx()}))
    except CliError:
        return 0


def adapter_check():
    try:
        parent = f"answered {view(ADAPTER, 'parent')}"
    except CliError as error:
        parent = "refused: " + str(error).strip().splitlines()[-1]
    reads = {"asset": view(ADAPTER, "asset"), "vault": view(ADAPTER, "vault"), "parent": parent}
    if reads["asset"] != USDC or reads["vault"] != VAULT or "Error(Contract, #401)" not in parent:
        sys.exit(f"adapter reads differ: {reads}; expected asset {USDC}, vault {VAULT}, parent() refused with NotInitialized (#401)")
    return {**reads, "ledger": stack.latest()[0]}


def defindex_steps():
    d = stack.EXPECTED[DEPOSITOR]
    create_args = {"roles": {"0": r1.GUARDIAN, "1": r1.VAULT_CONFIG["fees"]["recipient"], "2": ADMIN_ADDRESS, "3": r1.EXECUTOR}, "vault_fee": 0,
                   "assets": [{"address": USDC, "strategies": [{"address": ADAPTER, "name": DFX_STRATEGY, "paused": False}]}],
                   "soroswap_router": r1.ROUTER, "name_symbol": {"name": DFX_NAME, "symbol": DFX_SYMBOL}, "upgradable": "true"}

    def create_after():
        record = state["r2_defindex_create"]
        v = record.get("returned")
        if v is None:
            sys.exit(f"r2_defindex_create: no vault address returned; see the receipts in {stack.RECEIPTS}")
        if "after" not in record:
            record["after"] = {"executable": stack.executable(v)[0], "assets": view(v, "get_assets"), "fees": view(v, "get_fees"),
                               "roles": {r: view(v, m) for r, m in ROLE_VIEWS.items()}, "ledger": stack.latest()[0]}
            stack.save()
        a = record["after"]
        print("DeFindex vault", v, json.dumps(a, indent=2), flush=True)
        if a["executable"] != DFX_VAULT_CODE or a["assets"] != create_args["assets"] or a["roles"] != create_args["roles"] or a["fees"][0] != 0:
            sys.exit(f"r2_defindex_create: the DeFindex vault's reads differ from the call's parameters (code expected {DFX_VAULT_CODE}, vault fee 0)")

    def bind_after():
        if adapter_parent() != dfx():
            sys.exit(f"r2_adapter_bind: parent() reads {adapter_parent()}, expected {dfx()}")

    def deposit_after():
        record = state["r2_defindex_deposit"]
        if "after" not in record:
            record["after"] = {"shares": view(dfx(), "balance", id=d), "idle_usdc": view(dfx(), "fetch_total_managed_funds")[0]["idle_amount"], "ledger": stack.latest()[0]}
            stack.save()
        print("DeFindex deposit", json.dumps(record["after"], indent=2), flush=True)

    def invest_after():
        record = state["r2_defindex_invest"]
        if "after" not in record:
            record["after"] = {"strategies": [s["address"] for a in view(dfx(), "get_assets") for s in a["strategies"]], "parent": adapter_parent(),
                               "adapter_balance": adapter_balance(), "vault_shares_of_adapter": view(VAULT, "balance", id=ADAPTER), "ledger": stack.latest()[0]}
            stack.save()
        a = record["after"]
        print("DeFindex invest", json.dumps(a, indent=2), flush=True)
        if a["strategies"] != [ADAPTER] or a["parent"] != dfx() or a["adapter_balance"] <= 0:
            sys.exit("r2_defindex_invest: expected the strategy list [adapter], the adapter's parent the DeFindex vault and its balance above zero")
    create = stack.call("r2_defindex_create", ADMIN, DFX_FACTORY, "create_defindex_vault", create_args, None, create_after)
    bind = stack.call("r2_adapter_bind", ADMIN, ADAPTER, "bind", lambda: {"parent": dfx()}, lambda: dfx() is not None and adapter_parent() == dfx(), bind_after)
    bind["text"] = f"{ADAPTER} bind parent = the DeFindex vault {dfx() or '(the return value of r2_defindex_create)'}"
    deposit_args = {"amounts_desired": [str(DFX_DEPOSIT)], "amounts_min": [str(DFX_DEPOSIT)], "from": d, "invest": "false"}
    deposit = stack.call("r2_defindex_deposit", DEPOSITOR, dfx, "deposit", deposit_args, lambda: dfx() is not None and int(view(dfx(), "balance", id=d)) > 0, deposit_after)
    deposit["text"] = f"{dfx() or '<DeFindex vault>'} deposit {json.dumps(deposit_args, separators=(',', ':'))}"
    invest_args = {"caller": r1.EXECUTOR, "instructions": [{"Invest": [ADAPTER, str(DFX_DEPOSIT)]}]}
    invest = stack.call("r2_defindex_invest", EXECUTOR, dfx, "rebalance", invest_args, lambda: dfx() is not None and adapter_balance() > 0, invest_after)
    invest["text"] = f"{dfx() or '<DeFindex vault>'} rebalance {json.dumps(invest_args, separators=(',', ':'))}"
    return [r1.upload("r2_adapter_upload", ADAPTER_WASM),
            r1.deployment("r2_adapter_deploy", ADAPTER_ALIAS, ADAPTER, ADAPTER_WASM, {"asset": USDC, "init_args": [{"address": VAULT}]}, adapter_check),
            create, bind, deposit, invest]


def defindex_checks():
    d, deposited = stack.EXPECTED[DEPOSITOR], "transactions" in state.get("r2_defindex_deposit", {})
    code, wasm, held = stack.executable(DFX_FACTORY)[0], view(DFX_FACTORY, "vault_wasm_hash"), stack.balance(d, r1.USDC_CLASSIC)
    schema = view(VAULT, "schema_version") if stack.executable(VAULT)[0] is not None else "not deployed"
    return [r1.asset_row(ADAPTER_WASM),
            (f"DeFindex factory {DFX_FACTORY} code {code}, expected {DFX_FACTORY_CODE}", code == DFX_FACTORY_CODE),
            (f"factory vault_wasm_hash() {wasm}, expected {DFX_VAULT_CODE}", wasm == DFX_VAULT_CODE),
            (f"vault schema_version() {schema}, expected 2 (mode upgrade complete)", schema == 2),
            (f"{DEPOSITOR} holds {stack.shown(held)} USDC; the deposit needs {stack.units(DFX_DEPOSIT)}" + ("; the deposit is done" if deposited else ""),
             deposited or (isinstance(held, int) and held >= DFX_DEPOSIT))]


stack.BUILDERS.update(comet=comet_steps, provider=provider_steps, upgrade=upgrade_steps, defindex=defindex_steps)
stack.CHECKS.update(comet=comet_checks, provider=lambda: [r1.asset_row(PRICING_WASM)], upgrade=upgrade_checks, defindex=defindex_checks)
stack.FINISH.update(provider=provider_marks, upgrade=compare)
stack.DEPENDS.update(comet=[], provider=[], upgrade=[] if INSTANCE else ["comet"], defindex=["upgrade"])  # an instance's upgrade_checks read the shared pool


def pools_of(entries):
    """aqua_pools as [[token, token], hash] from a two-element list or a {"tokens", "hash"} object; any other form fails the run."""
    def entry(e):
        if isinstance(e, list) and len(e) == 2:
            return [e[0], e[1]]
        if isinstance(e, dict) and set(e) == {"tokens", "hash"}:
            return [e["tokens"], e["hash"]]
        sys.exit(f"aqua_pools: an entry in an unexpected form: {json.dumps(e)}")
    return [entry(e) for e in entries]


def tag_of(code, name):
    """The release whose SHA256SUMS line for `name` is `code`; None when no line is."""
    return next((path.split("/")[0] for digest, path in (line.split()[:2] for line in r1.SUMS.read_text().splitlines() if line.strip())
                 if digest == code and path.endswith("/" + name)), None)


def manifest(yes):
    print(f"plan: no transaction; reads back the provider, the vault, the adapter, the DeFindex vault and the code hash of every contract they use, and writes {OUTPUT.relative_to(stack.ROOT)}")
    listed, code_of, v, route = r1.listed, lambda c: stack.executable(c)[0], dfx(), config_2()["route_contracts"]
    if INSTANCE and None in (code_of(PROVIDER), code_of(VAULT)):
        print(f"NOT READY: provider {PROVIDER} code {code_of(PROVIDER)}, vault {VAULT} code {code_of(VAULT)}; both must be deployed")
        if yes:
            sys.exit("refuse: not every row is ready; nothing written")
        return print("nothing written; rerun with --yes to write")
    # An instance's code may be any release listed for the file (after a later upgrade); the flagship's is release 2's.
    ran = (lambda code, name: tag_of(code, name) is not None) if INSTANCE else (lambda code, name: code == listed(name))
    expect = (lambda name: f"a hash listed for {name} in SHA256SUMS") if INSTANCE else listed
    provider_config, vault_config, schema = view(PROVIDER, "config"), view(VAULT, "config"), view(VAULT, "schema_version")
    if "aqua_pools" in vault_config:
        vault_config["aqua_pools"] = pools_of(vault_config["aqua_pools"])
    pool_set = lambda c: sorted((tuple(t), h) for t, h in c.get("aqua_pools", []))
    differ = [k for k in {**vault_config, **config_2()} if k not in ("aqua_pools", *["fees"] * bool(INSTANCE)) and vault_config.get(k) != config_2().get(k)] + ["aqua_pools"] * (pool_set(vault_config) != pool_set(config_2()))
    pcode, vcode, acode, dcode = code_of(PROVIDER), code_of(VAULT), code_of(ADAPTER), v and code_of(v)
    adapter = None if acode is None else {"id": ADAPTER, "asset": view(ADAPTER, "asset"), "vault": view(ADAPTER, "vault"), "parent": adapter_parent()}
    assets = v and view(v, "get_assets")
    strategies = [s["address"] for a in assets or [] if a["address"] == USDC for s in a["strategies"]]
    # An instance's vault may run a later release than this script's: its modes are complete once every step is recorded.
    recorded = lambda m: all(stack.done(s) or s.get("optional") for s in stack.BUILDERS[m]())
    rows = [(f"mode {m} complete (state and chain)", stack.complete(m) or bool(INSTANCE) and recorded(m)) for m in MODES]
    rows += [(f"provider config() {'equals' if provider_config == r1.PROVIDER_CONFIG else 'differs from'} the release 1 configuration; code {pcode}, expected {expect(PRICING_WASM)}",
              provider_config == r1.PROVIDER_CONFIG and ran(pcode, PRICING_WASM)),
             (f"vault schema_version() {schema}, expected 2; code {vcode}, expected {expect(VAULT_WASM)}", schema == 2 and ran(vcode, VAULT_WASM)),
             (f"vault config() differs from the release 2 configuration in {differ}" if differ else "vault config() equals the release 2 configuration (aqua_pools as a set)", not differ),
             (f"adapter {ADAPTER} " + ("not deployed" if adapter is None else f"code {acode}, asset {adapter['asset']}, vault {adapter['vault']}, parent {adapter['parent']}")
              + f"; expected code {expect(ADAPTER_WASM)}, asset {USDC}, vault {VAULT}, parent the DeFindex vault",
              adapter is not None and v is not None and ran(acode, ADAPTER_WASM) and (adapter["asset"], adapter["vault"], adapter["parent"]) == (USDC, VAULT, v)),
             (f"DeFindex vault {v or 'not created'}" + (f" code {dcode}, USDC strategies {strategies}" if v else "") + f"; expected code {DFX_VAULT_CODE}, USDC strategies [{ADAPTER}]",
              v is not None and dcode == DFX_VAULT_CODE and strategies == [ADAPTER])]
    rows += [(f"release 1 manifest {r1.OUTPUT.relative_to(stack.ROOT)} written (testnet-release.py manifest)", r1.OUTPUT.exists())] * bool(INSTANCE)
    for text, ok in rows:
        print(f"{'ready' if ok else 'NOT READY'}: {text}")
    ready = all(ok for _, ok in rows)
    if yes and not ready:
        sys.exit("refuse: not every row is ready; nothing written")
    by_address, by_hash = {a["address"]: a for a in r1.deps["assets"]}, aqua_pools()
    contracts = [VAULT, PROVIDER, r1.AGGREGATOR, r1.ROUTER, r1.FACTORY, *route, r1.POOL, r1.EXTERNAL, r1.STAND_IN["contract"], AQUA_ROUTER, ADAPTER, v,
                 *(a["address"] for a in r1.ORDER)]
    result = {
        "label": "Testnet deployment of release v0.2.0-rc.2, reached by upgrade of the release v0.2.0-rc.1 contracts at the same addresses; Etesia-deployed copies "
                 "of mainnet code and Etesia-issued stand-in assets are labelled; no mainnet claim",
        "network_epoch": r1.EPOCH, "passphrase": stack.PASSPHRASE,
        # An instance names, for each of its contracts, the release whose listed hash it runs now, read from the chain.
        "release": {role: {"id": c, "code": code_of(c), "tag": tag_of(code_of(c), n), **({} if role == "adapter" else {"locked": view(c, "locked")})}
                    for role, c, n in (("vault", VAULT, VAULT_WASM), ("pricing", PROVIDER, PRICING_WASM), ("adapter", ADAPTER, ADAPTER_WASM))} if INSTANCE else
                   {"tag": RELEASE, "commit": COMMIT, "assets": {n: listed(n) for n in (PRICING_WASM, VAULT_WASM, ADAPTER_WASM)}},
        "previous": {"manifest": str(r1.OUTPUT.relative_to(stack.ROOT)), "sha256": hashlib.sha256(r1.OUTPUT.read_bytes()).hexdigest() if r1.OUTPUT.exists() else None,
                     "release": "v0.2.0-rc.1",
                     "code": {VAULT: state.get("r2_before", {}).get("executable"), PROVIDER: state.get("r2_provider_upgrade", {}).get("before", {}).get("executable")}},
        "aggregator": r1.AGGREGATOR, "aggregator_config": view(r1.AGGREGATOR, "config"), "factory": r1.FACTORY,
        "pairs": [{"address": p["address"], "label": p["label"]} for a in route for p in r1.deps["soroswap"]["pairs"] if p["address"] == a],
        "comet": [{**c, "label": f"shared: {c['label']}; the flagship's pool, read and used by this instance, not deployed by it"}
                  for c in json.loads(FLAGSHIP.read_text())["comet"]] if INSTANCE else
                 [{"address": COMET, "label": "Etesia-deployed Comet pool of USDC and XLM, from the pinned mainnet code", "controller": view(COMET, "get_controller"),
                   "tokens": view(COMET, "get_tokens"), "swap_fee": view(COMET, "get_swap_fee")}],
        "aquarius": {"router": AQUA_ROUTER, "label": "third-party router and pools", "pools": [
            {"tokens": [USDC, XLM], "hash": h, "address": by_hash[h],
             "executable": stack.fetch("contract-data", "--contract", by_hash[h], "--instance")[0]["val"]["contract_data"]["val"]["contract_instance"]["executable"]}
            for h in AQUA_HASHES]},
        "assets": [{"address": a["address"], "symbol": by_address[a["address"]]["symbol"], "kind": a["kind"], "decimals": a["decimals"],
                    "classic": by_address[a["address"]]["classic"], "stand_in": by_address[a["address"]]["label"]} for a in r1.ORDER],
        "provider": {"id": PROVIDER, "authority": view(PROVIDER, "authority"), "locked": view(PROVIDER, "locked"), "schema_version": view(PROVIDER, "schema_version"),
                     "config": provider_config,
                     "usdc_note": "Testnet only: the provider's usdc is the base key of the stand-in's Reflector feed, not the vault's USDC; the vault never asks the provider for USDC"},
        "adapter": adapter,
        "defindex": None if v is None else {
            "factory": DFX_FACTORY, "factory_code": code_of(DFX_FACTORY), "vault": v, "vault_code": dcode, "name": view(v, "name"), "symbol": view(v, "symbol"),
            "roles": {m.removeprefix("get_"): view(v, m) for m in ROLE_VIEWS.values()}, "assets": assets,
            "mainnet_pins": {"factory": stack.pinned("defindex_factory_b0fe36b2.wasm"), "vault": stack.pinned("defindex_vault_ae3409a4.wasm")},
            "note": "Created through the official DeFindex testnet factory. The factory and vault code on testnet differ from the mainnet hashes pinned in fixtures/wasm; "
                    "the interfaces are the same."},
        "vaults": {"flagship": {"id": VAULT, "ledger": state.get("r1_vault_deploy", {}).get("transactions", [{}])[-1].get("ledger"), **vault_config,
                                "locked": view(VAULT, "locked"), "schema_version": schema, "adapter": None if adapter is None else ADAPTER}},
        "code": {c: code for c in contracts if c and (code := code_of(c)) is not None}, "code_ledger": stack.latest()[0],
        "transactions": {k: {"signer": r["signer"], "transactions": r["transactions"]} for k, r in state.items() if k.startswith(("r1_", "r2_", "rh_")) and "transactions" in r},
        "stack": str(stack.MANIFEST.relative_to(stack.ROOT))}
    text = json.dumps(result, indent=2) + "\n"
    if not yes:
        return print(("" if ready else "DRAFT: not every row is ready; this text is not the manifest\n") + text + "nothing written; rerun with --yes to write")
    OUTPUT.write_text(text)
    print("wrote", OUTPUT.relative_to(stack.ROOT), hashlib.sha256(OUTPUT.read_bytes()).hexdigest())


def status():
    for mode in MODES:
        print(f"mode {mode}:")
        for n, s in enumerate(stack.BUILDERS[mode](), 1):
            print(stack.describe(n, s))
    for name, address in ((r1.PROVIDER_ALIAS, PROVIDER), (r1.VAULT_ALIAS, VAULT), (COMET_ALIAS, COMET), (ADAPTER_ALIAS, ADAPTER),
                          ("DeFindex factory", DFX_FACTORY), ("DeFindex vault", dfx() or "not created")):
        print(f"  {name}: {address}{stack.deployed_text(address)}")
    print(f"  manifest {OUTPUT.relative_to(stack.ROOT)}: " + (f"sha256 {hashlib.sha256(OUTPUT.read_bytes()).hexdigest()}" if OUTPUT.exists() else "not written"))


# Both the RPC this script reads and the network the CLI signs for must be testnet.
if __name__ == "__main__":
    cli_network = json.loads(stack.command(["network", "info", "--network", "testnet", "--output", "json"])[0])
    if stack.PASSPHRASE != stack.rpc("getNetwork")["passphrase"] or stack.PASSPHRASE != r1.deps["passphrase"] or stack.PASSPHRASE != cli_network["passphrase"]:
        sys.exit("Refuse: testnet only")
    for alias, address in ((r1.PROVIDER_ALIAS, PROVIDER), (r1.VAULT_ALIAS, VAULT)):
        assert stack.contract_id(alias) == address, f"{alias} derives {stack.contract_id(alias)}, expected {address}"
    COMET, ADAPTER = INSTANCE["comet"] if INSTANCE else stack.contract_id(COMET_ALIAS), stack.contract_id(ADAPTER_ALIAS)
    assert not INSTANCE or ADAPTER == INSTANCE["aliases"]["adapter"]["address"], f"{ADAPTER_ALIAS} derives {ADAPTER}"
    mode, rest = (sys.argv[1], sys.argv[2:]) if len(sys.argv) > 1 else (None, [])
    if rest not in ([], ["--yes"]):
        sys.exit(USAGE)
    if INSTANCE and mode == "comet":
        sys.exit(f"refuse: the instance {INSTANCE['name']} uses the flagship's Comet pool {COMET}; mode comet is the flagship's")
    if mode in MODES:
        stack.mode_run(mode, rest == ["--yes"])
    elif mode == "manifest":
        manifest(rest == ["--yes"])
    elif mode == "status":
        status()
    else:
        sys.exit(USAGE)
