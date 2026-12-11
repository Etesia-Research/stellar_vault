#!/usr/bin/env python3
"""Testnet only: release v0.2.0-rc.1 of the pricing provider and the vault, on the dependency stack of
deploy/testnet/t3-stack.json (with one USDC payment to etesia-admin for the vault's seed), and the manifest
deploy/testnet/t3-vault.json; mode trustline adds etesia-liquidity's tAQUA trustline, mode feed extends the instance of the
tAQUA source's Reflector feed, mode deposit makes the vault's first deposit. The code is uploaded from the release assets
in artifacts/local/release-v0.2.0-rc.1/, never from a local build; each file's SHA-256 must equal its line in
deploy/releases/SHA256SUMS, and the deployed instances must run exactly that hash.
Run from the vault root: python3 scripts/testnet-release.py <provider|vault|trustline|feed|deposit|manifest|status> [--yes].

Without --yes a mode prints its plan and sends nothing. The step framework, state file, command log and receipts are
those of scripts/testnet-stack.py (step keys r1_*): a step's hashes are saved before inclusion is checked, and a rerun
checks them instead of sending again. With ETESIA_TESTNET_INSTANCE set (see testnet-stack.py) the identities, aliases, epoch
and manifest are the instance's, the admin needs no payment, and the modes trustline and feed refuse.
"""
import base64
import hashlib
import importlib.util
import json
from pathlib import Path
import sys

spec = importlib.util.spec_from_file_location("testnet_stack", Path(__file__).resolve().parent / "testnet-stack.py")
stack = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stack)  # its __main__ guard keeps its main from running
state, view, ROOT, ADMIN, INSTANCE = stack.state, stack.view, stack.ROOT, stack.ADMIN, stack.INSTANCE

RELEASE, COMMIT = "v0.2.0-rc.1", "dba7b70bb06c4ca5b64ca2c6d5d3b3aca9d2adc2"
ASSETS = stack.OUT / f"release-{RELEASE}"
SUMS = ROOT / "deploy/releases/SHA256SUMS"
OUTPUT = ROOT / (INSTANCE["manifests"]["release_1"] if INSTANCE else "deploy/testnet/t3-vault.json")
USAGE = "usage: testnet-release.py <provider|vault|trustline|feed|deposit|manifest|status> [--yes]"
PRICING_WASM, VAULT_WASM = "etesia-pricing.wasm", "etesia-vault.wasm"
# Deployed by etesia-admin (the instance's admin) at salt sha256(alias); main asserts the derived ids.
PROVIDER_ALIAS, PROVIDER = "etesia-pricing-r1", "CAENPTP3UQZKY7HZ73SQ43SCTQXZNUDHKRETOZ5N6ZNEOAYVKMCYO4RN"
VAULT_ALIAS, VAULT = "etesia-vault-r1", "CCSQBTVMSEZBZQMFTH3KYBJQSTRUIJCAR2SK7RPNUGWVQ4M3ZVKK672L"
if INSTANCE:
    (PROVIDER_ALIAS, PROVIDER), (VAULT_ALIAS, VAULT) = ((INSTANCE["aliases"][k]["alias"], INSTANCE["aliases"][k]["address"]) for k in ("provider", "vault"))
