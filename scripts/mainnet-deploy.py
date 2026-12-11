#!/usr/bin/env python3
"""Mainnet deployment of the pricing provider and the vault from a manifest in the shape of deploy/mainnet/manifest.json,
and its testnet rehearsal: the network is the manifest's passphrase, mainnet or testnet only. This script never signs or
sends a transaction: the Stellar CLI runs with an empty configuration directory, so it has no identity to sign with, and
each transaction is built with --build-only and only simulated.
Run: python3 scripts/mainnet-deploy.py <command> --manifest <path> [--assets <dir>]
  build <upload-pricing|upload-vault|deploy-pricing|deploy-vault> --source <G address> --out <dir> --assets <dir>
      the unsigned transaction, simulated, in <dir>/<step>.xdr with its decoding <dir>/<step>.json; prints its hash.
  check <xdr file>
      offline: compares the transaction with the manifest and deploy/releases/SHA256SUMS, field by field.
  readback
      after the deployment: reads both instances and compares them with the manifest.
The release is the manifest's release.tag and its hashes are the lines of deploy/releases/SHA256SUMS for that tag. With
--assets, each release asset must match its line before anything else runs. The CLI is .tooling/bin/stellar of this
repository unless ETESIA_STELLAR_CLI names another. The mainnet RPC is ETESIA_MAINNET_RPC_URL; its value is never printed.
The CLI refuses --build-only with --wasm-hash ("Must provide either --wasm or --wasm-hash"), so a deployment names the
verified release asset with --wasm; with --build-only the CLI only hashes the file, and check compares that hash with the list.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
SUMS = ROOT / "deploy/releases/SHA256SUMS"
CLI = os.environ.get("ETESIA_STELLAR_CLI") or str(ROOT / ".tooling/bin/stellar")
MAINNET, TESTNET = "Public Global Stellar Network ; September 2015", "Test SDF Network ; September 2015"
TESTNET_RPC = "https://soroban-testnet.stellar.org"
UNUSED_RPC = "http://127.0.0.1:9"  # `contract id wasm` wants an RPC URL and never calls it
FILES = {"pricing": "etesia-pricing.wasm", "vault": "etesia-vault.wasm"}
STEPS = ("upload-pricing", "upload-vault", "deploy-pricing", "deploy-vault")
CONFIG = ("assets", "usdc", "oracle", "router", "route_contracts", "aqua_pools", "pool", "pool_assets", "admin", "executor", "guardian", "fees",
          "borrowing", "max_price_age", "max_slippage_bps", "max_leg_bps", "max_turnover_bps", "max_loss_bps", "cooldown", "max_debt_bps",
          "min_health_bps", "max_health_bps")  # the vault's Config, in contracts/vault/src/types.rs
NOT_CONFIG = ("id", "ledger", "locked", "schema_version", "salt", "adapter")
ABSENT = "(absent)"
EMPTY = tempfile.TemporaryDirectory(prefix="stellar-empty-")
ENV = {**{k: v for k, v in os.environ.items() if not k.startswith("STELLAR_")}, "STELLAR_CONFIG_HOME": EMPTY.name, "XDG_CONFIG_HOME": EMPTY.name,
       "XDG_DATA_HOME": EMPTY.name, "XDG_CACHE_HOME": EMPTY.name, "STELLAR_NO_CACHE": "true"}
RPC = None


def redact(text):
    return text.replace(RPC, "$ETESIA_MAINNET_RPC_URL") if RPC and RPC != TESTNET_RPC else text


def cli(*args, show=True):
    if show:
        print("$", redact(shlex.join(["stellar", *args])), flush=True)
    result = subprocess.run([CLI, *args], text=True, capture_output=True, env=ENV)
    if result.returncode:
        sys.exit(f"stellar {' '.join(args[:2])} failed:\n{redact(result.stderr.strip())}")
    return result.stdout.strip()


def network(m, online):
    """The manifest's passphrase; online, the RPC's passphrase must be the same."""
    global RPC
    passphrase = m["passphrase"]
    if passphrase not in (MAINNET, TESTNET):
        sys.exit(f"refuse: the manifest's passphrase {passphrase!r} is neither mainnet's nor testnet's")
    name = "mainnet" if passphrase == MAINNET else "testnet"
    if online:
        RPC = os.environ.get("ETESIA_MAINNET_RPC_URL") if name == "mainnet" else TESTNET_RPC
        if not RPC:
            sys.exit("refuse: ETESIA_MAINNET_RPC_URL is not set")
        request = urllib.request.Request(RPC, data=json.dumps({"jsonrpc": "2.0", "id": 1, "method": "getNetwork"}).encode(),
                                         headers={"Content-Type": "application/json", "User-Agent": "etesia-mainnet-deploy"})
        try:
            answer = json.load(urllib.request.urlopen(request, timeout=30))["result"]["passphrase"]
        except Exception as error:
            sys.exit(f"refuse: the RPC did not answer getNetwork: {redact(str(error))}")
        if answer != passphrase:
            sys.exit(f"refuse: the RPC reports the passphrase {answer!r}, the manifest {passphrase!r}")
        print(f"network {name}: the RPC reports the manifest's passphrase", flush=True)
    return passphrase


def rpc_args(passphrase):
    return ["--rpc-url", RPC, "--network-passphrase", passphrase]


def listed(m):
    """{kind: hash} of the manifest's release tag in SHA256SUMS; a hash recorded in the manifest must be the same."""
    tag, lines = m["release"]["tag"], dict(reversed(line.split()[:2]) for line in SUMS.read_text().splitlines() if line.strip())
    hashes = {kind: lines.get(f"{tag}/{name}") for kind, name in FILES.items()}
    if missing := [f"{tag}/{FILES[k]}" for k, h in hashes.items() if h is None]:
        sys.exit(f"refuse: deploy/releases/SHA256SUMS has no line for {', '.join(missing)} (release.tag of the manifest)")
    for kind, name in FILES.items():
        recorded = (m["release"].get("wasm") or {}).get(name)
        if recorded is not None and recorded != hashes[kind]:
            sys.exit(f"refuse: release.wasm.{name} is {recorded}, SHA256SUMS lists {hashes[kind]} for {tag}")
    return hashes


