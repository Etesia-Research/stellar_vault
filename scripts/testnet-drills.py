#!/usr/bin/env python3
"""Testnet only: the drills of piece 17 on the release 2 deployment (deploy/testnet/t3-vault-r2.json, on the stack of
deploy/testnet/t3-stack.json). A mode reads, or sends at most one transaction.
Run from the vault root: python3 scripts/testnet-drills.py <mode> [options] [--yes]; modes in --help.

Without --yes a mode prints its prechecks, the exact call with its arguments and its simulation result, and sends
nothing. With --yes it checks the signing key, sends, waits for inclusion, and writes the receipt and its read-back to
--out as <mode>-<ledger>.json. The helpers, the command log and the key check are those of scripts/testnet-stack.py.
Run from a worktree, the identities and the CLI are the main checkout's (.stellar through STELLAR_CONFIG_HOME,
.tooling/bin). No secret is read: `keys secret` is never run.
"""
import argparse
import base64
from decimal import Decimal, InvalidOperation
import difflib
from fractions import Fraction
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
if not (HERE.parent / ".stellar").exists():  # a worktree: the main checkout holds the identities and the pinned CLI
    MAIN = Path(subprocess.run(["git", "-C", str(HERE), "rev-parse", "--path-format=absolute", "--git-common-dir"],
                               text=True, capture_output=True, check=True).stdout.strip()).parent
    os.environ.setdefault("STELLAR_CONFIG_HOME", str(MAIN / ".stellar"))
    os.environ["PATH"] = f"{MAIN / '.tooling/bin'}{os.pathsep}{os.environ['PATH']}"
spec = importlib.util.spec_from_file_location("testnet_release_2", HERE / "testnet-release-2.py")
r2 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(r2)  # its __main__ guard keeps its main from running
r1, stack = r2.r1, r2.stack
view, CliError, S = stack.view, stack.CliError, stack.S

R2 = json.loads(r2.OUTPUT.read_text())
FLAG = R2["vaults"]["flagship"]
VAULT, POOL, USDC, PROVIDER, EXECUTOR_ADDRESS = FLAG["id"], FLAG["pool"], FLAG["usdc"], FLAG["oracle"], FLAG["executor"]
XLM = next(a["address"] for a in FLAG["assets"] if a["kind"] == "Xlm")
AGGREGATOR, DFX, ADAPTER = R2["aggregator"], R2["defindex"]["vault"], R2["adapter"]["id"]
SYMBOL = {a["address"]: a["symbol"] for a in R2["assets"]}
stack.EXPECTED.update({i["alias"]: i["address"] for i in r1.deps["identities"]})  # the lender and the borrower, for the key check
ADMIN, EXECUTOR, DRILL, BORROWER, LENDER = stack.ADMIN, r2.EXECUTOR, r1.DEPOSITOR, stack.BORROWER, stack.LENDER
assert (VAULT, stack.EXPECTED[EXECUTOR]) == (r1.VAULT, EXECUTOR_ADDRESS), "the release 2 manifest names another vault or executor"
SHORT_OUTPUT = stack.ROOT / "deploy/testnet/t3-vault-r2-short.json"
SHORT_LABEL = ("; the flagship's configuration as set for the test short of the testnet drills (borrowing on, max_debt_bps 500, "
               "XLM a pool asset)")
# The keeper compares pool_assets with its manifest as a list (keeper.py mismatch): the same order here and in SHORT_OUTPUT.
# The vault itself accepts any order (lib.rs validate: each a configured asset, at most 7).
SHORT = {"borrowing": True, "max_debt_bps": 500, "pool_assets": [USDC, XLM]}
LONG = {"borrowing": False, "max_debt_bps": 0, "pool_assets": [USDC]}
assert {k: FLAG[k] for k in LONG} == LONG, "the release 2 manifest's flagship is not the long-only configuration"
NOT_CONFIG = ("id", "ledger", "locked", "schema_version", "adapter")  # keys of the manifest's flagship block that config() lacks
WINDOW = 17_280  # ledgers of the turnover window (execution.rs: a new window at the first execute this long after the last)
RATE, SCALAR_7 = 10**12, 10**7  # Blend's b_rate and d_rate scale; its factors' scale
SUPPLY, WITHDRAW, COLLATERAL, BORROW, REPAY = 0, 1, 2, 4, 5  # Blend v2 RequestType (pool/src/pool/actions.rs at ba22b487)
PRICE_AGES, UTIL_BPS = (60, 3600), (4000, 6900)
MIN_HEALTH_BPS = 15_000  # borrow-usdc: the borrower's health after the call must be above 1.5
# (name, settings group, field) of the per-transaction network limits the simulated resources are set against
LIMITS = [("instructions", "contract_compute_v0", "tx_max_instructions"), ("disk_read_bytes", "contract_ledger_cost_v0", "tx_max_disk_read_bytes"),
          ("write_bytes", "contract_ledger_cost_v0", "tx_max_write_bytes"), ("footprint_entries", "contract_ledger_cost_ext_v0", "tx_max_footprint_entries"),
          ("write_entries", "contract_ledger_cost_v0", "tx_max_write_ledger_entries"), ("disk_read_entries", "contract_ledger_cost_v0", "tx_max_disk_read_entries"),
          ("contract_events_bytes", "contract_events_v0", "tx_max_contract_events_size_bytes")]