ADMIN_ADDRESS = stack.EXPECTED[ADMIN]
EXECUTOR = INSTANCE["identities"]["executor"]["address"] if INSTANCE else "GDGCL46KVU6FR2BU32PUGS7KBQCE6U4375JCR7NHU3PMX5K3O7VXJT7N"  # signs nothing here
GUARDIAN = INSTANCE["identities"]["guardian"]["address"] if INSTANCE else "GCVI25VJYHIDZYGUW62ZCH6N2NWUVJGSCPLJP6UV2MMM5BVYBFVUFLPQ"  # signs nothing here
# Testnet only: the base key of the Stellar-assets Reflector feed (the id of mainnet USDC under the testnet passphrase).
# It is the provider's usdc, because a source without a denominator needs the feed's base to be the provider's usdc.
# The vault settles in the testnet USDC below and never asks the provider for USDC.
FEED_USDC = "CA2E53VHFZ6YSWQIEIPBXJQGT6VW3VKWWZO555XKRQXYJ63GEBJJGHY7"
SEED, SHARE_MULTIPLIER = 10_000_000_000, 100_000  # release 1's SEED_ASSETS (1,000 USDC; release 3's is 1 USDC) and share multiplier
TOP_UP = 20 * stack.S  # USDC paid by etesia-liquidity to etesia-admin: the admin's shortfall for the seed, 2026-12-10
# The off-chain services key their stores (indexer cursor, alert state) by this string and the vault's name: this deployment
# has its own string, and the Tranche 2 stores stay as that deployment's record.
EPOCH = INSTANCE["epoch"] if INSTANCE else "pre-2026-12-16-reset-t3"
# The keeper reads the mark of every non-settlement asset each cycle: an archived feed instance would make every cycle skip
# on pricing. On 2026-12-10 the instance of the tAQUA source's feed lived only to ledger 6,184,714.
FEED_EXTEND = 200_000  # ledgers asked of `contract extend`
FEED_LIVE_UNTIL = 6_345_000  # past the 2026-12-16 reset plus the monitor's limit of 51,840 ledgers
DEPOSITOR, DEPOSIT = INSTANCE["identities"]["depositor"]["name"] if INSTANCE else "etesia-exit-drill", 10 * stack.S  # the vault's first deposit: 10 USDC
stack.EXPECTED[DEPOSITOR] = INSTANCE["identities"]["depositor"]["address"] if INSTANCE else "GBQF33UD26K7D5P4JNJ2F7WUVDZFK46LVNJ64YDTPCWHHQR25KHZHLLK"  # read by the key check

deps = json.loads(stack.MANIFEST.read_text())
symbols = {a["symbol"]: a for a in deps["assets"]}
USDC, XLM, TRESERVE, TAQUA = (symbols[s]["address"] for s in ("USDC", "XLM", "tRESERVE", "tAQUA"))
STAND_IN = deps["stand_in"]["feed"]
EXTERNAL = next(r["contract"] for r in deps["reflector"] if r["base"] == {"Other": "USD"})
AGGREGATOR, FACTORY, ROUTER, POOL = deps["aggregator"]["address"], deps["soroswap"]["factory"], deps["soroswap"]["router"], deps["blend"]["pool"]
USDC_CLASSIC = symbols["USDC"]["classic"]
PAIRS = {t: next(p["address"] for p in deps["soroswap"]["pairs"] if set(p["tokens"]) == {USDC, t}) for t in (XLM, TRESERVE, TAQUA)}
assert STAND_IN["base"] == {"Stellar": FEED_USDC}, f"the stand-in feed's base is {STAND_IN['base']}"


def ext(symbol):
    return {"contract": EXTERNAL, "asset": {"Other": symbol}, "base": {"Other": "USD"}, "decimals": 14, "resolution": 300, "max_age": 3600}


PROVIDER_CONFIG = {"usdc": FEED_USDC, "sources": [
    {"asset": TAQUA, "numerator": {**{k: STAND_IN[k] for k in ("contract", "asset", "base", "decimals", "resolution")}, "max_age": 3600}, "denominator": []},
    {"asset": TRESERVE, "numerator": ext("USDC"), "denominator": [ext("USDC")]},
    {"asset": XLM, "numerator": ext("XLM"), "denominator": [ext("USDC")]}]}
raw = lambda address: base64.b32decode(address)[1:33]  # the contract id bytes the vault orders its assets by
ORDER = sorted(({"address": a, "decimals": 7, "kind": k} for a, k in ((USDC, "Settlement"), (TAQUA, "Risk"), (TRESERVE, "Reserve"), (XLM, "Xlm"))),
               key=lambda a: raw(a["address"]))
assert all(raw(a["address"]) < raw(b["address"]) for a, b in zip(ORDER, ORDER[1:])), ORDER
VAULT_CONFIG = {"assets": ORDER, "usdc": USDC, "oracle": PROVIDER, "router": AGGREGATOR, "route_contracts": [PAIRS[XLM], PAIRS[TRESERVE], PAIRS[TAQUA]],
                "pool": POOL, "pool_assets": [USDC], "admin": ADMIN_ADDRESS, "executor": EXECUTOR, "guardian": GUARDIAN,
                "fees": {"management_bps": 200, "performance_bps": 2000, "recipient": ADMIN_ADDRESS}, "borrowing": False, "max_price_age": 3600,
                "max_slippage_bps": 100, "max_leg_bps": 2000, "max_turnover_bps": 10000, "max_loss_bps": 200, "cooldown": 12, "max_debt_bps": 0,
                "min_health_bps": 12500}


