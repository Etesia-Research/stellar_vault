#!/usr/bin/env python3
"""Testnet only: the rehearsal instance of deploy/testnet/rehearsal-instance.json, beside the flagship, with its own four
identities. Mode accounts funds them (friendbot) and claims Blend faucet USDC for the admin and the depositor; position
publishes one target and executes one plan on the release 1 vault; adapter-upgrade and vault-fix move the adapter and the
vault to release v0.2.0-rc.3 and compare their reads before and after; defindex-cycle deposits, invests and withdraws through
the DeFindex vault; lock locks the vault; reverts simulates the calls the locks must refuse; fees announces and applies a fee
change on the locked vault; pricing moves the provider to v0.2.0-rc.2 after the vault's lock, compares its marks and locks it.
Run from the vault root, after testnet-release.py and testnet-release-2.py ran with the same instance:
ETESIA_TESTNET_INSTANCE=deploy/testnet/rehearsal-instance.json python3 scripts/testnet-rehearsal.py <mode> [--yes]; modes in USAGE.

Without --yes a mode prints its plan and sends nothing. The step framework, state file, command log and receipts are those
of scripts/testnet-stack.py for the instance (step keys rh_*): a step's hashes are saved before inclusion is checked, and a
rerun checks them instead of sending again.
"""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import sys
import urllib.request

if not os.environ.get("ETESIA_TESTNET_INSTANCE"):
    sys.exit("refuse: set ETESIA_TESTNET_INSTANCE=deploy/testnet/rehearsal-instance.json; this script never runs on the flagship")
spec = importlib.util.spec_from_file_location("testnet_release_2", Path(__file__).resolve().parent / "testnet-release-2.py")
r2 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(r2)  # its __main__ guard keeps its main from running
spec = importlib.util.spec_from_file_location("testnet_deploy", Path(__file__).resolve().parent / "testnet-deploy.py")
deploy = importlib.util.module_from_spec(spec)
spec.loader.exec_module(deploy)  # for FAUCET, strip_envelope and claim_problems; its import reads files and sends nothing
r1, stack = r2.r1, r2.stack  # one state dictionary for the steps of the three scripts
state, view, CliError, S, INSTANCE = stack.state, stack.view, stack.CliError, stack.S, stack.INSTANCE

USAGE = "usage: testnet-rehearsal.py <accounts|position|adapter-upgrade|defindex-cycle|vault-fix|lock|reverts|fees|pricing|status> [--yes]"
MODES = ("accounts", "position", "adapter-upgrade", "defindex-cycle", "vault-fix", "lock", "fees", "pricing")
RC2, RC3 = "v0.2.0-rc.2", "v0.2.0-rc.3"
RC3_ASSET = {"adapter-upgrade": r2.ADAPTER_WASM, "vault-fix": r1.VAULT_WASM}  # each mode stops while it is missing
ADMIN, ADMIN_ADDRESS, PROVIDER, VAULT, USDC, XLM = stack.ADMIN, r1.ADMIN_ADDRESS, r1.PROVIDER, r1.VAULT, r1.USDC, r1.XLM
EXECUTOR, DEPOSITOR = r2.EXECUTOR, r1.DEPOSITOR
NAMES = [i["name"] for i in INSTANCE["identities"].values()]
stack.EXPECTED.update({i["name"]: i["address"] for i in INSTANCE["identities"].values()})  # read by the key check
FAUCET_BELOW = 1_000 * S  # one claim when the account holds less; a claim pays 1,000 USDC
# The target of mode position: the flagship's first target (doc/t3-sessions/handoff-16/stage-b/30-keeper-target-execute.txt).
# The yield rule holds: settlement − 250 = (reserve + settlement − 250) · yield_bps / 10,000 (execution.rs at v0.2.0-rc.1).
WEIGHTS, YIELD_BPS = {"Settlement": 1_200, "Risk": 0, "Reserve": 8_550, "Xlm": 250}, 1_000
NO_MODEL = hashlib.sha256(b"etesia testnet rehearsal: a target set by scripts/testnet-rehearsal.py, not by the keeper").hexdigest()  # model and dataset
SWAP = 25 * S  # USDC sold for XLM through the XLM pair
DFX_CYCLE = 2 * S
FEES = {"management_bps": 100, "performance_bps": 1_000, "recipient": ADMIN_ADDRESS}  # the recipient unchanged


def deployed(contract):
    return stack.executable(contract)[0] is not None