def verify_assets(folder, hashes, tag):
    for kind, name in FILES.items():
        path = folder / name
        digest = hashlib.sha256(path.read_bytes()).hexdigest() if path.is_file() else "missing"
        print(f"asset {path}: sha256 {digest}, SHA256SUMS {tag}/{name} {hashes[kind]}", flush=True)
        if digest != hashes[kind]:
            sys.exit("refuse: a release asset differs from deploy/releases/SHA256SUMS")


def contract_id(deployer, salt, passphrase):
    return cli("contract", "id", "wasm", "--salt", salt, "--source-account", deployer, "--network-passphrase", passphrase, "--rpc-url", UNUSED_RPC, show=False)


def nulls(value, path):
    if value is None:
        return [path]
    if isinstance(value, dict):
        return [n for k, v in value.items() for n in nulls(v, f"{path}.{k}")]
    if isinstance(value, list):
        return [n for i, v in enumerate(value) for n in nulls(v, f"{path}[{i}]")]
    return []


def plan(m, kind, passphrase):
    """Deployer, salt, contract id and constructor arguments of a deployment, from the manifest only."""
    p, f, seed = m["provider"], m["vaults"]["flagship"], m["seed"]
    needed = {"provider.authority": p.get("authority"), "provider.salt": p.get("salt")}
    if kind == "pricing":
        needed["provider.config"] = p.get("config")
    else:
        if (fields := sorted(set(f) - set(NOT_CONFIG))) != sorted(CONFIG):
            sys.exit(f"refuse: vaults.flagship has the keys {fields} besides {list(NOT_CONFIG)}; the vault's Config has {list(CONFIG)}")
        needed |= {"vaults.flagship.salt": f.get("salt"), "seed.payer": seed.get("payer"), "seed.usdc": seed.get("usdc"),
                   **{f"vaults.flagship.{k}": f[k] for k in CONFIG if k != "pool"}}  # pool is an Option: null is a value
    if missing := [n for k, v in needed.items() for n in nulls(v, k)]:
        sys.exit("refuse: null in the manifest: " + ", ".join(missing))
    if bad := [k for k, v in needed.items() if k.endswith(".salt") and not re.fullmatch("[0-9a-f]{64}", v)]:
        sys.exit(f"refuse: {', '.join(bad)} must be 64 lower-case hex characters")
    provider = contract_id(p["authority"], p["salt"], passphrase)
    if kind == "pricing":
        return {"deployer": p["authority"], "salt": p["salt"], "id": provider, "args": {"c": p["config"], "authority": p["authority"]}}
    if seed["payer"] != f["admin"]:
        sys.exit("refuse: seed.payer differs from vaults.flagship.admin: not supported")
    if f["oracle"] != provider:
        sys.exit(f"refuse: vaults.flagship.oracle is {f['oracle']}; the provider deployed by {p['authority']} at provider.salt is {provider}")
    return {"deployer": f["admin"], "salt": f["salt"], "id": contract_id(f["admin"], f["salt"], passphrase), "provider": provider,
            "seed": round(seed["usdc"] * 10**7), "args": {"config": {k: f[k] for k in CONFIG}, "seed_from": seed["payer"]}}