def listed(name, release=None):
    return next(line.split()[0] for line in SUMS.read_text().splitlines() if line.split()[1:] == [f"{release or RELEASE}/{name}"])


def folder(release=None):
    return stack.OUT / f"release-{release}" if release else ASSETS


def file_hash(name, release=None):
    return hashlib.sha256((folder(release) / name).read_bytes()).hexdigest()


def asset_row(name):
    return (f"{ASSETS.relative_to(ROOT)}/{name} sha256 {file_hash(name)}, SHA256SUMS {listed(name)}", file_hash(name) == listed(name))


def upload(key, name, release=None):
    """Upload the release asset once, unless its code entry is on chain already; the CLI must return the listed hash."""
    digest = listed(name, release)

    def run(_):
        if file_hash(name, release) != digest:
            sys.exit(f"{key}: {name} is {file_hash(name, release)}, SHA256SUMS says {digest}; nothing sent")
        stdout, hashes = stack.command(["contract", "upload", "--wasm", str(folder(release) / name), "--optimize=false", "--source-account", ADMIN, "--network", "testnet"])
        return (stdout.splitlines() or [""])[-1], hashes

    def after():
        if state[key].get("returned") not in (None, digest) or not stack.fetch("contract-code", "--wasm-hash", digest):
            sys.exit(f"{key}: the upload returned {state[key].get('returned')}; expected the code entry {digest} on chain")
    return {"key": key, "signer": ADMIN, "optional": True, "run": run, "after": after,
            "text": f"contract upload {name} ({digest}), --optimize=false, only if `ledger entry fetch contract-code` finds no code entry",
            "effect": lambda: bool(stack.fetch("contract-code", "--wasm-hash", digest))}


def deployment(key, alias, contract, name, constructor, check):
    """Deploy the uploaded code by hash at `contract`; `check(record)` runs once on the new instance."""
    digest = listed(name)

    def after():
        code = stack.executable(contract)[0]
        if code is None:  # e.g. the transaction failed after the CLI signed it
            del state[key]
            stack.save()
            sys.exit(f"{key}: no instance at {contract}; rerun to deploy it")
        if code != digest or state[key].get("returned") not in (None, contract):
            sys.exit(f"{key}: deployed {state[key].get('returned')} with code {code}, expected {contract} with {digest}")
        if "after" not in state[key]:
            state[key]["after"] = check()
            stack.save()
    return {"key": key, "signer": ADMIN, "address": (alias, contract), "after": after,
            "run": lambda _: stack.deploy(ADMIN, alias, stack.salt(alias), wasm_hash=digest, **constructor),
            "text": f"deploy --wasm-hash {digest} ({name}) at {contract}, salt sha256({alias!r}), constructor {json.dumps(constructor)}",
            "effect": lambda: stack.executable(contract)[0] is not None,
            "inputs": lambda: {"contract": contract, "salt": stack.salt(alias), "wasm": name, "code_hash": digest, "constructor": constructor}}


def provider_check():
    reads = {"config": view(PROVIDER, "config"), "authority": view(PROVIDER, "authority"), "locked": view(PROVIDER, "locked"),
             "schema_version": view(PROVIDER, "schema_version")}
    expected = {"config": PROVIDER_CONFIG, "authority": ADMIN_ADDRESS, "locked": False, "schema_version": 1}
    if problems := [f"{k}: read {reads[k]}, expected {v}" for k, v in expected.items() if reads[k] != v]:
        sys.exit(f"provider reads differ: {problems}")
    return {**reads, "ledger": stack.latest()[0]}


def vault_check():
    config = view(VAULT, "config")
    for field, value in VAULT_CONFIG.items():
        print(f"  config {field}: " + ("ok" if config.get(field) == value else f"read {config.get(field)}, expected {value}"))
    reads = {"locked": view(VAULT, "locked"), "schema_version": view(VAULT, "schema_version"), "authority": view(VAULT, "authority"),
             "total_supply": int(view(VAULT, "total_supply")), "usdc_balance": int(view(USDC, "balance", id=VAULT))}
    expected = {"locked": False, "schema_version": 1, "authority": ADMIN_ADDRESS, "total_supply": SEED * SHARE_MULTIPLIER, "usdc_balance": SEED}
    problems = [f"{k}: read {reads[k]}, expected {v}" for k, v in expected.items() if reads[k] != v]
    if config != VAULT_CONFIG or problems:
        sys.exit(f"vault reads differ from the input: config {'differs' if config != VAULT_CONFIG else 'ok'}, {problems}")
    return {"config": config, **reads, "ledger": stack.latest()[0]}