def missing(name):
    """Why the v0.2.0-rc.3 asset `name` cannot be uploaded; None when its file has the listed hash."""
    try:
        digest = r1.listed(name, RC3)
    except StopIteration:
        return f"{RC3}/{name} is not listed in {r1.SUMS.relative_to(stack.ROOT)}"
    path = r1.folder(RC3) / name
    if not path.exists():
        return f"{path.relative_to(stack.ROOT)} is missing"
    return None if r1.file_hash(name, RC3) == digest else f"{path.relative_to(stack.ROOT)} is {r1.file_hash(name, RC3)}, SHA256SUMS says {digest}"


def recorded(key, mode):
    return (f"{key} recorded as included ({mode})", "transactions" in state.get(key, {}))


def accounts_steps():
    steps = [{"key": f"rh_identity_{n}", "signer": None, "identity": n, "effect": lambda n=n: bool(stack.fetch("account", "--account", stack.EXPECTED[n])),
              "text": f"stellar keys fund {n} (friendbot) for {stack.EXPECTED[n]}, when the account does not exist; its address recorded"} for n in NAMES]
    for n in (ADMIN, DEPOSITOR):
        a = stack.EXPECTED[n]
        steps.append({"key": f"rh_claim_{n}", "signer": n, "optional": True, "run": lambda _, n=n, a=a: claim(n, a),
                      "effect": lambda a=a: isinstance(held := stack.balance(a, r1.USDC_CLASSIC), int) and held >= FAUCET_BELOW,
                      "text": f"one Blend faucet claim for {a}, only if it holds less than {stack.units(FAUCET_BELOW)} USDC: GET {deploy.FAUCET}?userId=, decode, "
                              f"sign with {n} only if testnet-deploy.py claim_problems finds nothing, send"})
    return steps


def claim(name, address):
    """One faucet claim as testnet-deploy.py makes it, without its retry: the envelope is signed only if claim_problems is empty."""
    request = urllib.request.Request(f"{deploy.FAUCET}?userId={address}", headers={"User-Agent": "etesia-testnet-deploy"})
    envelope = deploy.strip_envelope(urllib.request.urlopen(request, timeout=30).read().decode())
    decoded = json.loads(stack.command(["tx", "decode", envelope, "--output", "json"])[0])
    if problems := deploy.claim_problems(decoded, address, r1.USDC_CLASSIC.split(":")[1]):
        sys.exit(f"rh_claim_{name}: faucet envelope refused, nothing signed: {problems}")
    signed = stack.command(["tx", "sign", envelope, "--sign-with-key", name, "--network", "testnet"])[0]
    tx_hash = stack.command(["tx", "hash", signed, "--network", "testnet"])[0]
    sent = stack.rpc("sendTransaction", transaction=signed)
    if sent["status"] in ("ERROR", "TRY_AGAIN_LATER"):
        sys.exit(f"rh_claim_{name}: sendTransaction answered {sent}; the claim runs again on the next run")
    return sent["status"], [tx_hash]


def accounts_checks():
    rows = [(f"identity {n}: keys public-key {found}, instance {stack.EXPECTED[n]}", found == stack.EXPECTED[n]) for n in NAMES for found in [stack.public_key(n)]]
    return rows + [(f"{n} holds {stack.shown(stack.balance(stack.EXPECTED[n], 'native'))} XLM, {stack.shown(stack.balance(stack.EXPECTED[n], r1.USDC_CLASSIC))} USDC", True)
                   for n in NAMES]


def simulated(key, signer, contract, method, inputs, effect, after, text):
    """One invocation whose arguments are read just before sending; sent only if its simulation (--send=no) succeeds."""
    def run(i):
        try:
            view(contract, method, **i["args"])
        except CliError as error:
            sys.exit(f"{key}: the simulation (--send=no) failed; nothing sent:\n{error}")
        return stack.invoke(contract, method, source=signer, **i["args"])
    return {"key": key, "signer": signer, "text": text, "effect": effect, "inputs": inputs, "run": run, "after": after}