def arguments(kwargs):
    return [a for k, v in kwargs.items() for a in ("--" + k.replace("_", "-"), json.dumps(v, separators=(",", ":")) if isinstance(v, (dict, list)) else str(v))]


def fetch(passphrase, *args):
    return json.loads(cli("ledger", "entry", "fetch", *args, *rpc_args(passphrase)))


def executable(contract, passphrase):
    """(code hash, "stellar-asset" or None when there is no instance; latest ledger of the read)."""
    answer = fetch(passphrase, "contract-data", "--contract", contract, "--instance")
    if not answer["entries"]:
        return None, answer["latestLedger"]
    code = answer["entries"][0]["val"]["contract_data"]["val"]["contract_instance"]["executable"]
    return ("stellar-asset" if code == "stellar_asset" else code["wasm"]), answer["latestLedger"]


def fees(envelope):
    t = envelope["tx"]["tx"]
    resource = int(t["ext"]["v1"]["resource_fee"]) if isinstance(t["ext"], dict) else 0
    return f"fee {t['fee']} stroops ({t['fee'] / 10**7:.7f} XLM): resource fee {resource} ({resource / 10**7:.7f} XLM), inclusion fee {t['fee'] - resource}"


def build(m, step, source, out, assets, passphrase, hashes):
    kind, name = step.split("-")[1], FILES[step.split("-")[1]]
    net, tail = rpc_args(passphrase), []
    if step.startswith("upload"):
        if fetch(passphrase, "contract-code", "--wasm-hash", hashes[kind])["entries"]:
            return print(f"code {hashes[kind]} ({name}) is on the network already; nothing built")
        args = ["contract", "upload", "--wasm", str(assets / name), "--optimize=false"]
    else:
        p = plan(m, kind, passphrase)
        if source != p["deployer"]:
            sys.exit(f"refuse: --source {source} is not the deployer {p['deployer']} (the manifest's {'authority' if kind == 'pricing' else 'admin'})")
        if kind == "vault" and executable(p["provider"], passphrase)[0] is None:
            sys.exit(f"refuse: the provider {p['provider']} is not on the network yet; deploy-pricing comes first")
        print(f"contract id {p['id']} (deployer {p['deployer']}, salt {p['salt']})", flush=True)
        args, tail = ["contract", "deploy", "--wasm", str(assets / name), "--salt", p["salt"], "--optimize=false"], ["--", *arguments(p["args"])]
    out.mkdir(parents=True, exist_ok=True)
    built, simulated = out / f"{step}.built.xdr", out / f"{step}.xdr"
    built.write_text(cli(*args, "--source-account", source, *net, "--build-only", *tail) + "\n")
    simulated.write_text(cli("tx", "simulate", "--instruction-leeway", "1000000", "--source-account", source, *net, str(built)) + "\n")
    (out / f"{step}.json").write_text(cli("tx", "decode", "--output", "json-formatted", str(simulated)) + "\n")
    envelope = json.loads(cli("tx", "decode", str(simulated), show=False))
    print(f"wrote {simulated} and {out / f'{step}.json'}\n{fees(envelope)}\n"
          f"transaction hash: {cli('tx', 'hash', '--network-passphrase', passphrase, str(simulated))}")