def provider_steps():
    return [upload("r1_pricing_upload", PRICING_WASM),
            deployment("r1_pricing_deploy", PROVIDER_ALIAS, PROVIDER, PRICING_WASM, {"c": PROVIDER_CONFIG, "authority": ADMIN_ADDRESS}, provider_check)]


def admin_usdc():
    return stack.balance(ADMIN_ADDRESS, USDC_CLASSIC)


def seeded():
    # After the deployment the admin holds less than the seed again: a rerun must not pay when the step was skipped.
    return stack.executable(VAULT)[0] is not None or (isinstance(held := admin_usdc(), int) and held >= SEED)


def vault_steps():
    liquidity = stack.EXPECTED[stack.LIQUIDITY]
    pay = {"key": "r1_pay_admin_usdc", "signer": stack.LIQUIDITY, "optional": True, "effect": seeded,
           "text": f"tx new payment {stack.units(TOP_UP)} USDC to {ADMIN} {ADMIN_ADDRESS}, only if the vault is not deployed and {ADMIN} holds less than "
                   f"{stack.units(SEED)}; balances now: {stack.LIQUIDITY} {stack.shown(stack.balance(liquidity, USDC_CLASSIC))}, {ADMIN} {stack.shown(admin_usdc())} USDC",
           "inputs": lambda: {"to": ADMIN_ADDRESS, "asset": USDC_CLASSIC, "amount": TOP_UP},
           "run": lambda i: (None, stack.command(["tx", "new", "payment", "--source-account", stack.LIQUIDITY, "--destination", i["to"],
                                                  "--asset", i["asset"], "--amount", str(i["amount"]), "--network", "testnet"])[1])}
    return [*([] if INSTANCE else [pay]), upload("r1_vault_upload", VAULT_WASM),  # an instance has no payment step
            deployment("r1_vault_deploy", VAULT_ALIAS, VAULT, VAULT_WASM, {"config": VAULT_CONFIG, "seed_from": ADMIN_ADDRESS}, vault_check)]


def provider_checks():
    """Each distinct feed leg as the constructor reads it (base, decimals, resolution), and a fresh positive round."""
    now, rows = stack.latest()[1], [asset_row(PRICING_WASM)]
    legs = {json.dumps(f, sort_keys=True): f for s in PROVIDER_CONFIG["sources"] for f in [s["numerator"], *s["denominator"]]}.values()
    for f in legs:
        reads = {k: view(f["contract"], k) for k in ("base", "decimals", "resolution")}
        r = view(f["contract"], "lastprice", asset=f["asset"])
        age = r and now - r["timestamp"]
        rows += [(f"feed {f['contract']} base, decimals, resolution {reads}", reads == {k: f[k] for k in reads}),
                 (f"feed {f['contract']} lastprice({json.dumps(f['asset'])}) {r}, age {age} s, at most {f['max_age']}",
                  bool(r) and int(r["price"]) > 0 and age <= f["max_age"])]
    return rows