EXECUTOR_WARNING = (f"WARNING: {EXECUTOR} is the account the hosted keeper signs with: send just after a keeper cycle has ended, "
                    "or the two may race for the account's sequence number")


def amount(text):
    """A positive amount of a 7-decimal token, in base units."""
    try:
        value = Decimal(text) * S
    except InvalidOperation:
        raise argparse.ArgumentTypeError(f"not a number: {text}")
    if value <= 0 or value != int(value):
        raise argparse.ArgumentTypeError(f"{text}: a positive amount with at most 7 decimals")
    return int(value)


def refusal(error):
    lines = [line.strip() for line in str(error).splitlines() if line.strip()]
    return next((line for line in lines if line.startswith("❌") or "error:" in line), lines[-1] if lines else "(no message)")


def attempt(f, *args, **kwargs):
    try:
        return f(*args, **kwargs)
    except CliError as error:
        return f"refused: {refusal(error)}"


def compact(value):
    return json.dumps(value, separators=(",", ":"))


def write(path, record):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(record, indent=2) + "\n")
    print("wrote", path, flush=True)


def vault_config():
    c = view(VAULT, "config")
    c["aqua_pools"] = r2.pools_of(c["aqua_pools"])
    return c


def usdc_of(account):
    return int(view(USDC, "balance", id=account))


def funds():
    """The DeFindex vault's USDC row of fetch_total_managed_funds (idle, invested, total)."""
    return view(DFX, "fetch_total_managed_funds")[0]


def adapter_balance():
    return int(view(ADAPTER, "balance", **{"from": DFX}))


def positions(address):
    p = view(POOL, "get_positions", address=address)
    return {k: {i: int(v) for i, v in p[k].items()} for k in ("collateral", "liabilities", "supply")}


def pool_reads():
    """The XLM and USDC reserves, the pool's free balance of each and the pool oracle's price of each."""
    oracle = view(POOL, "get_config")["oracle"]
    return {t: {"reserve": view(POOL, "get_reserve", asset=t), "free": int(view(t, "balance", id=POOL)),
                "price": view(oracle, "lastprice", asset={"Stellar": t})} for t in (XLM, USDC)}


def index(reads, token):
    return str(reads[token]["reserve"]["config"]["index"])


def totals(reserve):
    """(supply, debt) in underlying units, rounded as Blend's total_supply (floor) and total_liabilities (ceil)."""
    d = reserve["data"]
    return int(d["b_supply"]) * int(d["b_rate"]) // RATE, -(-int(d["d_supply"]) * int(d["d_rate"]) // RATE)


def util_bps(supply, debt):
    return float(Fraction(debt, supply) * 10_000) if supply else None


def reserve_row(reads, token):
    r = reads[token]["reserve"]
    supply, debt = totals(r)
    return {"supply": supply, "debt": debt, "utilisation_bps": util_bps(supply, debt), "max_util_bps": r["config"]["max_util"] / 1000,
            "free": reads[token]["free"], "b_rate": r["data"]["b_rate"], "d_rate": r["data"]["d_rate"]}


def health_bps(reads, p):
    """Blend's health factor in bps (pool/src/pool/health_factor.rs): the sum of collateral x c_factor x price over the
    sum of debt / l_factor x price, at the pool oracle's prices; None without debt."""
    collateral = debt = Fraction(0)
    for token, r in reads.items():
        i, c, d = index(reads, token), r["reserve"]["config"], r["reserve"]["data"]
        b, owed = p["collateral"].get(i, 0), p["liabilities"].get(i, 0)
        if not (b or owed):
            continue
        if not r["price"]:
            return f"no oracle price for {SYMBOL[token]}"
        price = Fraction(int(r["price"]["price"]), int(r["reserve"]["scalar"]))
        collateral += Fraction(b * int(d["b_rate"]), RATE) * Fraction(c["c_factor"], SCALAR_7) * price
        debt += Fraction(owed * int(d["d_rate"]), RATE) / Fraction(c["l_factor"], SCALAR_7) * price
    return math.floor(collateral / debt * 10_000) if debt else None


def described(p, reads):
    return {kind: {SYMBOL[t]: p[kind].get(index(reads, t), 0) for t in reads if p[kind].get(index(reads, t))} for kind in p}


# Simulation: the CLI's (--send=no) for the result, and the RPC's simulateTransaction of the same call built unsigned
# (--build-only) for its resources. Both from the signer's public address: no key is touched.
def simulate(signer, contract, method, args):
    try:
        return True, stack.invoke(contract, method, source=stack.EXPECTED[signer], send=False, **args)[0]
    except CliError as error:
        return False, refusal(error)


def limits():
    groups = {k: v for entry in json.loads(stack.command(["network", "settings", "--network", "testnet", "--output", "json"])[0])["updated_entry"]
              for k, v in entry.items()}
    return {name: int(groups[group][field]) for name, group, field in LIMITS}