def native(v):
    """A decoded ScVal as JSON: a map as an object, an enum variant as [name, value...], integers as numbers."""
    if v == "void":
        return None
    (kind, x), = v.items()
    if kind == "vec":
        return [native(e) for e in x]
    if kind == "map":
        return {native(e["key"]): native(e["val"]) for e in x}
    return int(x) if kind in ("u32", "i32", "u64", "i64", "u128", "i128") else x


def scval_form(value):
    """A manifest value as native() returns its ScVal: an enum variant {"Name": v} as ["Name", v]."""
    if isinstance(value, dict):
        if len(value) == 1 and next(iter(value))[:1].isupper():
            (k, v), = value.items()
            return [k, scval_form(v)]
        return {k: scval_form(v) for k, v in value.items()}
    return [scval_form(v) for v in value] if isinstance(value, list) else value


def flat(value, path):
    if isinstance(value, dict) and value:
        return {k: v for key, x in value.items() for k, v in flat(x, f"{path}.{key}" if path else key).items()}
    if isinstance(value, list) and value:
        return {k: v for i, x in enumerate(value) for k, v in flat(x, f"{path}[{i}]").items()}
    return {path: value}


def same(a, b):
    return json.dumps(a, sort_keys=True) == json.dumps(b, sort_keys=True)


def value_rows(prefix, expected, actual):
    e, a = flat(expected, prefix), flat(actual, prefix)
    return [(k, e.get(k, ABSENT), a.get(k, ABSENT)) for k in [*e, *(k for k in a if k not in e)]]


def invocation(contract, function, args, subs):
    return {"function": {"contract_fn": {"contract_address": contract, "function_name": function, "args": args}}, "sub_invocations": subs}