def provider_marks():
    """The provider's marks against the feeds: tRESERVE at par, XLM positive, tAQUA the stand-in feed's price at 12 decimals."""
    for _ in range(2):  # a feed round may land between the two reads
        marks = {s: view(PROVIDER, "mark", asset=a) for s, a in (("tAQUA", TAQUA), ("tRESERVE", TRESERVE), ("XLM", XLM))}
        feed = view(STAND_IN["contract"], "lastprice", asset=STAND_IN["asset"])
        if marks["tAQUA"]["timestamp"] == feed["timestamp"]:
            break
    record = {"marks": marks, "feed": feed, "ledger": stack.latest()[0]}
    print("provider marks", json.dumps(record, indent=2), flush=True)
    if not (int(marks["tRESERVE"]["price"]) == 10**12 and int(marks["XLM"]["price"]) > 0 and marks["tAQUA"]["timestamp"] == feed["timestamp"]
            and int(marks["tAQUA"]["price"]) == int(feed["price"]) // 100):
        sys.exit("provider marks differ from the feeds")
    state["r1_provider_marks"] = record
    stack.save()


def vault_checks():
    """What the constructor does not check, and what it needs."""
    rows = [asset_row(VAULT_WASM)]
    for symbol, token in (("XLM", XLM), ("tRESERVE", TRESERVE), ("tAQUA", TAQUA)):
        pair = view(FACTORY, "get_pair", token_a=USDC, token_b=token)
        rows.append((f"route contract {PAIRS[token]} = factory get_pair(USDC, {symbol}) {pair}", pair == PAIRS[token]))
    recorded, code, paused = next(r["code_hash"] for r in deps["code"] if r["address"] == AGGREGATOR), stack.executable(AGGREGATOR)[0], view(AGGREGATOR, "config")["paused"]
    rows.append((f"router {AGGREGATOR} code {code}, recorded {recorded}; paused {paused}", code == recorded and paused is False))
    reserve = view(POOL, "get_reserve", asset=USDC)
    emissions = view(POOL, "get_reserve_emissions", reserve_token_index=reserve["config"]["index"] * 2 + 1)
    rows.append((f"pool {POOL} USDC reserve decimals {reserve['config']['decimals']}, scalar {reserve['scalar']}, bToken emissions {emissions}",
                 reserve["config"]["decimals"] == 7 and reserve["scalar"] == "10000000" and emissions is None))
    for a in ORDER:
        decimals = view(a["address"], "decimals")
        rows.append((f"token {a['address']} ({a['kind']}) decimals() {decimals}, expected 7", decimals == 7))
    held, pending = admin_usdc(), "r1_pay_admin_usdc" not in state and not seeded() and not INSTANCE
    top_up = TOP_UP * pending
    deployed = stack.executable(VAULT)[0] is not None
    rows.append((f"vault {VAULT} deployed: the seed is paid; {ADMIN} holds {stack.shown(held)} USDC" if deployed else
                 f"{ADMIN} holds {stack.shown(held)} USDC" + ("" if INSTANCE else f", + {stack.units(top_up)} from the payment step") + f"; the seed needs {stack.units(SEED)}",
                 deployed or (isinstance(held, int) and held + top_up >= SEED)))
    if not INSTANCE:  # an instance has no payment step
        source = stack.balance(stack.EXPECTED[stack.LIQUIDITY], USDC_CLASSIC)
        rows.append((f"{stack.LIQUIDITY} holds {stack.shown(source)} USDC; the payment step needs {stack.units(top_up)}", not pending or (isinstance(source, int) and source >= TOP_UP)))
    code = stack.executable(PROVIDER)[0]
    rows.append((f"provider {PROVIDER} " + ("not deployed" if code is None else f"code {code}") + f", expected {listed(PRICING_WASM)}", code == listed(PRICING_WASM)))
    return rows


def trustline_steps():
    # The services' liquidity loop reads the float account's balance of every manifest asset, and the asset contract's
    # balance fails for an account without a trustline.
    liquidity, asset = stack.EXPECTED[stack.LIQUIDITY], symbols["tAQUA"]["classic"]
    return [{"key": "r1_trust_liquidity_taqua", "signer": stack.LIQUIDITY, "optional": True, "text": f"tx new change-trust --line {asset}",
             "effect": lambda: stack.balance(liquidity, asset) is not None,
             "run": lambda _: (None, stack.command(["tx", "new", "change-trust", "--source-account", stack.LIQUIDITY, "--line", asset, "--network", "testnet"])[1])}]


def trustline_checks():
    xlm = stack.balance(stack.EXPECTED[stack.LIQUIDITY], "native")
    return [(f"{stack.LIQUIDITY} holds {stack.shown(xlm)} XLM; a trustline raises its reserve, at least 10 wanted", isinstance(xlm, int) and xlm >= 10 * stack.S)]


def live_until(contract):
    """The live-until ledger of a contract's instance entry; None when the RPC returns no entry."""
    entries = stack.fetch("contract-data", "--contract", contract, "--instance")
    return entries[0]["liveUntilLedgerSeq"] if entries else None


def feed_steps():
    feed = STAND_IN["contract"]

    def after():
        if (until := live_until(feed) or 0) < FEED_LIVE_UNTIL:
            sys.exit(f"r1_extend_feed_instance: the instance lives to ledger {until}, below {FEED_LIVE_UNTIL}")
    return [{"key": "r1_extend_feed_instance", "signer": ADMIN, "after": after, "effect": lambda: (live_until(feed) or 0) >= FEED_LIVE_UNTIL,
             "text": f"contract extend --id {feed} --ledgers-to-extend {FEED_EXTEND} --durability persistent (the instance entry); "
                     f"it must then live to ledger {FEED_LIVE_UNTIL} at least",
             "run": lambda _: (None, stack.command(["contract", "extend", "--id", feed, "--ledgers-to-extend", str(FEED_EXTEND), "--durability", "persistent",
                                                    "--source-account", ADMIN, "--network", "testnet"])[1])}]


def feed_checks():
    until, ledger, xlm = live_until(STAND_IN["contract"]), stack.latest()[0], stack.balance(ADMIN_ADDRESS, "native")
    return [(f"feed {STAND_IN['contract']} instance lives to ledger {until}; latest ledger {ledger}", until is not None and until >= ledger),
            (f"{ADMIN} holds {stack.shown(xlm)} XLM; at least 10 wanted", isinstance(xlm, int) and xlm >= 10 * stack.S)]


def shares():
    return int(view(VAULT, "balance", id=stack.EXPECTED[DEPOSITOR]))


def deposit_steps():
    d = stack.EXPECTED[DEPOSITOR]

    def after():
        record = state["r1_first_deposit"]
        if "after" not in record:
            record["after"] = {"shares": shares(), "total_assets": int(view(VAULT, "total_assets")), "supply": int(view(VAULT, "state")["supply"]),
                               "usdc": stack.balance(d, USDC_CLASSIC), "ledger": stack.latest()[0]}
            stack.save()
        print("first deposit", json.dumps(record["after"], indent=2), flush=True)
        returned = record.get("returned")
        print(f"shares held {record['after']['shares']}, returned by deposit {returned}", flush=True)
        if returned is None or int(returned) != record["after"]["shares"]:
            sys.exit("r1_first_deposit: the shares held differ from the shares returned")
    return [stack.call("r1_first_deposit", DEPOSITOR, VAULT, "deposit", {"assets": DEPOSIT, "receiver": d, "from": d, "operator": d}, lambda: shares() > 0, after)]


def deposit_checks():
    d, deposited = stack.EXPECTED[DEPOSITOR], "transactions" in state.get("r1_first_deposit", {})
    if stack.executable(VAULT)[0] is None:
        return [(f"vault {VAULT} not deployed (mode vault)", False)]
    held, vault_state, room = stack.balance(d, USDC_CLASSIC), view(VAULT, "state"), int(view(VAULT, "max_deposit", receiver=d))
    return [(f"{DEPOSITOR} holds {stack.shown(held)} USDC; the deposit needs {stack.units(DEPOSIT)}" + ("; the deposit is done" if deposited else ""),
             deposited or (isinstance(held, int) and held >= DEPOSIT)),
            (f"vault state() paused {vault_state['paused']}", vault_state["paused"] is False),
            (f"vault max_deposit({DEPOSITOR}) {room}, at least {DEPOSIT}", room >= DEPOSIT),
            (f"vault preview_deposit({DEPOSIT}) {view(VAULT, 'preview_deposit', assets=DEPOSIT)} shares; total_assets() {view(VAULT, 'total_assets')}; "
             f"state().supply {vault_state['supply']}", True)]


stack.BUILDERS.update(provider=provider_steps, vault=vault_steps, trustline=trustline_steps, feed=feed_steps, deposit=deposit_steps)
stack.CHECKS.update(provider=provider_checks, vault=vault_checks, trustline=trustline_checks, feed=feed_checks, deposit=deposit_checks)
stack.FINISH.update(provider=provider_marks)
stack.DEPENDS.update(provider=[], vault=["provider"], trustline=[], feed=[], deposit=["vault"])


def manifest(yes):
    print("plan: no transaction; reads back the provider, the vault and the code hash of every contract they use, and writes", OUTPUT.relative_to(ROOT))
    if missing := [m for m in ("provider", "vault") if not stack.complete(m)]:
        sys.exit(f"refuse: modes not complete (state and chain): {', '.join(missing)}; nothing written")
    provider_config, vault_config = view(PROVIDER, "config"), view(VAULT, "config")
    if provider_config != PROVIDER_CONFIG or vault_config != VAULT_CONFIG:
        sys.exit("the read-back configuration differs from the input; nothing written")
    by_address = {a["address"]: a for a in deps["assets"]}
    contracts = [VAULT, PROVIDER, AGGREGATOR, ROUTER, FACTORY, *VAULT_CONFIG["route_contracts"], POOL, EXTERNAL, STAND_IN["contract"], *(a["address"] for a in ORDER)]
    result = {
        "label": "Testnet deployment of release v0.2.0-rc.1; Etesia-deployed copies of mainnet code and Etesia-issued stand-in assets are labelled; no mainnet claim",
        "network_epoch": EPOCH, "passphrase": stack.PASSPHRASE,
        "release": {"tag": RELEASE, "commit": COMMIT, "assets": {n: listed(n) for n in (PRICING_WASM, VAULT_WASM)}},
        "aggregator": AGGREGATOR, "aggregator_config": view(AGGREGATOR, "config"), "factory": FACTORY,
        "pairs": [{"address": p["address"], "label": p["label"]} for a in VAULT_CONFIG["route_contracts"] for p in deps["soroswap"]["pairs"] if p["address"] == a],
        "assets": [{"address": a["address"], "symbol": by_address[a["address"]]["symbol"], "kind": a["kind"], "decimals": a["decimals"],
                    "classic": by_address[a["address"]]["classic"], "stand_in": by_address[a["address"]]["label"]} for a in ORDER],
        "provider": {"id": PROVIDER, "authority": view(PROVIDER, "authority"), "locked": view(PROVIDER, "locked"), "schema_version": view(PROVIDER, "schema_version"),
                     "config": provider_config,
                     "usdc_note": "Testnet only: the provider's usdc is the base key of the stand-in's Reflector feed, not the vault's USDC; the vault never asks the provider for USDC"},
        "vaults": {"flagship": {"id": VAULT, "ledger": state["r1_vault_deploy"]["transactions"][-1]["ledger"], **vault_config,
                                "locked": view(VAULT, "locked"), "schema_version": view(VAULT, "schema_version")}},
        "code": {c: stack.executable(c)[0] for c in contracts}, "code_ledger": stack.latest()[0],
        "transactions": {k: {"signer": r["signer"], "transactions": r["transactions"]} for k, r in state.items() if k.startswith("r1_") and "transactions" in r},
        "stack": str(stack.MANIFEST.relative_to(ROOT))}
    text = json.dumps(result, indent=2) + "\n"
    if not yes:
        return print(text + "nothing written; rerun with --yes to write")
    OUTPUT.write_text(text)
    print("wrote", OUTPUT.relative_to(ROOT), hashlib.sha256(OUTPUT.read_bytes()).hexdigest())


MODES = ("provider", "vault", "deposit") if INSTANCE else ("provider", "vault", "trustline", "feed", "deposit")  # an instance refuses trustline and feed


def status(_yes):
    for mode in MODES:
        print(f"mode {mode}:")
        for n, s in enumerate(stack.BUILDERS[mode](), 1):
            print(stack.describe(n, s))
    for alias, address in ((PROVIDER_ALIAS, PROVIDER), (VAULT_ALIAS, VAULT)):
        print(f"  {alias}: {address}{stack.deployed_text(address)}")


# Both the RPC this script reads and the network the CLI signs for must be testnet.
if __name__ == "__main__":
    cli_network = json.loads(stack.command(["network", "info", "--network", "testnet", "--output", "json"])[0])
    if stack.PASSPHRASE != stack.rpc("getNetwork")["passphrase"] or stack.PASSPHRASE != deps["passphrase"] or stack.PASSPHRASE != cli_network["passphrase"]:
        sys.exit("Refuse: testnet only")
    for alias, address in ((PROVIDER_ALIAS, PROVIDER), (VAULT_ALIAS, VAULT)):
        assert stack.contract_id(alias) == address, f"{alias} derives {stack.contract_id(alias)}, expected {address}"
    mode, rest = (sys.argv[1], sys.argv[2:]) if len(sys.argv) > 1 else (None, [])
    if rest not in ([], ["--yes"]):
        sys.exit(USAGE)
    if mode in MODES:
        stack.mode_run(mode, rest == ["--yes"])
    elif INSTANCE and mode in ("trustline", "feed"):
        sys.exit(f"refuse: mode {mode} is the flagship's; the instance {INSTANCE['name']} has none")
    elif mode in ("manifest", "status"):
        {"manifest": manifest, "status": status}[mode](rest == ["--yes"])
    else:
        sys.exit(USAGE)