def event_bytes(events):
    """Bytes of the ContractEvent XDR of each contract event (type 1) of a simulation's DiagnosticEvents: a bool, then
    the ContractEvent: ext (4), an optional contract id (4, + 32 when present), the type (4)."""
    total = 0
    for e in events or []:
        raw = base64.b64decode(e)
        at = 44 if int.from_bytes(raw[8:12], "big") else 12
        if int.from_bytes(raw[at:at + 4], "big") == 1:
            total += len(raw) - 4
    return total


def resources(signer, contract, method, args):
    envelope = stack.command(["contract", "invoke", "--id", contract, "--source-account", stack.EXPECTED[signer], "--network", "testnet",
                              "--build-only", "--", method, *stack.arguments(args)])[0].splitlines()[-1]
    r = stack.rpc("simulateTransaction", transaction=envelope)
    if "error" in r or "transactionData" not in r:
        return {"error": r.get("error", "no transactionData"), "latest_ledger": r.get("latestLedger")}
    data = json.loads(stack.command(["xdr", "decode", "--type", "SorobanTransactionData", "--input", "single-base64", r["transactionData"]])[0])
    res, footprint = data["resources"], data["resources"]["footprint"]
    entries = footprint["read_only"] + footprint["read_write"]
    archived = data["ext"].get("v1", {}).get("archived_soroban_entries", []) if isinstance(data["ext"], dict) else []
    used = {"instructions": int(res["instructions"]), "disk_read_bytes": int(res["disk_read_bytes"]), "write_bytes": int(res["write_bytes"]),
            "footprint_entries": len(entries), "write_entries": len(footprint["read_write"]),
            # Since protocol 23 live Soroban entries are not disk reads: classic entries and archived entries are.
            "disk_read_entries": sum(1 for e in entries if not {"contract_data", "contract_code"} & set(e)) + len(archived),
            "contract_events_bytes": event_bytes(r.get("events"))}
    return {"latest_ledger": r["latestLedger"], "used": used, "limits": limits(), "resource_fee": int(data["resource_fee"]),
            "min_resource_fee": int(r["minResourceFee"]), "read_only": len(footprint["read_only"]), "read_write": len(footprint["read_write"])}


# A plan: {signer, contract, method, args, checks [(text, ok)], text, and optionally resources (bool), before (reads
# recorded with the receipt), record (data recorded with the receipt), read_back() -> (reads, [(text, ok)])}.
def run(mode, plan, yes, out):
    print(f"mode {mode}")
    for text, ok in plan["checks"]:
        print(f"  precheck {'ok' if ok else 'FAILED'}: {text}")
    if plan["signer"] == EXECUTOR:
        print(EXECUTOR_WARNING)
    address = stack.EXPECTED[plan["signer"]]
    print(f"  call: {plan['contract']} {plan['method']} {compact(plan['args'])}\n  ({plan['text']})\n  signs: {plan['signer']} {address}", flush=True)
    if not all(ok for _, ok in plan["checks"]):
        sys.exit(f"{mode}: stopped by a precheck; not simulated; nothing sent")
    ok, result = simulate(plan["signer"], plan["contract"], plan["method"], plan["args"])
    print(f"  simulation ({'succeeds' if ok else 'FAILS'}, from {address}, ledger {stack.latest()[0]}): {compact(result)}", flush=True)
    if plan.get("resources"):
        res = resources(plan["signer"], plan["contract"], plan["method"], plan["args"])
        print("  resources of the simulation:")
        for name, value in res.get("used", {}).items():
            print(f"    {name}: {value:,} of {res['limits'][name]:,} ({100 * value / res['limits'][name]:.1f} %)")
        print(f"    resource fee {res.get('resource_fee')}, min resource fee {res.get('min_resource_fee')} stroops; "
              f"footprint {res.get('read_only')} read-only, {res.get('read_write')} read-write" if "used" in res else f"    simulation error: {res['error']}")
        write(out / f"{mode}-simulation-{res['latest_ledger']}.json",
              {"mode": mode, "signer": plan["signer"], "address": address, "contract": plan["contract"], "method": plan["method"], "args": plan["args"],
               "simulation": {"succeeds": ok, "result": result}, **res})
    if not ok:
        sys.exit(f"{mode}: the simulation fails; nothing sent")
    if not yes:
        return print("nothing sent; rerun with --yes to send")
    send(mode, plan, out)


def send(mode, plan, out):
    signer, address = plan["signer"], stack.EXPECTED[plan["signer"]]
    stack.check_keys([signer])
    record = {"mode": mode, "signer": signer, "address": address, "contract": plan["contract"], "method": plan["method"], "args": plan["args"],
              **({"before": plan["before"]} if "before" in plan else {}), **plan.get("record", {})}
    try:
        returned, hashes = stack.invoke(plan["contract"], plan["method"], source=signer, **plan["args"])
    except CliError as error:
        if error.hashes:  # the CLI may fail after it signed and sent: the hashes are kept, and checked before any rerun
            write(out / f"{mode}-unconfirmed-{error.hashes[0][:8]}.json", {**record, "hashes": error.hashes, "cli_error": str(error)[-2000:]})
        sys.exit(f"{mode}: the CLI failed: {refusal(error)}; hashes {error.hashes or 'none'}")
    pending = out / f"{mode}-unconfirmed-{hashes[0][:8]}.json" if hashes else None
    if not pending:
        sys.exit(f"{mode}: no transaction hash in the CLI output; see {stack.log}")
    write(pending, {**record, "returned": returned, "hashes": hashes})
    rows = stack.included(hashes)
    if rows is None:
        sys.exit(f"{mode}: a transaction failed or never landed; see {pending}")
    record.update(returned=returned, transactions=rows, receipts=[stack.rpc("getTransaction", hash=h) for h in hashes])
    checks = []
    if "read_back" in plan:
        record["read_back"], checks = plan["read_back"]()
        record["read_back_checks"] = [{"text": t, "ok": ok} for t, ok in checks]
    write(out / f"{mode}-{rows[-1]['ledger']}.json", record)
    pending.unlink()
    print("done", mode, [(t["hash"], t["ledger"]) for t in rows], "returned", compact(returned))
    for text, ok in checks:
        print(f"  read-back {'ok' if ok else 'NOT AS EXPECTED'}: {text}")
    if not all(ok for _, ok in checks):
        sys.exit(f"{mode}: the read-back has rows not as expected")