def compare(m, envelope, passphrase, hashes):
    """The rows (field, expected, actual) of check."""
    tag, p, f = m["release"]["tag"], m["provider"], m["vaults"]["flagship"]
    rows = [("envelope", "tx", next(iter(envelope)))]
    if rows[0][2] != "tx":
        return rows
    t = envelope["tx"]["tx"]
    ops = t["operations"]
    rows += [("signatures", [], envelope["tx"]["signatures"]), ("operations", 1, len(ops)),
             ("simulated (resources and resource fee)", True, isinstance(t["ext"], dict) and "v1" in t["ext"])]
    if len(ops) != 1:
        return rows
    body = ops[0]["body"].get("invoke_host_function", {})
    function, auth = body.get("host_function", {}), body.get("auth")
    rows.append(("operation source account", None, ops[0]["source_account"]))
    if "upload_contract_wasm" in function:
        digest = hashlib.sha256(bytes.fromhex(function["upload_contract_wasm"])).hexdigest()
        kind = next((k for k, h in hashes.items() if h == digest), None)
        return rows + [("operation", "upload_contract_wasm", "upload_contract_wasm"), ("source account (uploader)", m.get("uploader"), t["source_account"]),
                       (f"uploaded code sha256 ({tag}/{FILES[kind]})" if kind else f"uploaded code sha256 ({tag}, either file)",
                        hashes[kind] if kind else hashes, digest), ("authorization entries", [], auth)]
    create = function.get("create_contract_v2")
    rows.append(("operation", "create_contract_v2", next(iter(function), None)))
    if not create:
        return rows
    preimage = create["contract_id_preimage"].get("address", {})
    kind = {p.get("salt"): "pricing", f.get("salt"): "vault"}.get(preimage.get("salt"))
    rows.append(("salt", {"provider.salt": p.get("salt"), "vaults.flagship.salt": f.get("salt")} if kind is None else preimage["salt"], preimage.get("salt")))
    if kind is None:
        return rows
    d = plan(m, kind, passphrase)
    natives = [native(a) for a in create["constructor_args"]]
    expected = scval_form(d["args"])
    if kind == "vault":
        expected["config"]["assets"] = [{**a, "kind": [a["kind"]]} for a in expected["config"]["assets"]]
    rows += [("deployment, by its salt; contract id from deployer and salt", f"deploy-{kind} at {d['id']}", f"deploy-{kind} at {d['id']}"),
             ("source account (the deployer)", d["deployer"], t["source_account"]), ("deployer", d["deployer"], preimage.get("address")),
             (f"executable wasm hash ({tag}/{FILES[kind]})", hashes[kind], create["executable"].get("wasm")),
             ("constructor argument count", len(expected), len(natives))]
    rows += value_rows("", expected, dict(zip(expected, natives)))
    subs = []
    if kind == "vault":
        transfer = invocation(f["usdc"], "transfer", [{"address": m["seed"]["payer"]}, {"address": d["id"]}, {"i128": str(d["seed"])}], [])
        subs = [invocation(d["id"], "__constructor", create["constructor_args"], [transfer])]
    tree = {"function": {"create_contract_v2_host_fn": create}, "sub_invocations": subs}
    rows.append(("authorization entries", 1, len(auth)))
    if len(auth) != 1:
        return rows
    entry, root = auth[0], auth[0]["root_invocation"]
    rows += [("authorization credentials", "source_account", entry["credentials"]),
             ("authorization root: this contract creation", "equal to the operation's", "equal to the operation's" if same(root["function"], tree["function"]) else root["function"]),
             ("authorization root: sub-invocations", len(subs), len(root["sub_invocations"]))]
    if kind == "vault" and len(root["sub_invocations"]) == 1:
        ctor = root["sub_invocations"][0]
        fn = ctor["function"].get("contract_fn", {})
        rows += [("constructor call: contract (the new vault)", d["id"], fn.get("contract_address")), ("constructor call: function", "__constructor", fn.get("function_name")),
                 ("constructor call: arguments", "equal to the operation's", "equal to the operation's" if same(fn.get("args"), create["constructor_args"]) else fn.get("args")),
                 ("constructor call: sub-invocations", 1, len(ctor["sub_invocations"]))]
        if len(ctor["sub_invocations"]) == 1:
            call = ctor["sub_invocations"][0]
            fn = call["function"].get("contract_fn", {})
            args = [native(a) for a in fn.get("args", [])]
            rows += [("seed transfer: contract (vaults.flagship.usdc)", f["usdc"], fn.get("contract_address")), ("seed transfer: function", "transfer", fn.get("function_name")),
                     ("seed transfer: arguments (seed.payer, the new vault, seed.usdc in base units)", [m["seed"]["payer"], d["id"], d["seed"]], args),
                     ("seed transfer: sub-invocations", 0, len(call["sub_invocations"]))]
    rows.append(("authorization tree: nothing besides the rows above", True, same(root, tree)))
    return rows