def swap_plan():
    """The swap leg: its minimum is the least XLM the vault's slippage rule accepts at the provider's XLM mark
    (value(minimum) ≥ value(amount) · (10,000 − max_slippage_bps) / 10,000, execution.rs swap), and the pair's
    constant-product output for the route amount, the amount less the aggregator's protocol fee, must reach it."""
    mark, pair = view(PROVIDER, "mark", asset=XLM), r1.PAIRS[XLM]
    reserves = [int(x) for x in view(pair, "get_reserves")]
    r_in, r_out = reserves if view(pair, "token_0") == USDC else reserves[::-1]
    net = SWAP - SWAP * view(r1.AGGREGATOR, "config")["protocol_bps"] // 10_000
    need = -(-SWAP * (10_000 - view(VAULT, "config")["max_slippage_bps"]) // 10_000)
    return {"mark": mark, "pair": pair, "reserves": reserves, "route_amount_in": net, "minimum": -(-need * 10**12 // int(mark["price"])),
            "expected_out": r_out * net * 997 // (r_in * 1000 + net * 997)}


def position_steps():
    def target_inputs():
        ledger, now = stack.latest()
        target = {"network": hashlib.sha256(stack.PASSPHRASE.encode()).hexdigest(), "vault": VAULT, "epoch": now, "expiry": now + 86_000,
                  "model": NO_MODEL, "dataset": NO_MODEL, "holdings": view(VAULT, "holdings_hash"), "assets": [a["address"] for a in r1.ORDER],
                  "weights": [WEIGHTS[a["kind"]] for a in r1.ORDER], "yield_bps": YIELD_BPS, "equity": view(VAULT, "total_assets"), "supply": view(VAULT, "state")["supply"]}
        return {"contract": VAULT, "ledger": ledger, "args": {"target": target}}

    def plan_inputs():
        p, s, t, now = swap_plan(), view(VAULT, "state"), view(VAULT, "target"), stack.latest()[1]
        if p["expected_out"] < p["minimum"]:
            sys.exit(f"rh_execute: the pair pays {p['expected_out']} XLM for the route, below the minimum {p['minimum']}; nothing sent")
        # 99% of the yield limit, equity · (9,500 − trend) · yield_bps / 10^8 with trend 0 at these weights: room for the swap's cost.
        supply = int(view(VAULT, "total_assets")) * 9_500 * YIELD_BPS // 10**8 * 99 // 100
        swap = {"token_in": USDC, "token_out": XLM, "amount": str(SWAP), "minimum": str(p["minimum"]),
                "routes": [{"amount_in": str(p["route_amount_in"]), "hops": [{"Soroswap": {"pair": p["pair"], "token_in": USDC, "token_out": XLM}}]}]}
        plan = {"target": view(VAULT, "target_hash", target=t), "epoch": t["epoch"], "nonce": s["nonce"], "deadline": now + 300, "version": s["version"],
                "actions": [{"Swap": swap}, {"Supply": [USDC, str(supply)]}]}
        return {"contract": VAULT, "swap": p, "args": {"plan": plan}}

    def execute_after():
        record = state["rh_execute"]
        if "after" not in record:
            record["after"] = {"state": view(VAULT, "state"), "xlm": int(view(XLM, "balance", id=VAULT)), "positions": view(r1.POOL, "get_positions", address=VAULT),
                               "holdings": view(VAULT, "holdings"), "total_assets": view(VAULT, "total_assets"), "ledger": stack.latest()[0]}
            stack.save()
        a, index = record["after"], str(view(r1.POOL, "get_reserve", asset=USDC)["config"]["index"])
        print("after the execute", json.dumps(a, indent=2), flush=True)
        if a["state"]["nonce"] != 1 or a["xlm"] <= 0 or index not in a["positions"]["supply"] or a["positions"]["liabilities"]:
            sys.exit("rh_execute: expected nonce 1, XLM held by the vault, a USDC supply in the pool and no liabilities")
    weights = {a["kind"]: WEIGHTS[a["kind"]] for a in r1.ORDER}
    return [simulated("rh_publish_target", EXECUTOR, VAULT, "publish_target", target_inputs, lambda: r2.target() is not None, lambda: None,
                      f"{VAULT} publish_target: weights by kind {weights}, yield_bps {YIELD_BPS}, equity total_assets(), supply state().supply, "
                      f"holdings holdings_hash(), epoch now, expiry now + 86,000 s, model and dataset {NO_MODEL}; read when sent, simulated first"),
            simulated("rh_execute", EXECUTOR, VAULT, "execute", plan_inputs, lambda: view(VAULT, "state")["nonce"] >= 1, execute_after,
                      f"{VAULT} execute: Swap {stack.units(SWAP)} USDC to XLM, one route, one Soroswap hop over {r1.PAIRS[XLM]}, route amount_in net of the "
                      f"aggregator's protocol fee, minimum the least XLM inside the vault's {r1.VAULT_CONFIG['max_slippage_bps']} bps rule at the provider's mark; "
                      f"Supply 99% of the yield limit in USDC to {r1.POOL}; nonce, version, epoch and the target hash read when sent, deadline now + 300 s, simulated first")]


def position_checks():
    rc1, code, xlm = r1.listed(r1.VAULT_WASM, "v0.2.0-rc.1"), stack.executable(VAULT)[0], stack.balance(r1.EXECUTOR, "native")
    rows = [recorded("r1_pricing_deploy", "testnet-release.py provider"), recorded("r1_vault_deploy", "testnet-release.py vault"),
            recorded("r1_first_deposit", "testnet-release.py deposit"), (f"vault {VAULT} code {code}, expected release 1's {rc1}", code == rc1),
            (f"{EXECUTOR} holds {stack.shown(xlm)} XLM; at least 10 wanted", isinstance(xlm, int) and xlm >= 10 * S)]
    if code != rc1 or not deployed(PROVIDER):
        return rows + [(f"swap leg: provider {PROVIDER} and vault {VAULT} must be deployed for the minimum and the pair's output", False)]
    p, s, now = swap_plan(), view(VAULT, "state"), stack.latest()[1]
    return rows + [(f"vault state() nonce {s['nonce']}, paused {s['paused']}; expected nonce 0, or 1 once executed", s["nonce"] in (0, 1) and not s["paused"]),
                   (f"provider mark(XLM) {p['mark']}, age {now - p['mark']['timestamp']} s, at most {r1.VAULT_CONFIG['max_price_age']}",
                    now - p["mark"]["timestamp"] <= r1.VAULT_CONFIG["max_price_age"]),
                   (f"swap {stack.units(SWAP)} USDC over {p['pair']} reserves {p['reserves']}: the pair pays {stack.units(p['expected_out'])} XLM for "
                    f"{stack.units(p['route_amount_in'])}, the minimum is {stack.units(p['minimum'])}", p["expected_out"] >= p["minimum"])]


def judge(key, before, after, code, priced):
    """`before` against `after` as rows saved under `key`: executable the rc.3 `code`, every other row equal; the rows in `priced`
    depend on the marks and are judged only when both reads saw the same XLM mark round. Exit non-zero if a judged row differs."""
    same = before["mark"] == after["mark"]
    rows = [{"name": k, "before": before[k], "after": after[k], "expected": f"the rc.3 hash {code}" if k == "executable" else "equal",
             "ok": (after[k] == (code if k == "executable" else before[k])) if same or k not in priced else None} for k in before if k != "ledger"]
    for r in rows:
        print(f"  {({True: 'ok', False: 'NOT AS EXPECTED', None: 'recorded, not judged (a mark round landed between)'})[r['ok']]}: {r['name']} ({r['expected']}): "
              f"before {json.dumps(r['before'])}, after {json.dumps(r['after'])}", flush=True)
    state[key] = {"rows": rows, "ledgers": [before["ledger"], after["ledger"]]}
    stack.save()
    if any(r["ok"] is False for r in rows):
        sys.exit(f"{key}: rows not as expected")


def upgrade_step(key, contract, name, reads, priced):
    """`contract` upgrade to the rc.3 asset `name` by the admin; `reads()` saved before and after and judged."""
    digest = r1.listed(name, RC3)

    def after():
        record = state[key]
        if "after" not in record:
            record["after"] = reads()
            stack.save()
        judge(f"{key}_comparison", record["before"], record["after"], digest, priced)
    return {"key": key, "signer": ADMIN, "effect": lambda: stack.executable(contract)[0] == digest, "after": after,
            "inputs": lambda: {"contract": contract, "args": {"new_wasm_hash": digest}, "before": reads()},
            "run": lambda i: stack.invoke(contract, "upgrade", source=ADMIN, **i["args"]),
            "text": f"{contract} upgrade new_wasm_hash {digest} ({RC3} {name}); reads before and after, compared"}


def adapter_reads():
    return {"executable": stack.executable(ADAPTER)[0], "asset": view(ADAPTER, "asset"), "vault": view(ADAPTER, "vault"), "parent": r2.adapter_parent(),
            "balance": r2.adapter_balance(), "vault_shares": view(VAULT, "balance", id=ADAPTER), "mark": view(PROVIDER, "mark", asset=XLM), "ledger": stack.latest()[0]}


def adapter_steps():
    return [r1.upload("rh_adapter_upload", r2.ADAPTER_WASM, RC3), upgrade_step("rh_adapter_upgrade", ADAPTER, r2.ADAPTER_WASM, adapter_reads, ("balance", "mark"))]


def cycle_steps():
    d = stack.EXPECTED[DEPOSITOR]

    def withdraw_inputs():
        v, shares = r2.dfx(), int(state["rh_dfx_deposit"]["returned"][1])  # the dfTokens the deposit minted
        funds, out = view(v, "fetch_total_managed_funds")[0], int(view(v, "get_asset_amounts_per_shares", vault_shares=shares)[0])
        if out <= int(funds["idle_amount"]):
            sys.exit(f"rh_dfx_withdraw: the idle {funds['idle_amount']} covers {out}: the DeFindex vault would not ask the adapter; nothing sent")
        return {"contract": v, "before": {"funds": funds, "adapter_balance": r2.adapter_balance(), "ledger": stack.latest()[0]},
                "args": {"withdraw_shares": str(shares), "min_amounts_out": [str(out)], "from": d}}

    def withdraw_after():
        record = state["rh_dfx_withdraw"]
        if "after" not in record:
            record["after"] = {"funds": view(r2.dfx(), "fetch_total_managed_funds")[0], "adapter_balance": r2.adapter_balance(),
                               "usdc": stack.balance(d, r1.USDC_CLASSIC), "ledger": stack.latest()[0]}
            stack.save()
        print("DeFindex withdrawal", json.dumps({"before": record["before"], "after": record["after"], "returned": record.get("returned")}, indent=2), flush=True)
        if record["after"]["adapter_balance"] >= record["before"]["adapter_balance"]:
            sys.exit("rh_dfx_withdraw: the adapter's balance did not fall: the DeFindex vault did not take funds back from it")
    deposit_args = {"amounts_desired": [str(DFX_CYCLE)], "amounts_min": [str(DFX_CYCLE)], "from": d, "invest": "false"}
    deposit = stack.call("rh_dfx_deposit", DEPOSITOR, r2.dfx, "deposit", deposit_args, None)
    deposit["text"] = f"{r2.dfx() or '<DeFindex vault>'} deposit {json.dumps(deposit_args, separators=(',', ':'))}"
    invest_args = {"caller": r1.EXECUTOR, "instructions": [{"Invest": [ADAPTER, str(DFX_CYCLE)]}]}
    invest = stack.call("rh_dfx_invest", EXECUTOR, r2.dfx, "rebalance", invest_args, None)
    invest["text"] = f"{r2.dfx() or '<DeFindex vault>'} rebalance {json.dumps(invest_args, separators=(',', ':'))}"
    return [deposit, invest, {"key": "rh_dfx_withdraw", "signer": DEPOSITOR, "effect": None, "inputs": withdraw_inputs, "after": withdraw_after,
                              "run": lambda i: stack.invoke(i["contract"], "withdraw", source=DEPOSITOR, **i["args"]),
                              "text": f"{r2.dfx() or '<DeFindex vault>'} withdraw from {d}: the dfTokens rh_dfx_deposit minted, min_amounts_out "
                                      f"get_asset_amounts_per_shares of them, sent only if the idle funds fall short (the adapter must pay)"}]


def cycle_checks():
    v, held = r2.dfx(), stack.balance(stack.EXPECTED[DEPOSITOR], r1.USDC_CLASSIC)
    funds = v and view(v, "fetch_total_managed_funds")[0]
    return [(f"DeFindex vault {v or 'not created (testnet-release-2.py defindex)'}" + (f": managed funds {json.dumps(funds)}" if v else ""), v is not None),
            (f"{DEPOSITOR} holds {stack.shown(held)} USDC; the deposit needs {stack.units(DFX_CYCLE)}", "rh_dfx_deposit" in state or (isinstance(held, int) and held >= DFX_CYCLE))]


def fix_reads():
    v = r2.dfx()
    return {**r2.vault_reads(), "adapter_balance": r2.adapter_balance(), "managed_funds": v and view(v, "fetch_total_managed_funds"),
            "mark": view(PROVIDER, "mark", asset=XLM)}


def fix_steps():
    return [r1.upload("rh_vault_fix_upload", r1.VAULT_WASM, RC3),
            upgrade_step("rh_vault_fix", VAULT, r1.VAULT_WASM, fix_reads, ("total_assets", "adapter_balance", "managed_funds", "mark"))]  # no migrate


def release_2_config(c):
    """config() with its aqua_pools as a set, against the release 2 configuration."""
    canonical = lambda pools: sorted(json.dumps(p) for p in r2.pools_of(pools))
    return {**c, "aqua_pools": canonical(c.get("aqua_pools", []))} == {**r2.config_2(), "aqua_pools": canonical(r2.AQUA_POOLS)}


def lock_steps():
    def after():
        if view(VAULT, "locked") is not True:
            sys.exit("rh_vault_lock: locked() is not true")
    return [stack.call("rh_vault_lock", ADMIN, VAULT, "lock", {}, lambda: view(VAULT, "locked") is True, after)]


def lock_checks():
    if not deployed(VAULT):
        return [(f"vault {VAULT} not deployed", False)]
    c, positions = view(VAULT, "config"), view(r1.POOL, "get_positions", address=VAULT)
    return [(f"config() {json.dumps(c, separators=(',', ':'))} " + ("equals" if release_2_config(c) else "differs from") + " the release 2 configuration (A187)", release_2_config(c)),
            (f"config() max_leg_bps {c['max_leg_bps']}, max_turnover_bps {c['max_turnover_bps']}; both above 0", c["max_leg_bps"] > 0 and c["max_turnover_bps"] > 0),
            (f"pending_change() {view(VAULT, 'pending_change')}; expected none", view(VAULT, "pending_change") is None),
            (f"schema_version() {view(VAULT, 'schema_version')}; expected 2", view(VAULT, "schema_version") == 2),
            (f"Blend pool {r1.POOL} get_positions(vault) liabilities {positions['liabilities']}; expected none", not positions["liabilities"])]


def reverts(yes):
    """Simulations from the admin's address of the calls the locks must refuse; each answer with its ledger, saved with --yes."""
    provider_locked = deployed(PROVIDER) and view(PROVIDER, "locked") is True
    calls = [(VAULT, "upgrade", {"new_wasm_hash": r1.listed(r1.VAULT_WASM, "v0.2.0-rc.1")}, "Error(Contract, #21)", "Locked"),
             (VAULT, "migrate", {"config": r2.config_2()}, "Error(Contract, #21)", "Locked"),
             (VAULT, "configure", {"config": r2.config_2()}, "Error(Contract, #21)", "Locked"),
             (ADAPTER, "upgrade", {"new_wasm_hash": r1.listed(r2.ADAPTER_WASM, "v0.2.0-rc.2")}, "Error(Contract, #418)", "NotAuthorized"),
             *[(PROVIDER, "upgrade", {"new_wasm_hash": r1.listed(r1.PRICING_WASM, "v0.2.0-rc.1")}, "Error(Contract, #10)", "Locked")] * provider_locked]
    print(f"plan: no transaction; {len(calls)} simulations (--send=no) from {ADMIN} {ADMIN_ADDRESS}" + ("" if provider_locked else "; the provider's upgrade once it is locked"))
    answers = []
    for contract, method, args, expected, name in calls:
        try:
            answer, ok = "succeeded: " + json.dumps(stack.invoke(contract, method, source=ADMIN_ADDRESS, send=False, **args)[0]), False
        except CliError as error:
            answer = str(error).strip().splitlines()[-1]
            ok = expected in answer
        answers.append({"contract": contract, "method": method, "args": args, "expected": f"{expected} ({name})", "answer": answer, "ok": ok, "ledger": stack.latest()[0]})
        print(f"  {'ok' if ok else 'NOT AS EXPECTED'}: {contract} {method}, expected {expected} ({name}); answer at ledger {answers[-1]['ledger']}: {answer}", flush=True)
    if not yes:
        return print("nothing saved; rerun with --yes to save the answers")
    if not (deployed(VAULT) and view(VAULT, "locked") is True):
        sys.exit("refuse: the vault is not locked (mode lock); nothing saved")
    state["rh_reverts"] = answers
    stack.save()
    if not all(a["ok"] for a in answers):
        sys.exit("reverts: a simulation succeeded or failed with another error")


def fees_steps():
    change = {"Fees": FEES}
    pending = lambda: view(VAULT, "pending_change")

    def announce_after():
        record = state["rh_fees_announce"]
        if "pending" not in record:
            record["pending"] = pending()
            stack.save()
        print("announced", json.dumps(record["pending"]), flush=True)
        if record["pending"] is None or record["pending"]["hash"] != record.get("returned") or record["pending"]["change"] != change:
            sys.exit(f"rh_fees_announce: pending_change() {record['pending']}, returned {record.get('returned')}")

    def apply_inputs():
        p, ledger = state["rh_fees_announce"]["pending"], stack.latest()[0]
        if ledger < p["earliest"]:
            sys.exit(f"rh_fees_apply: latest ledger {ledger}, earliest {p['earliest']} ({p['earliest'] - ledger} ledgers to wait); nothing sent")
        return {"contract": VAULT, "args": {"hash": p["hash"]}, "version_before": view(VAULT, "state")["version"]}

    def apply_after():
        record = state["rh_fees_apply"]
        if "after" not in record:
            record["after"] = {"fees": view(VAULT, "config")["fees"], "locked": view(VAULT, "locked"), "version": view(VAULT, "state")["version"], "ledger": stack.latest()[0]}
            stack.save()
        a = record["after"]
        print("after the change", json.dumps(a), flush=True)
        if (a["fees"], a["locked"], a["version"]) != (FEES, True, record["version_before"] + 1):
            sys.exit(f"rh_fees_apply: expected fees {FEES}, locked() true and State.version {record['version_before'] + 1}")
    applied = lambda: view(VAULT, "config")["fees"] == FEES
    announce = stack.call("rh_fees_announce", ADMIN, VAULT, "announce", {"change": change}, lambda: applied() or (pending() or {}).get("change") == change, announce_after)
    announced = state.get("rh_fees_announce", {}).get("pending") or {}
    return [announce, {"key": "rh_fees_apply", "signer": ADMIN, "effect": applied, "inputs": apply_inputs, "after": apply_after,
                       "run": lambda i: stack.invoke(VAULT, "apply_change", source=ADMIN, **i["args"]),
                       "text": f"{VAULT} apply_change hash {announced.get('hash', '(returned by rh_fees_announce)')}, sent only when the latest ledger is at or past "
                               f"earliest {announced.get('earliest', '(announce ledger + 34,560)')}"}]


def fees_checks():
    locked = deployed(VAULT) and view(VAULT, "locked")
    return [(f"vault {VAULT} locked() {locked}; expected true (mode lock)", locked is True)]


def pricing_reads():
    """The three marks on one round of each feed (read twice when a round lands between), config_hash, the vault's total_assets."""
    for _ in range(2):
        marks = {s: view(PROVIDER, "mark", asset=a) for s, a in (("tAQUA", r1.TAQUA), ("tRESERVE", r1.TRESERVE), ("XLM", XLM))}
        if marks == {s: view(PROVIDER, "mark", asset=a) for s, a in (("tAQUA", r1.TAQUA), ("tRESERVE", r1.TRESERVE), ("XLM", XLM))}:
            break
    return {"marks": marks, "config_hash": view(PROVIDER, "config_hash"), "total_assets": view(VAULT, "total_assets"), "executable": stack.executable(PROVIDER)[0],
            "locked": view(PROVIDER, "locked"), "ledger": stack.latest()[0]}


def pricing_steps():
    digest = r1.listed(r1.PRICING_WASM, RC2)

    def after():
        record = state["rh_provider_upgrade"]
        if "after" not in record:
            record["after"] = pricing_reads()
            stack.save()
        b, a = record["before"], record["after"]
        same = {s: b["marks"][s]["timestamp"] == a["marks"][s]["timestamp"] for s in b["marks"]}
        rows = [(f"mark {s}", b["marks"][s], a["marks"][s], (a["marks"][s] == b["marks"][s]) if same[s] else None) for s in b["marks"]]
        rows += [("config_hash", b["config_hash"], a["config_hash"], a["config_hash"] == b["config_hash"]), ("locked", b["locked"], a["locked"], a["locked"] is False),
                 ("executable", b["executable"], a["executable"], a["executable"] == digest)]
        for name, x, y, ok in rows:
            print(f"  {({True: 'ok', False: 'NOT AS EXPECTED', None: 'recorded, not judged (another feed round)'})[ok]}: {name}: before {json.dumps(x)}, after {json.dumps(y)}")
        print(f"  recorded, not judged: total_assets {[b['total_assets'], a['total_assets']]}, ledgers {[b['ledger'], a['ledger']]}", flush=True)
        if any(ok is False for *_, ok in rows):
            sys.exit("rh_provider_upgrade: the provider reads differ")

    def lock_after():
        if view(PROVIDER, "locked") is not True:
            sys.exit("rh_provider_lock: locked() is not true")
    return [r1.upload("rh_pricing_upload", r1.PRICING_WASM, RC2),
            {"key": "rh_provider_upgrade", "signer": ADMIN, "effect": lambda: stack.executable(PROVIDER)[0] == digest, "after": after,
             "inputs": lambda: {"contract": PROVIDER, "args": {"new_wasm_hash": digest}, "before": pricing_reads()},
             "run": lambda i: stack.invoke(PROVIDER, "upgrade", source=ADMIN, **i["args"]),
             "text": f"{PROVIDER} upgrade new_wasm_hash {digest} ({RC2} {r1.PRICING_WASM}); before and after: the marks of tAQUA, tRESERVE and XLM "
                     f"(equal when on the same feed rounds), config_hash (equal), the vault's total_assets (recorded)"},
            stack.call("rh_provider_lock", ADMIN, PROVIDER, "lock", {}, lambda: view(PROVIDER, "locked") is True, lock_after)]


stack.BUILDERS.update({"accounts": accounts_steps, "position": position_steps, "adapter-upgrade": adapter_steps, "defindex-cycle": cycle_steps,
                      "vault-fix": fix_steps, "lock": lock_steps, "fees": fees_steps, "pricing": pricing_steps})
stack.CHECKS.update({"accounts": accounts_checks, "position": position_checks, "defindex-cycle": cycle_checks, "lock": lock_checks, "fees": fees_checks})
# position depends on testnet-release.py's modes through its precheck rows; a lock makes both rc.3 upgrades impossible.
stack.DEPENDS.update({"accounts": [], "position": [], "adapter-upgrade": ["upgrade", "defindex"], "defindex-cycle": ["defindex"], "vault-fix": ["upgrade", "defindex"],
                      "lock": ["adapter-upgrade", "vault-fix"], "fees": ["lock"], "pricing": ["lock"]})


def status(_yes):
    for mode in MODES:
        print(f"mode {mode}:")
        if mode in RC3_ASSET and (problem := missing(RC3_ASSET[mode])):
            print(f"  {problem}: its steps exist once the release does")
            continue
        for n, s in enumerate(stack.BUILDERS[mode](), 1):
            print(stack.describe(n, s))
    print("mode reverts: " + ("answers saved" if "rh_reverts" in state else "not saved"))
    for name, address in ((r1.PROVIDER_ALIAS, PROVIDER), (r1.VAULT_ALIAS, VAULT), (r2.ADAPTER_ALIAS, ADAPTER), ("Comet pool (the flagship's, shared)", r2.COMET),
                          ("DeFindex vault", r2.dfx() or "not created")):
        print(f"  {name}: {address}{stack.deployed_text(address)}")


# Both the RPC this script reads and the network the CLI signs for must be testnet.
if __name__ == "__main__":
    cli_network = json.loads(stack.command(["network", "info", "--network", "testnet", "--output", "json"])[0])
    if stack.PASSPHRASE != stack.rpc("getNetwork")["passphrase"] or stack.PASSPHRASE != r1.deps["passphrase"] or stack.PASSPHRASE != cli_network["passphrase"]:
        sys.exit("Refuse: testnet only")
    for alias, address in ((r1.PROVIDER_ALIAS, PROVIDER), (r1.VAULT_ALIAS, VAULT), (r2.ADAPTER_ALIAS, INSTANCE["aliases"]["adapter"]["address"])):
        assert stack.contract_id(alias) == address, f"{alias} derives {stack.contract_id(alias)}, expected {address}"
    r2.COMET, r2.ADAPTER = INSTANCE["comet"], stack.contract_id(r2.ADAPTER_ALIAS)  # as testnet-release-2.py's main sets them
    ADAPTER = r2.ADAPTER
    mode, rest = (sys.argv[1], sys.argv[2:]) if len(sys.argv) > 1 else (None, [])
    if rest not in ([], ["--yes"]):
        sys.exit(USAGE)
    if mode in RC3_ASSET and (problem := missing(RC3_ASSET[mode])):
        print(f"mode {mode}: {problem}; the mode stops here until the release exists")
        if rest:
            sys.exit("refuse: nothing sent")
        print("nothing sent")
    elif mode in MODES:
        stack.mode_run(mode, rest == ["--yes"])
    elif mode in ("reverts", "status"):
        {"reverts": reverts, "status": status}[mode](rest == ["--yes"])
    else:
        sys.exit(USAGE)