def configure_plan(changes, checks, text, read_back_rows):
    """configure with config() as read now, changed in `changes` only."""
    before, target = vault_config(), r2.target()
    new = {**before, **changes}
    differ = [k for k in changes if before[k] != changes[k]]
    locked = view(VAULT, "locked")
    checks = [(f"vault locked() {locked}, expected false", locked is False), *checks,
              (f"the new configuration differs from config() now in {differ}" if differ else "the new configuration equals config() now: nothing to change", bool(differ))]

    def read_back():
        after, target_after = vault_config(), r2.target()
        others = [k for k in before if k not in changes and after.get(k) != before[k]]
        rows = [(f"config().{k} {compact(after.get(k))}, expected {compact(v)}", after.get(k) == v) for k, v in changes.items()]
        rows += [(f"every other config() field equal to before" + (f"; differ: {others}" if others else ""), not others), *read_back_rows(after, target, target_after)]
        return {"config": after, "target": target_after}, rows
    return {"signer": ADMIN, "contract": VAULT, "method": "configure", "args": {"config": new}, "checks": checks, "read_back": read_back,
            "before": {"config": before, "target": target}, "text": f"{text}; stored target now {'none' if target is None else 'present'}"}


def short_on(a):
    pending, borrowing = view(VAULT, "pending_change"), view(VAULT, "config")["borrowing"]
    plan = configure_plan(SHORT, [(f"vault pending_change() {compact(pending)}, expected none", pending is None),
                                  (f"config().borrowing {borrowing}, expected false", borrowing is False)],
                          "configure with config() as read now, changed in three fields: borrowing true, max_debt_bps 500, pool_assets [USDC, XLM]",
                          lambda after, before, target: [(f"stored target {'none' if target is None else 'present'}, expected removed", target is None)])
    return {**plan, "resources": True}


def short_off(a):
    p = positions(VAULT)
    supply_elsewhere = [k for k in p["supply"] if k != str(view(POOL, "get_reserve", asset=USDC)["config"]["index"])]

    def matches_manifest(after, before, target):
        expected = {k: v for k, v in FLAG.items() if k not in NOT_CONFIG}
        expected["aqua_pools"] = r2.pools_of(expected["aqua_pools"])
        return [(f"config().{k} {'equals' if after.get(k) == expected.get(k) else 'differs from'} vaults.flagship.{k} of {r2.OUTPUT.name}",
                 after.get(k) == expected.get(k)) for k in sorted(set(after) | set(expected))]
    return configure_plan(LONG, [(f"the vault's pool position: collateral {p['collateral']}, liabilities {p['liabilities']}; expected none of either",
                                  not p["collateral"] and not p["liabilities"]),
                                 (f"the vault's pool supply {p['supply']}: none outside the USDC reserve", not supply_elsewhere)],
                          "configure back: config() as read now with borrowing false, max_debt_bps 0, pool_assets [USDC]", matches_manifest)


def price_age(a):
    return configure_plan({"max_price_age": a.seconds}, [], f"configure with config() as read now, max_price_age changed to {a.seconds} only",
                          lambda after, before, target: [(f"stored target {'present' if target else 'none'}, before {'present' if before else 'none'}",
                                                          (target is None) == (before is None))])


def aggregator(pause):
    paused = view(AGGREGATOR, "config")["paused"]

    def read_back():
        now = view(AGGREGATOR, "config")["paused"]
        return {"paused": now}, [(f"aggregator config().paused {now}, expected {pause}", now is pause)]
    return {"signer": ADMIN, "contract": AGGREGATOR, "method": "pause" if pause else "unpause", "args": {}, "read_back": read_back,
            "checks": [(f"aggregator config().paused {paused}, expected {not pause}", paused is (not pause))],
            "text": f"{'pause' if pause else 'unpause'} the Etesia copy of the Soroswap aggregator", "before": {"paused": paused}}


def submit_plan(signer, requests, checks, text, read_back, **extra):
    who = stack.EXPECTED[signer]
    return {"signer": signer, "contract": POOL, "method": "submit", "checks": checks, "read_back": read_back, "text": text,
            "args": {"from": who, "spender": who, "to": who, "requests": [{"request_type": t, "address": x, "amount": str(n)} for t, x, n in requests]}, **extra}