def table(rows):
    """Print the rows; True when every row matches."""
    ok = True
    for name, expected, actual in rows:
        match = same(expected, actual)
        ok &= match
        print(f"{'match  ' if match else 'DIFFERS'}  {name}: {json.dumps(expected)}" + ("" if match else f"  actual: {json.dumps(actual)}"))
    return ok


def check(m, path, passphrase, hashes):
    envelope = json.loads(cli("tx", "decode", str(path)))
    ok = table(compare(m, envelope, passphrase, hashes))
    if next(iter(envelope)) == "tx":
        print(fees(envelope))
    print(f"transaction hash under {passphrase!r}: {cli('tx', 'hash', '--network-passphrase', passphrase, str(path))}")
    print("check: every field matches" if ok else "check: FIELDS DIFFER; reject on the device")
    return ok


def readback(m, passphrase, hashes):
    p, f = m["provider"], m["vaults"]["flagship"]
    provider, vault = plan(m, "pricing", passphrase), plan(m, "vault", passphrase)
    rows, deployed = [], True
    for kind, d, recorded in (("provider", provider, p.get("id")), ("vault", vault, f.get("id"))):
        if recorded is not None:
            rows.append((f"{kind} id in the manifest (derived from deployer and salt)", d["id"], recorded))
        code, ledger = executable(d["id"], passphrase)
        rows.append((f"{kind} {d['id']} executable ({FILES['pricing' if kind == 'provider' else 'vault']})", hashes["pricing" if kind == "provider" else "vault"], code))
        deployed &= code is not None
    if deployed:
        def view(contract, function):
            return json.loads(cli("contract", "invoke", "--id", contract, "--source-account", f["admin"], *rpc_args(passphrase), "--send=no", "--", function))
        rows += value_rows("vault config()", {k: f[k] for k in CONFIG}, view(vault["id"], "config"))
        rows += [("vault locked()", f["locked"], view(vault["id"], "locked")), ("vault authority()", f["admin"], view(vault["id"], "authority")),
                 ("vault schema_version()", f["schema_version"], view(vault["id"], "schema_version"))]
        rows += value_rows("provider config()", p["config"], view(provider["id"], "config"))
        rows += [("provider authority()", p["authority"], view(provider["id"], "authority")), ("provider locked()", p["locked"], view(provider["id"], "locked")),
                 ("provider schema_version()", p["schema_version"], view(provider["id"], "schema_version"))]
        print(f"recorded, not compared: vault total_supply() {view(vault['id'], 'total_supply')}, total_assets() {view(vault['id'], 'total_assets')}")
    ok = table(rows)
    print(f"read at ledger {ledger}")
    print("readback: every field matches" if ok else "readback: FIELDS DIFFER")
    return ok


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("command", choices=("build", "check", "readback"))
    parser.add_argument("target", nargs="?", help="build: the step; check: the XDR file")
    parser.add_argument("--manifest", type=Path, required=True)
    parser.add_argument("--assets", type=Path)
    parser.add_argument("--source")
    parser.add_argument("--out", type=Path)
    a = parser.parse_args()
    print("stellar CLI", CLI, cli("--version", show=False).splitlines()[0], flush=True)
    m = json.loads(a.manifest.read_text())
    hashes = listed(m)
    if a.assets:
        verify_assets(a.assets, hashes, m["release"]["tag"])
    if a.command == "build":
        if a.target not in STEPS or not (a.source and a.out and a.assets):
            parser.error(f"build needs a step of {STEPS}, --source, --out and --assets")
        build(m, a.target, a.source, a.out, a.assets, network(m, online=True), hashes)
    elif a.command == "check":
        if not a.target:
            parser.error("check needs the XDR file")
        sys.exit(0 if check(m, Path(a.target), network(m, online=False), hashes) else 1)
    else:
        sys.exit(0 if readback(m, network(m, online=True), hashes) else 1)


if __name__ == "__main__":
    main()