def pool_read_back(account, tokens):
    def read_back():
        reads, p = pool_reads(), positions(account)
        rows = {SYMBOL[t]: reserve_row(reads, t) for t in tokens}
        return {"positions": described(p, reads), "reserves": rows, "health_bps": health_bps(reads, p), "ledger": stack.latest()[0]}, []
    return read_back


def borrow_usdc(a):
    borrower, reads = stack.EXPECTED[BORROWER], pool_reads()
    p = positions(borrower)
    after = {k: dict(v) for k, v in p.items()}
    x, u = reads[XLM]["reserve"]["data"], reads[USDC]["reserve"]["data"]
    if a.xlm:
        after["collateral"][index(reads, XLM)] = after["collateral"].get(index(reads, XLM), 0) + a.xlm * RATE // int(x["b_rate"])
    after["liabilities"][index(reads, USDC)] = after["liabilities"].get(index(reads, USDC), 0) + -(-a.usdc * RATE // int(u["d_rate"]))
    supply, debt = totals(reads[USDC]["reserve"])
    now_health, new_health, util = health_bps(reads, p), health_bps(reads, after), util_bps(supply, debt + a.usdc)
    max_util = reads[USDC]["reserve"]["config"]["max_util"] / 1000
    requests = ([(COLLATERAL, XLM, a.xlm)] if a.xlm else []) + [(BORROW, USDC, a.usdc)]
    return submit_plan(BORROWER, requests, [
        (f"the borrower's health after the call {new_health} bps (now {now_health}), at prices {compact({SYMBOL[t]: r['price'] for t, r in reads.items()})}; "
         f"above {MIN_HEALTH_BPS}", isinstance(new_health, int) and new_health > MIN_HEALTH_BPS),
        (f"the pool's USDC utilisation after the call {util:.1f} bps (supply {stack.units(supply)}, debt {stack.units(debt)} + {stack.units(a.usdc)}); "
         f"under max_util {max_util:.0f} bps", util is not None and util < max_util)],
        (f"supply {stack.units(a.xlm)} XLM as collateral (request {COLLATERAL}), then " if a.xlm else "") + f"borrow {stack.units(a.usdc)} USDC (request {BORROW})",
        pool_read_back(borrower, (USDC,)), before={"positions": described(p, reads), "usdc_reserve": reserve_row(reads, USDC)})


def repay_usdc(a):
    borrower, reads = stack.EXPECTED[BORROWER], pool_reads()
    p, held = positions(borrower), usdc_of(borrower)
    owed = p["liabilities"].get(index(reads, USDC), 0)
    debt = -(-owed * int(reads[USDC]["reserve"]["data"]["d_rate"]) // RATE)
    return submit_plan(BORROWER, [(REPAY, USDC, held)], [
        (f"the borrower's USDC debt {stack.units(debt)} ({owed} d-tokens); expected some", owed > 0),
        (f"the borrower holds {stack.units(held)} USDC; expected some", held > 0)],
        f"repay with all the USDC the borrower holds, {stack.units(held)} (request {REPAY}); the pool returns what exceeds the debt",
        pool_read_back(borrower, (USDC,)), before={"positions": described(p, reads), "usdc_held": held})


def xlm_util(a):
    lender, reads = stack.EXPECTED[LENDER], pool_reads()
    r = reads[XLM]["reserve"]
    supply, debt = totals(r)
    keep = -(-debt * 10_000 // a.bps)  # the supply at which the utilisation reads a.bps (at most)
    withdraw = supply - keep
    b = positions(lender)["supply"].get(index(reads, XLM), 0)
    held = b * int(r["data"]["b_rate"]) // RATE
    max_util = r["config"]["max_util"] / 1000
    now = util_bps(supply, debt)

    def read_back():
        reads_after = pool_reads()
        return {"xlm_reserve": reserve_row(reads_after, XLM), "withdrawn": withdraw, "ledger": stack.latest()[0]}, []
    return submit_plan(LENDER, [(WITHDRAW, XLM, withdraw)], [
        (f"{a.bps} bps under the XLM reserve's max_util {max_util:.0f} bps", a.bps < max_util),
        (f"the XLM utilisation now {now:.1f} bps (supply {stack.units(supply)}, debt {stack.units(debt)}): under {a.bps}", now is not None and now < a.bps),
        (f"the withdrawal {stack.units(withdraw)} XLM within the lender's supply {stack.units(held)}", 0 < withdraw <= held)],
        f"withdraw {stack.units(withdraw)} XLM of supply (request {WITHDRAW}) so that the XLM utilisation reads {util_bps(keep, debt):.1f} bps "
        f"(supply left {stack.units(keep)}); the pool refuses a withdrawal only at 100 % utilisation, not at max_util",
        read_back, record={"withdrawn": withdraw, "target_bps": a.bps}, before={"xlm_reserve": reserve_row(reads, XLM)})


def xlm_record(out):
    """(ledger, withdrawn) of the latest xlm-util receipt, and whether an xlm-restore receipt follows it."""
    found = sorted((int(m[1]), f) for f in out.glob("xlm-*.json") if (m := re.fullmatch(r"xlm-(?:util|restore)-(\d+)\.json", f.name)))
    utils = [(ledger, f) for ledger, f in found if f.name.startswith("xlm-util-")]
    if not utils:
        return None, None, False
    ledger, f = utils[-1]
    return ledger, json.loads(f.read_text())["withdrawn"], any(l > ledger for l, g in found if g.name.startswith("xlm-restore-"))


def xlm_restore(a):
    ledger, withdrawn, restored = xlm_record(a.out)

    def read_back():
        return {"xlm_reserve": reserve_row(pool_reads(), XLM), "ledger": stack.latest()[0]}, []
    return submit_plan(LENDER, [(SUPPLY, XLM, withdrawn or 0)], [
        (f"an xlm-util record in {a.out}: " + (f"ledger {ledger}, withdrawn {stack.units(withdrawn)} XLM" if ledger else "none"), ledger is not None),
        ("no xlm-restore receipt after it" if ledger else "no record to restore", ledger is not None and not restored)],
        f"supply back {stack.units(withdrawn or 0)} XLM (request {SUPPLY}), the amount xlm-util recorded", read_back, record={"xlm_util_ledger": ledger})


def dfx_reads(account=None):
    f = funds()
    return {"idle": int(f["idle_amount"]), "invested": int(f["invested_amount"]), "adapter_balance": adapter_balance(),
            **({"shares": int(view(DFX, "balance", id=account)), "usdc": usdc_of(account)} if account else {}), "ledger": stack.latest()[0]}


def dfx_deposit(a):
    d = stack.EXPECTED[DRILL]
    before, held = dfx_reads(d), usdc_of(d)

    def read_back():
        after = dfx_reads(d)
        return {**after, "shares_minted": after["shares"] - before["shares"], "adapter_balance_change": after["adapter_balance"] - before["adapter_balance"]}, []
    return {"signer": DRILL, "contract": DFX, "method": "deposit", "resources": True, "read_back": read_back, "before": before,
            "args": {"amounts_desired": [str(a.amount)], "amounts_min": [str(a.amount)], "from": d, "invest": a.invest},
            "checks": [(f"{DRILL} holds {stack.units(held)} USDC; the deposit needs {stack.units(a.amount)}", held >= a.amount)],
            "text": f"deposit {stack.units(a.amount)} USDC in the DeFindex vault, invest {a.invest}"}


def dfx_withdraw(a):
    d = stack.EXPECTED[DRILL]
    before, decimals = dfx_reads(d), view(DFX, "decimals")
    checks = [(f"DeFindex vault decimals() {decimals}, expected 7 (the --shares scale)", decimals == 7),
              (f"{DRILL} holds {stack.units(before['shares'])} DeFindex shares; the withdrawal needs {stack.units(a.shares)}", before["shares"] >= a.shares)]
    mins = ["0"]
    if all(ok for _, ok in checks):
        ok, out = simulate(DRILL, DFX, "withdraw", {"withdraw_shares": str(a.shares), "min_amounts_out": ["0"], "from": d})
        checks.append((f"withdraw simulated with minimum 0: {compact(out)}", ok))
        mins = [str(int(x) * 99 // 100) for x in out] if ok else mins

    def read_back():
        after = dfx_reads(d)
        return {**after, "usdc_received": after["usdc"] - before["usdc"], "adapter_balance_change": after["adapter_balance"] - before["adapter_balance"]}, []
    return {"signer": DRILL, "contract": DFX, "method": "withdraw", "resources": True, "read_back": read_back, "before": before, "checks": checks,
            "args": {"withdraw_shares": str(a.shares), "min_amounts_out": mins, "from": d},
            "text": f"withdraw {stack.units(a.shares)} DeFindex shares, minimum amounts the simulation's less 1 %"}


def dfx_rebalance(a, kind):
    before = dfx_reads()
    have, name = (before["idle"], "DeFindex idle funds") if kind == "Invest" else (before["adapter_balance"], "the adapter's balance for the DeFindex vault")

    def read_back():
        return dfx_reads(), []
    return {"signer": EXECUTOR, "contract": DFX, "method": "rebalance", "resources": True, "read_back": read_back, "before": before,
            "args": {"caller": EXECUTOR_ADDRESS, "instructions": [{kind: [ADAPTER, str(a.amount)]}]},
            "checks": [(f"{name} {stack.units(have)} USDC; the {kind} needs {stack.units(a.amount)}", have >= a.amount)],
            "text": f"rebalance with one {kind} of {stack.units(a.amount)} USDC on the adapter, as the Rebalance Manager"}


def maintain(a):
    if a.call == "extend_ttl":
        # The keeper's owners (keeper.py _expiring): the fee recipient, the vault (the seed shares) and the adapter, then the
        # indexer's holders, of which it sends only those whose entry is within 172,800 ledgers of its end; no spenders.
        args = {"owners": [view(VAULT, "config")["fees"]["recipient"], VAULT, ADAPTER], "spenders": []}
        text = ("extend_ttl with the keeper's fixed owners (fee recipient, vault, adapter) and no spenders; the contract extends an entry only "
                "below its threshold of 172,800 ledgers")
    else:
        args, text = {}, "checkpoint_fees (no arguments), as the keeper sends it while a mark is stale"
    return {"signer": EXECUTOR, "contract": VAULT, "method": a.call, "args": args, "checks": [], "text": text}


def status(a):
    ledger, now = stack.latest()
    print(f"ledger {ledger}, close time {now}")
    show = lambda name, value: print(f"{name}: {compact(value)}", flush=True)
    show("config()", attempt(vault_config))
    state = view(VAULT, "state")
    show("state()", state)
    print(f"  the turnover window opened at ledger {state['window_ledger']}; a new one opens at the first execute from ledger "
          f"{state['window_ledger'] + WINDOW} ({state['window_ledger'] + WINDOW - ledger:+} ledgers from now)")
    show("holdings()", attempt(view, VAULT, "holdings"))
    show("total_assets()", attempt(view, VAULT, "total_assets"))
    target = attempt(r2.target)
    show("stored target", "none" if target is None else target)
    reads, p = pool_reads(), positions(VAULT)
    show("vault's pool positions", described(p, reads))
    show("pool status", view(POOL, "get_config")["status"])
    for t in reads:
        show(f"reserve {SYMBOL[t]}", reserve_row(reads, t))
    usdc = reads[USDC]["reserve"]
    collateral = p["collateral"].get(index(reads, USDC), 0) * int(usdc["data"]["b_rate"]) // RATE
    print(f"pool's free USDC {stack.units(reads[USDC]['free'])} against twice the vault's USDC collateral {stack.units(2 * collateral)}: "
          f"{'below' if reads[USDC]['free'] < 2 * collateral else 'not below'}")
    if p["liabilities"]:
        show("vault's health (bps, Blend's formula at the pool oracle's prices)", health_bps(reads, p))
    for owner in a.owner or []:
        shares = int(view(VAULT, "balance", id=owner))
        show(f"owner {owner}", {"shares": shares, "claim": attempt(view, VAULT, "convert_to_assets", shares=shares),
                                 "max_withdraw": attempt(view, VAULT, "max_withdraw", owner=owner)})
    show(f"adapter {ADAPTER} balance(DeFindex vault)", attempt(adapter_balance))
    show(f"DeFindex vault {DFX} fetch_total_managed_funds()", attempt(view, DFX, "fetch_total_managed_funds"))
    show(f"aggregator {AGGREGATOR} config().paused", view(AGGREGATOR, "config")["paused"])


def sim_refusals(a):
    f, supply = attempt(funds), int(view(DFX, "total_supply"))
    one = -(-S * supply // int(f["total_amount"])) if isinstance(f, dict) and int(f["total_amount"]) else None
    for owner in a.owner:
        items = [("total_assets", ADMIN, VAULT, "total_assets", {}), ("max_withdraw(owner)", ADMIN, VAULT, "max_withdraw", {"owner": owner}),
                 ("vault withdraw of 1 USDC by the owner", owner, VAULT, "withdraw", {"assets": S, "receiver": owner, "owner": owner, "operator": owner}),
                 ("DeFindex deposit of 1 USDC by the owner (invest false)", owner, DFX, "deposit",
                  {"amounts_desired": [str(S)], "amounts_min": [str(S)], "from": owner, "invest": "false"}),
                 (f"DeFindex withdraw of 1 USDC by the owner: {stack.units(one) if one else '1 (the funds read refused)'} shares", owner, DFX, "withdraw",
                  {"withdraw_shares": str(one or S), "min_amounts_out": ["0"], "from": owner}),
                 ("DeFindex rebalance Invest of 1 USDC", EXECUTOR, DFX, "rebalance", {"caller": EXECUTOR_ADDRESS, "instructions": [{"Invest": [ADAPTER, str(S)]}]})]
        print(f"owner {owner}")
        for name, signer, contract, method, args in items:
            source = stack.EXPECTED.get(signer, signer)
            try:
                result = "answers " + compact(stack.invoke(contract, method, source=source, send=False, **args)[0])
            except CliError as error:
                result = "refused: " + refusal(error)
            ledger, now = stack.latest()
            print(f"  {name} ({contract} {method} {compact(args)}, from {source}), at ledger {ledger} closed {now}: {result}", flush=True)
    ledger, now = stack.latest()
    for asset in (x["address"] for x in FLAG["assets"] if x["kind"] != "Settlement"):
        mark = attempt(view, PROVIDER, "mark", asset=asset)
        age = f"age {now - int(mark['timestamp'])} s" if isinstance(mark, dict) else mark
        print(f"mark {SYMBOL[asset]} {compact(mark)}: {age} at ledger {ledger} closed {now} (config().max_price_age {view(VAULT, 'config')['max_price_age']})")


def manifest_short(a):
    text = r2.OUTPUT.read_text()
    data = json.loads(text)
    flagship = data["vaults"]["flagship"]
    rows = [(f"{r2.OUTPUT.relative_to(stack.ROOT)} sha256 {hashlib.sha256(text.encode()).hexdigest()}; its formatting reproduced by json.dumps(indent=2)",
             json.dumps(data, indent=2) + "\n" == text),
            (f"its flagship {compact({k: flagship[k] for k in LONG})}, expected the long-only configuration", {k: flagship[k] for k in LONG} == LONG)]
    for t, ok in rows:
        print(f"  precheck {'ok' if ok else 'FAILED'}: {t}")
    if not all(ok for _, ok in rows):
        sys.exit("manifest-short: stopped by a precheck; nothing written")
    flagship.update(SHORT)  # the keys exist: their order is kept
    data["label"] += SHORT_LABEL
    new = json.dumps(data, indent=2) + "\n"
    print("".join(difflib.unified_diff(text.splitlines(True), new.splitlines(True), str(r2.OUTPUT.relative_to(stack.ROOT)),
                                       str(SHORT_OUTPUT.relative_to(stack.ROOT)))), end="")
    print(f"sha256 of the text: {hashlib.sha256(new.encode()).hexdigest()}")
    if not a.yes:
        return print("nothing written; rerun with --yes to write (sends nothing)")
    SHORT_OUTPUT.write_text(new)
    print("wrote", SHORT_OUTPUT.relative_to(stack.ROOT), hashlib.sha256(SHORT_OUTPUT.read_bytes()).hexdigest())


def bps(text):
    n = int(text)
    if not UTIL_BPS[0] <= n <= UTIL_BPS[1]:
        raise argparse.ArgumentTypeError(f"{n}: accepted {UTIL_BPS[0]} to {UTIL_BPS[1]}")
    return n


def parser():
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--yes", action="store_true", help="send (manifest-short: write); without it nothing is sent")
    common.add_argument("--out", type=Path, default=stack.OUT / "t3-17", help="receipts, read-backs and simulation resources (default %(default)s)")
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0], formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="mode", required=True)
    add = lambda name, text: sub.add_parser(name, parents=[common], help=text)
    add("status", "reads only").add_argument("--owner", action="append", help="an owner whose claim and max_withdraw are read (repeatable)")
    add("short-on", "etesia-admin: configure borrowing true, max_debt_bps 500, pool_assets USDC and XLM")
    add("short-off", "etesia-admin: configure back to the release 2 manifest")
    add("price-age", "etesia-admin: configure max_price_age only").add_argument("--seconds", type=int, choices=PRICE_AGES, required=True)
    add("agg-pause", "etesia-admin: pause the aggregator copy")
    add("agg-unpause", "etesia-admin: unpause the aggregator copy")
    m = add("borrow-usdc", "etesia-t3-borrower: one submit, XLM collateral if given, then a USDC borrow")
    m.add_argument("--usdc", type=amount, required=True)
    m.add_argument("--xlm", type=amount)
    add("repay-usdc", "etesia-t3-borrower: one submit, repay the USDC debt with the USDC held")
    add("xlm-util", "etesia-t3-lender: withdraw XLM supply to a utilisation").add_argument("--bps", type=bps, required=True)
    add("xlm-restore", "etesia-t3-lender: supply back what xlm-util recorded")
    m = add("dfx-deposit", "etesia-exit-drill: DeFindex deposit")
    m.add_argument("--amount", type=amount, required=True)
    m.add_argument("--invest", choices=("true", "false"), required=True)
    add("dfx-withdraw", "etesia-exit-drill: DeFindex withdraw").add_argument("--shares", type=amount, required=True)
    add("dfx-invest", "etesia-executor: DeFindex rebalance, one Invest").add_argument("--amount", type=amount, required=True)
    add("dfx-unwind", "etesia-executor: DeFindex rebalance, one Unwind").add_argument("--amount", type=amount, required=True)
    add("maintain", "etesia-executor: extend_ttl or checkpoint_fees").add_argument("--call", choices=("extend_ttl", "checkpoint_fees"), required=True)
    add("sim-refusals", "simulations only").add_argument("--owner", action="append", required=True)
    add("manifest-short", f"writes {SHORT_OUTPUT.relative_to(stack.ROOT)} (only with --yes; sends nothing)")
    return p


PLANS = {"short-on": short_on, "short-off": short_off, "price-age": price_age, "agg-pause": lambda a: aggregator(True),
         "agg-unpause": lambda a: aggregator(False), "borrow-usdc": borrow_usdc, "repay-usdc": repay_usdc, "xlm-util": xlm_util,
         "xlm-restore": xlm_restore, "dfx-deposit": dfx_deposit, "dfx-withdraw": dfx_withdraw, "dfx-invest": lambda a: dfx_rebalance(a, "Invest"),
         "dfx-unwind": lambda a: dfx_rebalance(a, "Unwind"), "maintain": maintain}


# Both the RPC this script reads and the network the CLI signs for must be testnet.
if __name__ == "__main__":
    args = parser().parse_args()
    cli_network = json.loads(stack.command(["network", "info", "--network", "testnet", "--output", "json"])[0])
    if not stack.PASSPHRASE == stack.rpc("getNetwork")["passphrase"] == R2["passphrase"] == r1.deps["passphrase"] == cli_network["passphrase"]:
        sys.exit("Refuse: testnet only")
    args.out = args.out if args.out.is_absolute() else stack.ROOT / args.out
    try:
        if args.mode in PLANS:
            run(args.mode, PLANS[args.mode](args), args.yes, args.out)
        else:
            {"status": status, "sim-refusals": sim_refusals, "manifest-short": manifest_short}[args.mode](args)
    except CliError as error:
        sys.exit(f"{args.mode}: a read was refused: {refusal(error)}; nothing sent")
