#!/usr/bin/env python3
"""Testnet only: the dependency stack of the vault revision (D7-15), from the WASM pinned in
fixtures/wasm/: two identities, the tBLND and tAQUA stand-ins, the Blend oracle-aggregator, Comet backstop token,
backstop, pool factory and pool, the lender's supply, a copy of the Soroswap aggregator v3, the tAQUA pair, one borrow
and one swap check, and the manifest deploy/testnet/t3-stack.json.
Run from the vault root: python3 scripts/testnet-stack.py <mode> [--yes]; modes in USAGE.

Without --yes a mode prints its plan and sends nothing. No secret is read: `keys secret` is never run and the output
of `keys generate` is not logged. A step's hashes are saved before inclusion is checked, also when the CLI fails after
signing, so a rerun checks them instead of sending again; a step with no record whose effect is on chain stops the run.
"""
from datetime import UTC, datetime
from decimal import Decimal
from fractions import Fraction
import functools
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
os.chdir(ROOT)
os.environ.setdefault("STELLAR_CONFIG_HOME", str(ROOT / ".stellar"))
os.environ["PATH"] = f"{ROOT / '.tooling/bin'}{os.pathsep}{os.environ['PATH']}"
PASSPHRASE = "Test SDF Network ; September 2015"
INPUT = ROOT / "tools/source-probe/testnet.json"
TRANCHE_2 = ROOT / "deploy/testnet/pre-2026-12-16-reset.json"  # read-only
MANIFEST = ROOT / "deploy/testnet/t3-stack.json"
FIXTURES = ROOT / "fixtures/wasm"
OUT = ROOT / "artifacts/local"
OUT.mkdir(parents=True, exist_ok=True)
# A second instance of the vault (deploy/testnet/rehearsal-instance.json): its own admin, state file, command log and receipts.
INSTANCE = json.loads(Path(os.environ["ETESIA_TESTNET_INSTANCE"]).read_text()) if os.environ.get("ETESIA_TESTNET_INSTANCE") else None
NAME = INSTANCE["name"] if INSTANCE else "stack"
log = OUT / f"testnet-{NAME}-commands.jsonl"
STATE = OUT / f"testnet-{NAME}.json"  # step records between runs; gitignored
RECEIPTS = OUT / f"testnet-{NAME}-receipts"
USAGE = "usage: testnet-stack.py <accounts|oracle|blend|liquidity|aggregator|pair|prove|manifest|status> [--yes]"
ADMIN, REALIGN, TREASURY, LIQUIDITY = INSTANCE["identities"]["admin"]["name"] if INSTANCE else "etesia-admin", "etesia-realign", "etesia-v3-treasury", "etesia-liquidity"
LENDER, BORROWER = "etesia-t3-lender", "etesia-t3-borrower"
EXPECTED = {ADMIN: INSTANCE["identities"]["admin"]["address"] if INSTANCE else "GAQKH3PL27IA7HE4NXFAXCUYI2POXVYVEDZOZUTXYWZEYCPDD5CRDUVY",
            REALIGN: "GDRVYVG3SQC4DJ6L7DPPGV6OQSBCZZWJA64VDXUJDQVMWN2A4KRXZM3R",
            TREASURY: "GB4QNF6OLNA2FV4EJHFWYCP7KNDDCO5Y72G4QCY5WJM6PZ23GSHH3OER", LIQUIDITY: "GBRMIDTCRLFOOQR4UZWUOBZ6AAMOHZTD2ONQWKBQKHH7HCYILYNTFQEP"}
ROLES = {ADMIN: "Admin of every Etesia-deployed contract; backstop depositor", REALIGN: "Issuer of the stand-in assets; seeds the stand-in pair",
         TREASURY: "Aggregator treasury", LIQUIDITY: "Pays XLM to the lender (one payment)",
         LENDER: "Supplies XLM to the pool (mode liquidity)", BORROWER: "Borrows XLM against USDC collateral and runs the swap check (mode prove)"}
FEED = "CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63"  # Reflector external feed (base Other(USD)), read by the Blend oracle
STELLAR_FEED = {"contract": "CAVLP5DH2GJPZMVO7IJY4CVOD5MWEFTJFVPD2YY2FQXOQHRGHK4D6HLP", "asset": {"Stellar": "CDJF2JQINO7WRFXB2AAHLONFDPPI4M3W2UM5THGQQ7JMJDIEJYC4CMPG"},
                "base": {"Stellar": "CA2E53VHFZ6YSWQIEIPBXJQGT6VW3VKWWZO555XKRQXYJ63GEBJJGHY7"}, "decimals": 14, "resolution": 300}  # the stand-in's price
WASM = {"oracle": "blend_oracle_41df0489.wasm", "pool": "blend_pool_a41fc53d.wasm", "backstop": "blend_backstop_c1f4502a.wasm",
        "factory": "blend_pool_factory_31328050.wasm", "comet": "comet_pool_d735c339.wasm", "aggregator": "soroswap_aggregator_v3_72138d72.wasm"}
MAINNET_PIN = {"Soroswap router": "soroswap_router.wasm", "Soroswap factory": "soroswap_factory.wasm", "Soroswap pair": "soroswap_pair.wasm",
               "Aquarius router": "aqua_router_b369fb31.wasm", "Reflector feed": "reflector_mainnet_25fc3060.wasm"}
# The recipe.
STAND_INS = {"tBLND": "Etesia-issued stand-in for BLND, used only as the backstop token's BLND side",
             "tAQUA": "Etesia-issued stand-in for AQUA, priced from the Reflector testnet key of mainnet AQUA"}  # classic assets <code>:<etesia-realign address>
S = 10**7  # every asset here has 7 decimals
BLND_ISSUE = 1_000_000 * S  # tBLND paid by the issuer to etesia-admin
COMET = {"tBLND": 1_000_000 * S, "USDC": 500 * S, "weights": ["8000000", "2000000"], "swap_fee": "30000"}  # 80:20, 0.3%, as the mainnet backstop token
ADMIN_USDC = 500 * S  # USDC paid by etesia-realign to etesia-admin for the Comet
ORACLE = {"base": {"Other": "USD"}, "decimals": 7, "max_age": 900, "max_dev": {"XLM": 60, "USDC": 20}}  # the mainnet oracle-aggregator
POOL = {"name": "Etesia testnet", "backstop_take_rate": 2_000_000, "max_positions": 6, "min_collateral": 50_000_000}  # mainnet pool config
RESERVES = [  # (symbol, mainnet ReserveConfig), copied from the D7-01 harness stack.py; no EURC
    ("XLM", {"index": 0, "decimals": 7, "c_factor": 7_500_000, "l_factor": 7_500_000, "util": 4_000_000, "max_util": 7_000_000,
             "r_base": 100_000, "r_one": 300_000, "r_two": 3_000_000, "r_three": 50_000_000, "reactivity": 50,
             "supply_cap": "100000000000000000", "enabled": True}),
    ("USDC", {"index": 1, "decimals": 7, "c_factor": 9_500_000, "l_factor": 9_500_000, "util": 8_000_000, "max_util": 9_000_000,
              "r_base": 300_000, "r_one": 400_000, "r_two": 1_200_000, "r_three": 50_000_000, "reactivity": 20,
              "supply_cap": "10000000000000000", "enabled": True}),
]
LENDER_XLM = 50_000 * S  # XLM paid by etesia-liquidity to the lender, and supplied by it (request type 0, Supply)
BORROWER_USDC = 110 * S  # USDC paid by etesia-realign to the borrower
BORROW = {"collateral_usdc": 100 * S, "borrow_xlm": 200 * S}
SWAP_CHECK_USDC = 10 * S  # one swap through the new aggregator copy over the XLM/USDC Soroswap pair
PAIR_USDC = 1_000 * S  # the stand-in pair's USDC side; the tAQUA side follows from the feed price
AGGREGATOR = {"protocol_bps": 10, "min_partner_bps": 25}
SUPPLY, SUPPLY_COLLATERAL, BORROW_REQUEST = 0, 2, 4  # Blend request types
POOL_SALT = hashlib.sha256(b"etesia-t3-pool").hexdigest()
PAIR_FRESH = 600  # seconds: the feed round the pair is seeded from
inputs = json.loads(INPUT.read_text())
USDC, XLM = inputs["assets"]["USDC"]["sac"], inputs["assets"]["XLM"]["sac"]
TOKENS = {"XLM": XLM, "USDC": USDC}
ROUTER, FACTORY = inputs["soroswap"]["router"], inputs["soroswap"]["factory"]
assert inputs["reflector"]["id"] == FEED, f"testnet.json reflector is {inputs['reflector']['id']}, not {FEED}"
tranche_2 = json.loads(TRANCHE_2.read_text())
TRESERVE = next(a for a in tranche_2["assets"] if a["symbol"] == "tRESERVE")
XLM_PAIR = next(p["address"] for p in tranche_2["pairs"] if p["label"].startswith("third-party"))
TRESERVE_PAIR = next(p["address"] for p in tranche_2["pairs"] if p["label"] == "Etesia-seeded pair")
ISSUER = EXPECTED[REALIGN]
ASSETS = {code: f"{code}:{ISSUER}" for code in STAND_INS}
state = json.loads(STATE.read_text()) if STATE.exists() else {}
for var in ("STELLAR_RPC_URL", "STELLAR_NETWORK_PASSPHRASE", "STELLAR_RPC_HEADERS", "STELLAR_NETWORK"):
    os.environ.pop(var, None)  # each would override --network testnet in the CLI


class CliError(RuntimeError):
    def __init__(self, stderr, hashes):
        super().__init__(stderr)
        self.hashes = hashes


def command(args, logged=True):
    """`stellar <args>`; with logged=False (keys generate) the log holds the arguments and return code only."""
    result = subprocess.run(["stellar", *args], text=True, capture_output=True)
    with log.open("a") as stream:
        stream.write(json.dumps({"args": args, "returncode": result.returncode, **({"stdout": result.stdout, "stderr": result.stderr} if logged else {})}) + "\n")
    if not logged:
        if result.returncode:
            raise CliError(f"stellar {' '.join(args)}: exit {result.returncode} (output not logged)", [])
        return "", []
    hashes = list(dict.fromkeys(re.findall(r"(?:Signing transaction|Transaction hash|Transaction Hash):\s*([0-9a-f]{64})", result.stderr)))
    if result.returncode:
        raise CliError(result.stderr, hashes)  # the CLI may fail after it signed and sent
    return result.stdout.strip(), hashes


def arguments(kwargs):
    args = []
    for key, value in kwargs.items():
        args += ["--" + key.replace("_", "-"), json.dumps(value, separators=(",", ":")) if isinstance(value, (dict, list)) else str(value)]
    return args


def deploy(source, alias, salt, *, wasm=None, wasm_hash=None, **kwargs):
    code = ["--wasm", str(wasm)] if wasm else ["--wasm-hash", wasm_hash]
    stdout, hashes = command(["contract", "deploy", *code, "--optimize=false", "--salt", salt, "--source-account", source,
                              "--network", "testnet", "--alias", alias, *(["--", *arguments(kwargs)] if kwargs else [])])
    return stdout.splitlines()[-1], hashes


def invoke(contract, method, source=ADMIN, send=True, **kwargs):
    stdout, hashes = command(["contract", "invoke", "--id", contract, "--source-account", source, "--network", "testnet",
                              *([] if send else ["--send=no"]), "--", method, *arguments(kwargs)])
    return json.loads(stdout) if stdout else None, hashes


def view(contract, method, **kwargs):
    """A simulation from etesia-admin's public address: no key is touched."""
    return invoke(contract, method, source=EXPECTED[ADMIN], send=False, **kwargs)[0]


def rpc(method, **params):
    # The testnet RPC answers 403 to urllib's default User-Agent.
    request = urllib.request.Request(inputs["rpc"], data=json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode(),
                                     headers={"Content-Type": "application/json", "User-Agent": "etesia-testnet-deploy"})
    return json.load(urllib.request.urlopen(request, timeout=30))["result"]


def included(hashes):
    """{hash, ledger, created_at} of each transaction; None when one failed or never landed (after 60 s of polling)."""
    rows = []
    for h in hashes:
        for _ in range(12):
            r = rpc("getTransaction", hash=h)
            if r["status"] != "NOT_FOUND":
                break
            time.sleep(5)
        if r["status"] != "SUCCESS":
            print(h, r["status"], flush=True)
            return None
        rows.append({"hash": h, "ledger": r["ledger"], "created_at": datetime.fromtimestamp(int(r["createdAt"]), UTC).isoformat()})
    return rows


def save():
    STATE.write_text(json.dumps(state, indent=2) + "\n")


def step(key, run, inputs):
    """Send a step's transactions once. Its hashes are saved with `inputs` before inclusion is checked, also when the CLI
    fails, so a rerun checks them instead of sending again. A step whose transaction failed or never landed is forgotten
    and sent again on the next run."""
    if key not in state:
        try:
            state[key] = {**inputs, **run()}
        except CliError as error:
            if error.hashes:
                state[key] = {**inputs, "hashes": error.hashes, "cli_error": str(error)[-2000:]}
                save()
            raise
        save()
    if "transactions" not in state[key]:
        assert state[key]["hashes"], f"{key}: no transaction hash in the CLI output; see {log}"
        rows = included(state[key]["hashes"])
        if rows is None:
            del state[key]
            save()
            sys.exit(f"{key}: a transaction failed or never landed; the step runs again on the next run")
        state[key]["transactions"] = rows
        save()
    return state[key]


def fetch(*args):
    return json.loads(command(["ledger", "entry", "fetch", *args, "--network", "testnet"])[0])["entries"]


def executable(contract):
    """(code hash, "stellar-asset" for a SAC or None when the instance is missing; latestLedger of the read)."""
    answer = json.loads(command(["ledger", "entry", "fetch", "contract-data", "--contract", contract, "--instance", "--network", "testnet"])[0])
    if not answer["entries"]:
        return None, answer["latestLedger"]
    code = answer["entries"][0]["val"]["contract_data"]["val"]["contract_instance"]["executable"]
    return ("stellar-asset" if code == "stellar_asset" else code["wasm"]), answer["latestLedger"]


def latest():
    """(sequence, close time in unix seconds) of the latest ledger."""
    r = rpc("getLatestLedger")
    return r["sequence"], int(r["closeTime"])


def at(value):
    return {"value": value, "ledger": latest()[0]}


def units(amount):
    return f"{Decimal(amount) / S:,f}"


def pinned(name):
    """The SHA256SUMS hash of fixtures/wasm/<name>, asserted equal to the file's bytes."""
    expected = next(line.split()[0] for line in (FIXTURES / "SHA256SUMS").read_text().splitlines() if line.split()[1:] == [name])
    digest = hashlib.sha256((FIXTURES / name).read_bytes()).hexdigest()
    assert digest == expected, f"{name} is {digest}, SHA256SUMS says {expected}"
    return digest


def salt(alias):
    return hashlib.sha256(alias.encode()).hexdigest()


@functools.cache
def contract_id(alias):
    """The address etesia-admin deploys `alias` at (salt sha256(alias))."""
    return command(["contract", "id", "wasm", "--salt", salt(alias), "--source-account", ADMIN, "--network", "testnet"])[0]


@functools.cache
def sac_id(code):
    return command(["contract", "id", "asset", "--asset", ASSETS[code], "--network", "testnet"])[0]


def public_key(name):
    """The address of identity `name` in the CLI config; None when there is none."""
    try:
        return command(["keys", "public-key", name])[0]
    except CliError:
        return None


def address_of(name):
    return EXPECTED.get(name) or state.get(f"identity_{name}", {}).get("address")


def check_keys(names):
    """Stop before any transaction unless each signing alias resolves to its expected address."""
    for name in names:
        found = public_key(name)
        if not address_of(name) or found != address_of(name):
            sys.exit(f"key check: {name} is {found}, expected {address_of(name)}; nothing sent")
    print("key check passed:", *names, flush=True)


def balance(account, asset):
    """Classic balance in base units ("native" or code:issuer); "issuer" for the asset's issuer; None when the account or
    the trustline is missing."""
    if not account:
        return None
    if asset.endswith(":" + account):
        return "issuer"
    if asset == "native":
        entries = fetch("account", "--account", account)
        return int(entries[0]["val"]["account"]["balance"]) if entries else None
    entries = fetch("trustline", "--account", account, "--asset", asset)
    return int(entries[0]["val"]["trustline"]["balance"]) if entries else None


def shown(amount):
    return units(amount) if isinstance(amount, int) else amount or "none (no account or trustline)"


def asset_configs(oracle):
    """asset_configs() keyed by token address (the CLI prints each Asset key as compact JSON)."""
    return {json.loads(k)["Stellar"]: v for k, v in view(oracle, "asset_configs").items()}


def pool():
    return state.get("pool_deploy", {}).get("pool")


def receipts(key, record):
    """The getTransaction result of each included transaction, written once."""
    RECEIPTS.mkdir(exist_ok=True)
    for t in record["transactions"]:
        path = RECEIPTS / f"{key}-{t['hash'][:8]}.json"
        if not path.exists():
            path.write_text(json.dumps(rpc("getTransaction", hash=t["hash"]), indent=2) + "\n")


# Steps: {key, signer, text, effect (chain read; None when the state record is the only guard), run(inputs) -> (returned,
# hashes), and optionally inputs() (evaluated just before sending and recorded), after() (checks run on every --yes run),
# address (name, address) of a contract the step deploys, optional (an effect not made by this script skips the step)}.
def call(key, signer, contract, method, args, effect, after=None):
    """One contract invocation; `contract` and `args` may be callables read just before sending."""
    target = lambda: contract() if callable(contract) else contract
    shown_args = "(arguments read when sent)" if callable(args) else json.dumps(args, separators=(",", ":"))
    return {"key": key, "signer": signer, "text": f"{target() or '<pool>'} {method} {shown_args}", "effect": effect,
            "inputs": lambda: {"contract": target(), "args": args() if callable(args) else args},
            "run": lambda i: invoke(i["contract"], method, source=signer, **i["args"]), **({"after": after} if after else {})}


def deployment(key, alias, wasm, constructor):
    """Deploy fixtures/wasm/<WASM[wasm]> once from etesia-admin at the address of salt sha256(alias); afterwards the
    instance's code hash must be the pinned one."""
    contract, digest = contract_id(alias), pinned(WASM[wasm])

    def run(_):
        got, hashes = deploy(ADMIN, alias, salt(alias), wasm=FIXTURES / WASM[wasm], **constructor)
        assert got == contract, f"deployed {got}, expected {contract} from the salt"
        return got, hashes

    def after():
        code = executable(contract)[0]
        if code is None:  # e.g. only the upload landed before the CLI failed
            del state[key]
            save()
            sys.exit(f"{key}: no instance at {contract}; rerun to deploy it")
        if code != digest:
            sys.exit(f"{key}: the code at {contract} is {code}, not the pinned {WASM[wasm]} {digest}")
    return {"key": key, "signer": ADMIN, "address": (alias, contract), "run": run, "after": after,
            "text": f"deploy {WASM[wasm]} ({digest}) at {contract}, salt sha256({alias!r}), --optimize=false, constructor {json.dumps(constructor)}",
            "effect": lambda: executable(contract)[0] is not None,
            "inputs": lambda: {"contract": contract, "salt": salt(alias), "wasm": WASM[wasm], "code_hash": digest, "constructor": constructor}}


def accounts_steps():
    steps = [{"key": f"identity_{name}", "signer": None, "identity": name,
              "text": f"create identity {name} (keys generate --network testnet --fund: friendbot) and record its address",
              "effect": lambda name=name: bool((a := public_key(name)) and fetch("account", "--account", a))} for name in (LENDER, BORROWER)]
    for key, name, asset in (("trust_admin_tblnd", ADMIN, ASSETS["tBLND"]), ("trust_treasury_taqua", TREASURY, ASSETS["tAQUA"]),
                             ("trust_borrower_usdc", BORROWER, inputs["assets"]["USDC"]["classic"])):
        steps.append({"key": key, "signer": name, "text": f"tx new change-trust --line {asset}",
                      "effect": lambda name=name, asset=asset: bool(address_of(name) and fetch("trustline", "--account", address_of(name), "--asset", asset)),
                      "run": lambda _, name=name, asset=asset: (None, command(["tx", "new", "change-trust", "--source-account", name, "--line", asset,
                                                                               "--network", "testnet"])[1])})
    for code in STAND_INS:
        sac = sac_id(code)

        def run(_, code=code, sac=sac):
            stdout, hashes = command(["contract", "asset", "deploy", "--asset", ASSETS[code], "--source-account", REALIGN, "--network", "testnet"])
            assert stdout.splitlines()[-1] == sac, (stdout, sac)
            return sac, hashes

        def after(sac=sac):
            if executable(sac)[0] != "stellar-asset":
                sys.exit(f"no Stellar Asset Contract at {sac}")
        steps.append({"key": f"sac_{code}", "signer": REALIGN, "address": (f"{code} SAC", sac), "run": run, "after": after,
                      "text": f"contract asset deploy --asset {ASSETS[code]} (SAC {sac})", "effect": lambda sac=sac: executable(sac)[0] == "stellar-asset"})
    usdc = inputs["assets"]["USDC"]["classic"]
    for key, payer, to, asset, amount in (("pay_admin_tblnd", REALIGN, ADMIN, ASSETS["tBLND"], BLND_ISSUE), ("pay_admin_usdc", REALIGN, ADMIN, usdc, ADMIN_USDC),
                                          ("pay_borrower_usdc", REALIGN, BORROWER, usdc, BORROWER_USDC), ("pay_lender_xlm", LIQUIDITY, LENDER, "native", LENDER_XLM)):
        symbol = "XLM" if asset == "native" else asset.split(":")[0]
        steps.append({"key": key, "signer": payer, "effect": None,
                      "text": f"tx new payment {units(amount)} {symbol} to {to} {address_of(to) or '(after creation)'}; balances now: "
                              f"{payer} {shown(balance(address_of(payer), asset))}, {to} {shown(balance(address_of(to), asset))} {symbol}",
                      "inputs": lambda to=to, asset=asset, amount=amount: {"to": address_of(to), "asset": asset, "amount": amount},
                      "run": lambda i, payer=payer: (None, command(["tx", "new", "payment", "--source-account", payer, "--destination", i["to"],
                                                                    "--asset", i["asset"], "--amount", str(i["amount"]), "--network", "testnet"])[1])})
    return steps


def accounts_checks():
    need_usdc = sum(x for k, x in (("pay_admin_usdc", ADMIN_USDC), ("pay_borrower_usdc", BORROWER_USDC), ("pair_add", PAIR_USDC)) if k not in state)
    need_xlm = LENDER_XLM * ("pay_lender_xlm" not in state) + 1_000 * S
    usdc, xlm = balance(ISSUER, inputs["assets"]["USDC"]["classic"]), balance(EXPECTED[LIQUIDITY], "native")
    return [(f"{REALIGN} holds {shown(usdc)} USDC; the unrecorded payments and the pair need {units(need_usdc)}", isinstance(usdc, int) and usdc >= need_usdc),
            (f"{LIQUIDITY} holds {shown(xlm)} XLM; needs {units(need_xlm)} (the unrecorded lender payment + 1,000)", isinstance(xlm, int) and xlm >= need_xlm)]


def oracle_steps():
    oracle = contract_id("etesia-t3-blend-oracle")
    steps = [deployment("oracle_deploy", "etesia-t3-blend-oracle", "oracle",
                        {"admin": EXPECTED[ADMIN], "base": ORACLE["base"], "decimals": ORACLE["decimals"], "max_age": ORACLE["max_age"]}),
             call("oracle_add_oracle", ADMIN, oracle, "add_oracle", {"oracle_id": FEED}, lambda: FEED in [o["address"] for o in view(oracle, "oracles")])]
    for symbol, token in TOKENS.items():
        steps.append(call(f"oracle_asset_{symbol}", ADMIN, oracle, "add_asset", {"asset": {"Stellar": token}, "oracle_id": FEED, "oracle_asset": {"Other": symbol},
                                                                                 "max_dev": ORACLE["max_dev"][symbol]}, lambda token=token: token in asset_configs(oracle)))
    return steps


def feed_checks():
    """The external feed's resolution and decimals, and the age of its XLM and USDC rounds against the latest ledger."""
    now, resolution, decimals = latest()[1], view(FEED, "resolution"), view(FEED, "decimals")
    rows = [(f"feed {FEED} resolution() is {resolution}, expected 300", resolution == 300), (f"feed decimals() is {decimals}, expected 14", decimals == 14)]
    for symbol in TOKENS:
        r = view(FEED, "lastprice", asset={"Other": symbol})
        rows.append((f"feed lastprice({symbol}) {r}, age {r and now - r['timestamp']} s, at most {ORACLE['max_age']}", bool(r) and now - r["timestamp"] <= ORACLE["max_age"]))
    return rows


def oracle_proof():
    """The oracle path, proved by read: configuration as constructed, and each price equal to the feed's at 7 decimals."""
    oracle = contract_id("etesia-t3-blend-oracle")
    reads = {"base": view(oracle, "base"), "decimals": view(oracle, "decimals"), "max_age": view(oracle, "max_age"),
             "oracles": view(oracle, "oracles"), "asset_configs": asset_configs(oracle)}
    expected = {"base": ORACLE["base"], "decimals": ORACLE["decimals"], "max_age": ORACLE["max_age"],
                "oracles": [{"address": FEED, "decimals": 14, "index": 0, "resolution": 300}],
                "asset_configs": {t: {"asset": {"Other": s}, "max_dev": ORACLE["max_dev"][s], "oracle_index": 0} for s, t in TOKENS.items()}}
    problems = [f"{k}: read {reads[k]}, expected {v}" for k, v in expected.items() if reads[k] != v]
    prices = {s: {"oracle": view(oracle, "lastprice", asset={"Stellar": t}), "feed": view(FEED, "lastprice", asset={"Other": s})} for s, t in TOKENS.items()}
    ledger, now = latest()
    for s, p in prices.items():
        mine, feed = p["oracle"], p["feed"]
        if mine is None:
            problems.append(f"{s}: the oracle returned null")
            continue
        p["age"] = now - mine["timestamp"]
        if not (int(mine["price"]) > 0 and feed and int(mine["price"]) == int(feed["price"]) // 10**7 and mine["timestamp"] == feed["timestamp"]
                and p["age"] <= ORACLE["max_age"]):
            problems.append(f"{s}: oracle {mine}, feed {feed}, age {p['age']} s")
    proof = {"oracle": oracle, "reads": reads, "prices": prices, "ledger": ledger, "close_time": now}
    print("oracle proof", json.dumps(proof, indent=2), flush=True)
    if problems:
        sys.exit(f"oracle proof failed: {problems}")
    state["oracle_proof"] = proof
    save()


def blend_steps():
    admin = EXPECTED[ADMIN]
    oracle, comet, backstop, factory = (contract_id(a) for a in ("etesia-t3-blend-oracle", "etesia-t3-comet", "etesia-t3-backstop", "etesia-t3-pool-factory"))
    tblnd, pool_hash = sac_id("tBLND"), pinned(WASM["pool"])
    pool_args = {"admin": admin, "name": POOL["name"], "salt": POOL_SALT, "oracle": oracle, "backstop_take_rate": POOL["backstop_take_rate"],
                 "max_positions": POOL["max_positions"], "min_collateral": POOL["min_collateral"]}

    def initialised():
        """get_tokens() traps on an uninitialised Comet (read_tokens: extend_ttl and unwrap of a missing entry)."""
        try:
            return bool(view(comet, "get_tokens"))
        except CliError as error:
            if "Contract not found" in str(error):
                raise
            return False

    def controller():
        if view(comet, "get_controller") != admin:
            sys.exit(f"the Comet's controller is {view(comet, 'get_controller')}, not {admin}")

    def upload(_):
        stdout, hashes = command(["contract", "upload", "--wasm", str(FIXTURES / WASM["pool"]), "--optimize=false", "--source-account", ADMIN, "--network", "testnet"])
        assert stdout.splitlines()[-1] == pool_hash, (stdout, pool_hash)
        return pool_hash, hashes

    def pool_effect():
        """The factory refuses the same deploy once the pool exists at its address (or fails for another reason: stop too)."""
        if executable(factory)[0] is None:
            return False
        try:
            view(factory, "deploy", **pool_args)
        except CliError:
            return True
        return False

    def pool_after():
        record = state["pool_deploy"]
        assert record.get("returned") in (None, record["pool"]), f"factory.deploy returned {record['returned']}, simulated {record['pool']}"
        assert view(factory, "is_pool", pool_address=record["pool"]) is True, f"factory.is_pool({record['pool']}) is not true"
        if (code := executable(record["pool"])[0]) != pool_hash:
            sys.exit(f"pool_deploy: the code at {record['pool']} is {code}, not the pinned {WASM['pool']} {pool_hash}")

    def status_args():
        data = view(backstop, "pool_data", pool=pool())
        blnd, usdc = int(data["blnd"]) // S, int(data["usdc"]) // S
        threshold = min(blnd**4 * usdc * S, 2**127 - 1) // 10**25  # Blend pool/src/pool/status.rs:129-148 (saturating)
        if threshold < S or int(data["q4w_pct"]) >= 5_000_000:
            sys.exit(f"pool_status: backstop threshold {threshold} (needs {S}), q4w_pct {data['q4w_pct']} (needs < 5000000); nothing sent")
        return {"pool_status": 0}
    simulated = pool() or "(from a simulation of factory.deploy, once the factory exists)"
    if not pool() and executable(factory)[0]:
        try:
            simulated = view(factory, "deploy", **pool_args)
        except CliError as error:
            simulated = "(factory.deploy fails in simulation: " + str(error).strip().splitlines()[-1] + ")"
    steps = [deployment("comet_deploy", "etesia-t3-comet", "comet", {}),
             call("comet_init", ADMIN, comet, "init", {"controller": admin, "tokens": [tblnd, USDC], "weights": COMET["weights"],
                                                       "balances": [str(COMET["tBLND"]), str(COMET["USDC"])], "swap_fee": COMET["swap_fee"]},
                  initialised, controller),
             # The emitter is an account: only distribute and drop call it (Blend backstop/src/contract.rs:309,
             # backstop/src/emissions/manager.rs:100-102 at c19abee), and this stack has no emissions.
             deployment("backstop_deploy", "etesia-t3-backstop", "backstop", {"backstop_token": comet, "emitter": admin, "blnd_token": tblnd,
                                                                               "usdc_token": USDC, "pool_factory": factory, "drop_list": []}),
             {"key": "pool_upload", "signer": ADMIN, "optional": True, "run": upload,
              "text": f"contract upload {WASM['pool']} ({pool_hash}), only if `ledger entry fetch contract-code` finds no code entry",
              "effect": lambda: bool(fetch("contract-code", "--wasm-hash", pool_hash))},
             deployment("factory_deploy", "etesia-t3-pool-factory", "factory", {"pool_init_meta": {"backstop": backstop, "blnd_id": tblnd, "pool_hash": pool_hash}}),
             {"key": "pool_deploy", "signer": ADMIN, "address": ("pool", simulated),
              "text": f"{factory} deploy {json.dumps(pool_args)}; effect check: the same deploy fails in simulation", "effect": pool_effect,
              "inputs": lambda: {"contract": factory, "args": pool_args, "pool": view(factory, "deploy", **pool_args)},
              "run": lambda i: invoke(factory, "deploy", source=ADMIN, **i["args"]), "after": pool_after}]
    for symbol, config in RESERVES:
        token = TOKENS[symbol]
        listed = lambda token=token: bool(pool()) and token in view(pool(), "get_reserve_list")

        def index(symbol=symbol, token=token, config=config):
            returned, read = state[f"reserve_set_{symbol}"].get("returned"), view(pool(), "get_reserve", asset=token)["config"]["index"]
            if returned not in (None, config["index"]) or read != config["index"]:
                sys.exit(f"reserve {symbol}: set_reserve returned {returned}, get_reserve index {read}, expected {config['index']}")
        steps += [call(f"reserve_queue_{symbol}", ADMIN, pool, "queue_set_reserve", {"asset": token, "metadata": config}, listed),
                  call(f"reserve_set_{symbol}", ADMIN, pool, "set_reserve", {"asset": token}, listed, index)]
    deposit = call("backstop_deposit", ADMIN, backstop, "deposit", lambda: {"from": admin, "pool_address": pool(), "amount": int(view(comet, "balance", id=admin))},
                   lambda: bool(pool()) and int(view(backstop, "user_balance", pool=pool(), user=admin)["shares"]) > 0)
    deposit["text"] = f"{backstop} deposit from {admin} to the pool: every Comet share the admin holds (now {shown(comet_shares(comet, admin))})"
    status = call("pool_status", ADMIN, pool, "set_status", status_args, lambda: bool(pool()) and view(pool(), "get_config")["status"] == 0)
    status["text"] = f"{pool() or '<pool>'} set_status 0, after the backstop threshold check (pool_data, Blend pool/src/pool/status.rs:129-148)"
    return steps + [deposit, status]


def comet_shares(comet, admin):
    try:
        return int(view(comet, "balance", id=admin))
    except CliError:
        return "Comet not deployed"


def blend_finish():
    backstop, p = contract_id("etesia-t3-backstop"), pool()
    reads = {"config": view(p, "get_config"), "reserve_list": view(p, "get_reserve_list"),
             "reserves": {s: view(p, "get_reserve", asset=TOKENS[s]) for s, _ in RESERVES}, "backstop_pool_data": view(backstop, "pool_data", pool=p),
             "admin": view(p, "get_admin"), "ledger": latest()[0]}
    c = reads["config"]
    problems = [f"{s} config {reads['reserves'][s]['config']}" for s, config in RESERVES if reads["reserves"][s]["config"] != config]
    if (c["status"], c["bstop_rate"], c["max_positions"], int(c["min_collateral"]), c["oracle"]) != \
            (0, POOL["backstop_take_rate"], POOL["max_positions"], POOL["min_collateral"], contract_id("etesia-t3-blend-oracle")):
        problems.append(f"get_config {c}")
    if reads["reserve_list"] != [XLM, USDC] or reads["admin"] != EXPECTED[ADMIN]:
        problems.append(f"reserve list {reads['reserve_list']}, admin {reads['admin']}")
    state["blend_reads"] = reads
    save()
    print("blend", json.dumps(reads, indent=2), flush=True)
    if problems:
        sys.exit(f"blend reads differ from the recipe: {problems}")


def liquidity_steps():
    lend = lambda: {"from": address_of(LENDER), "spender": address_of(LENDER), "to": address_of(LENDER),
                    "requests": [{"request_type": SUPPLY, "address": XLM, "amount": str(LENDER_XLM)}]}
    step_ = call("lend", LENDER, pool, "submit", lend, lambda: bool(pool() and address_of(LENDER)) and "0" in view(pool(), "get_positions", address=address_of(LENDER))["supply"])
    step_["text"] = f"{pool() or '<pool>'} submit: supply {units(LENDER_XLM)} XLM (request 0, reserve index 0), from = spender = to = {address_of(LENDER) or LENDER}"
    return [step_]


def aggregator_constructor():
    return {"admin": EXPECTED[ADMIN], "treasury": EXPECTED[TREASURY], **AGGREGATOR, "soroswap_router": ROUTER, "aqua_router": inputs["aqua_router"]}


def aggregator_steps():
    return [deployment("aggregator_deploy", "etesia-t3-v3-copy", "aggregator", aggregator_constructor())]


def aggregator_checks():
    copy = inputs["v3_copy"]
    return [(f"Tranche 2 copy {copy} code {executable(copy)[0]} (stays as it is); the new copy's pinned code {pinned(WASM['aggregator'])}", True)]


def aggregator_finish():
    record = state["aggregator_deploy"]
    record["config"] = view(record["contract"], "config")
    save()
    if record["config"] != {**aggregator_constructor(), "paused": False, "pend_admin": None}:
        sys.exit(f"aggregator config() differs from its constructor input: {record['config']}")
    print("aggregator config", record["config"], flush=True)


def pair_exists(taqua):
    try:
        return bool(view(FACTORY, "get_pair", token_a=USDC, token_b=taqua))
    except CliError:
        return False


def stand_in_round():
    return view(STELLAR_FEED["contract"], "lastprice", asset=STELLAR_FEED["asset"])


def pair_steps():
    taqua = sac_id("tAQUA")

    def pair_inputs():
        ledger, now = latest()
        r = stand_in_round()
        if not r or now - r["timestamp"] > PAIR_FRESH:
            sys.exit(f"pair_add: the feed round {r} is older than {PAIR_FRESH} s at {now}; nothing sent")
        x = PAIR_USDC * 10**14 // int(r["price"])
        return {"contract": ROUTER, "round": r, "ledger": ledger, "args": {"token_a": USDC, "token_b": taqua, "amount_a_desired": PAIR_USDC, "amount_b_desired": x,
                                                                          "amount_a_min": PAIR_USDC, "amount_b_min": x, "to": ISSUER, "deadline": now + 300}}

    def after():
        record = state["pair_add"]
        if "after" in record:
            return
        pair = view(FACTORY, "get_pair", token_a=USDC, token_b=taqua)
        token_0, reserves = view(pair, "token_0"), [int(x) for x in view(pair, "get_reserves")]
        u, a = reserves if token_0 == USDC else reserves[::-1]
        bps = (Fraction(u * 10**14, a * int(record["round"]["price"])) - 1) * 10_000
        record["after"] = {"pair": pair, "token_0": token_0, "token_1": view(pair, "token_1"), "reserves": reserves, "code_hash": executable(pair)[0],
                           "mid_vs_feed_bps": float(bps), "lp_held_by_issuer": view(pair, "balance", id=ISSUER), "round": record["round"], "ledger": latest()[0]}
        save()
        print("pair", json.dumps(record["after"], indent=2), flush=True)
        if abs(bps) > 1:
            sys.exit(f"pair mid is {float(bps)} bps from the feed price")
    r = stand_in_round()
    x = units(PAIR_USDC * 10**14 // int(r["price"])) if r else "?"
    return [{"key": "pair_add", "signer": REALIGN, "effect": lambda: pair_exists(taqua), "inputs": pair_inputs, "after": after,
             "run": lambda i: invoke(ROUTER, "add_liquidity", source=REALIGN, **i["args"]),
             "text": f"{ROUTER} add_liquidity {units(PAIR_USDC)} USDC + {x} tAQUA {sac_id('tAQUA')} (at the feed round now, {r}; re-read when sent), "
                     f"minimums equal to the amounts, to {ISSUER}, deadline now + 300 s"}]


def pair_checks():
    feed, now = STELLAR_FEED["contract"], latest()[1]
    reads = {"base": view(feed, "base"), "decimals": view(feed, "decimals"), "resolution": view(feed, "resolution")}
    r = stand_in_round()
    return [("factory get_pair(USDC, tAQUA) finds no pair", not pair_exists(sac_id("tAQUA"))),
            (f"feed {feed} base, decimals, resolution {reads}", reads == {k: STELLAR_FEED[k] for k in reads}),
            (f"feed lastprice(AQUA key) {r}, age {r and now - r['timestamp']} s, at most {PAIR_FRESH}", bool(r) and now - r["timestamp"] <= PAIR_FRESH)]


def prove_steps():
    oracle, borrower = contract_id("etesia-t3-blend-oracle"), address_of(BORROWER)
    usdc = inputs["assets"]["USDC"]["classic"]

    def reads():
        return {"config": at(view(pool(), "get_config")), "lastprice": {s: at(view(oracle, "lastprice", asset={"Stellar": t})) for s, t in TOKENS.items()},
                "xlm_balance": at(int(view(XLM, "balance", id=borrower)))}

    def borrow_after():
        record = state["borrow"]
        if "after" in record:
            return
        after = {**reads(), "positions": at(view(pool(), "get_positions", address=borrower)),
                 "reserves": {s: at(view(pool(), "get_reserve", asset=t)) for s, t in TOKENS.items()}}
        after["xlm_balance_change"] = after["xlm_balance"]["value"] - record["before"]["xlm_balance"]["value"]
        record["after"] = after
        save()
        print("borrow", json.dumps(after, indent=2), flush=True)

    def swap_inputs():
        reserves = [int(x) for x in view(XLM_PAIR, "get_reserves")]
        r_in, r_out = reserves if view(XLM_PAIR, "token_0") == USDC else reserves[::-1]
        net = SWAP_CHECK_USDC - SWAP_CHECK_USDC * AGGREGATOR["protocol_bps"] // 10_000
        expected = r_out * net * 997 // (r_in * 1000 + net * 997)
        return {"contract": contract_id("etesia-t3-v3-copy"), "reserves": reserves, "route_amount_in": net, "expected_out": expected,
                "treasury_usdc_before": at(balance(EXPECTED[TREASURY], usdc)), "xlm_balance_before": at(int(view(XLM, "balance", id=borrower))),
                "args": {"user": borrower, "token_in": USDC, "amount_in": SWAP_CHECK_USDC, "token_out": XLM, "min_out": expected * 99 // 100,
                         "routes": [{"amount_in": str(net), "hops": [{"Soroswap": {"pair": XLM_PAIR, "token_in": USDC, "token_out": XLM}}]}]}}

    def swap_after():
        record = state["swap_check"]
        if "after" in record:
            return
        treasury = at(balance(EXPECTED[TREASURY], usdc))
        record["after"] = {"treasury_usdc_after": treasury, "fee": treasury["value"] - record["treasury_usdc_before"]["value"], "output": record.get("returned"),
                           "xlm_balance_change": int(view(XLM, "balance", id=borrower)) - record["xlm_balance_before"]["value"], "ledger": latest()[0]}
        save()
        print("swap check", json.dumps(record["after"], indent=2), flush=True)
    requests = [{"request_type": SUPPLY_COLLATERAL, "address": USDC, "amount": str(BORROW["collateral_usdc"])},
                {"request_type": BORROW_REQUEST, "address": XLM, "amount": str(BORROW["borrow_xlm"])}]
    return [{"key": "borrow", "signer": BORROWER, "after": borrow_after,
             "text": f"{pool() or '<pool>'} submit: {units(BORROW['collateral_usdc'])} USDC as collateral (request 2), borrow {units(BORROW['borrow_xlm'])} XLM "
                     f"(request 4), from = spender = to = {borrower or BORROWER}; reads before and after",
             "effect": lambda: bool(pool() and borrower) and "0" in view(pool(), "get_positions", address=borrower)["liabilities"],
             "inputs": lambda: {"contract": pool(), "args": {"from": borrower, "spender": borrower, "to": borrower, "requests": requests}, "before": reads()},
             "run": lambda i: invoke(i["contract"], "submit", source=BORROWER, **i["args"])},
            {"key": "swap_check", "signer": BORROWER, "effect": None, "inputs": swap_inputs, "after": swap_after,
             "text": f"{contract_id('etesia-t3-v3-copy')} swap_exact_in {units(SWAP_CHECK_USDC)} USDC for XLM, one route, one Soroswap hop over {XLM_PAIR}, "
                     f"route amount_in net of {AGGREGATOR['protocol_bps']} bps, min_out 99% of the constant-product output",
             "run": lambda i: invoke(i["contract"], "swap_exact_in", source=BORROWER, **i["args"])}]


def prove_checks():
    usdc, borrower = inputs["assets"]["USDC"]["classic"], address_of(BORROWER)
    return [(f"balances now: {BORROWER} {shown(balance(borrower, usdc))} USDC, {shown(balance(borrower, 'native'))} XLM; "
             f"{TREASURY} {shown(balance(EXPECTED[TREASURY], usdc))} USDC", True)]


BUILDERS = {"accounts": accounts_steps, "oracle": oracle_steps, "blend": blend_steps, "liquidity": liquidity_steps,
            "aggregator": aggregator_steps, "pair": pair_steps, "prove": prove_steps}
CHECKS = {"accounts": accounts_checks, "oracle": feed_checks, "liquidity": feed_checks, "aggregator": aggregator_checks, "pair": pair_checks, "prove": prove_checks}
FINISH = {"oracle": oracle_proof, "blend": blend_finish, "aggregator": aggregator_finish}
DEPENDS = {"accounts": [], "oracle": [], "blend": ["accounts", "oracle"], "liquidity": ["accounts", "oracle", "blend"], "aggregator": [],
           "pair": ["accounts"], "prove": ["accounts", "oracle", "blend", "liquidity", "aggregator"]}


def effect_of(s):
    """The step's chain read: True or False; None when the state record is its only guard; "not deployed" when it reads a
    contract that does not exist."""
    if s["effect"] is None:
        return None
    try:
        return bool(s["effect"]())
    except CliError as error:
        if "Contract not found" in str(error):
            return "not deployed"
        raise


def done(s):
    record = state.get(s["key"])
    return bool(record) and ("transactions" in record or "identity" in s)


def complete(mode):
    """Every step of `mode` recorded as included (or an optional upload on chain) and its effect on chain."""
    try:
        for s in BUILDERS[mode]():
            effect = effect_of(s)
            ok = effect is True if s.get("optional") and s["key"] not in state else done(s) and effect in (True, None)
            if not ok:
                return False
    except CliError:
        return False
    return True


def describe(n, s):
    signer = f"{s['signer']} {address_of(s['signer']) or '(address after creation)'}" if s["signer"] else "friendbot"
    record = state.get(s["key"])
    recorded = ("not recorded" if not record else f"recorded: {record['address']}" if "identity" in s else
                "recorded, included at ledger " + ", ".join(str(t["ledger"]) for t in record["transactions"]) if "transactions" in record
                else f"recorded: {record['hashes']}, inclusion not checked yet")
    try:
        effect = {True: "yes", False: "no", None: "no chain read (the state record is the only guard)"}.get(effect_of(s), "not deployed")
    except CliError as error:
        effect = "read failed: " + str(error).strip().splitlines()[-1]
    return f"  {n}. {s['text']}\n     signs: {signer}; {recorded}; effect on chain: {effect}"


def deployed_text(address):
    if not str(address).startswith("C"):
        return ""
    code = executable(address)[0]
    return " (not deployed)" if code is None else f" (code {code})"


def identity(s):
    """Create and fund (friendbot) a new identity once; its address is recorded as the key check's expected value."""
    name, key = s["identity"], s["key"]
    if key not in state:
        found = public_key(name)
        if found and fetch("account", "--account", found):
            sys.exit(f"{key}: {name} exists with a funded account but {STATE} has no record of it; nothing sent")
        if not found:
            command(["keys", "generate", name, "--network", "testnet", "--fund"], logged=False)
        state[key] = {"alias": name, "address": public_key(name)}
        save()
    if not fetch("account", "--account", state[key]["address"]):
        command(["keys", "fund", name, "--network", "testnet"])
    print("identity", name, state[key]["address"], flush=True)


def execute(s):
    key = s["key"]
    if "identity" in s:
        return identity(s)
    if key not in state:
        effect = effect_of(s)
        if s.get("optional") and effect is True:
            return print(key, "on chain already: nothing sent", flush=True)
        if effect is True:
            sys.exit(f"{key}: {STATE} has no record of this step but its effect is on chain; nothing sent ({s['text']})")

    def run():
        returned, hashes = s["run"](inputs)
        return {"returned": returned, "hashes": hashes}
    inputs = s["inputs"]() if key not in state and "inputs" in s else {}
    record = step(key, run, {"signer": s["signer"], **inputs})
    receipts(key, record)
    if "after" in s:
        s["after"]()
    print("done", key, [(t["hash"], t["ledger"]) for t in record["transactions"]], flush=True)


def mode_run(mode, yes):
    steps, checks = BUILDERS[mode](), CHECKS.get(mode, list)()
    print(f"mode {mode}: {len(steps)} steps")
    for s in steps:
        if "address" in s:
            print(f"  derived address {s['address'][0]}: {s['address'][1]}{deployed_text(s['address'][1])}")
    for text, ok in checks:
        print(f"  precheck {'ok' if ok else 'FAILED'}: {text}")
    for n, s in enumerate(steps, 1):
        print(describe(n, s))
    if not yes:
        return print("nothing sent; rerun with --yes to send")
    if missing := [m for m in DEPENDS[mode] if not complete(m)]:
        sys.exit(f"refuse: {mode} needs {missing} complete (state and chain); nothing sent")
    if any(not done(s) for s in steps) and not all(ok for _, ok in checks):
        sys.exit("refuse: a precheck failed; nothing sent")
    checked = [s["signer"] for s in steps if s["signer"] and address_of(s["signer"])]
    check_keys(list(dict.fromkeys(checked)))
    for s in steps:
        if s["signer"] and s["signer"] not in checked:  # a new identity, created by an earlier step of this run
            check_keys([s["signer"]])
            checked.append(s["signer"])
        execute(s)
    FINISH.get(mode, lambda: None)()


def manifest(yes):
    print("plan: no transaction; reads the code hash of every contract of the stack and writes", MANIFEST.relative_to(ROOT))
    missing = [m for m in BUILDERS if not complete(m)]
    print("modes not complete:", ", ".join(missing) or "none")
    if not yes:
        return print("nothing written; rerun with --yes to write")
    if missing:
        sys.exit("refuse: every mode must be complete (state and chain); nothing written")
    first = latest()[0]
    admin = EXPECTED[ADMIN]
    oracle, comet, backstop, factory, aggregator = (contract_id(a) for a in ("etesia-t3-blend-oracle", "etesia-t3-comet", "etesia-t3-backstop",
                                                                              "etesia-t3-pool-factory", "etesia-t3-v3-copy"))
    p, tblnd, taqua, taqua_pair, copy = pool(), sac_id("tBLND"), sac_id("tAQUA"), state["pair_add"]["after"]["pair"], inputs["v3_copy"]
    sums = dict(line.split()[:2] for line in (FIXTURES / "SHA256SUMS").read_text().splitlines() if line.strip())
    files = {name: digest for digest, name in sums.items()}
    # (address, role, deployed_by, etesia_made, pinned file the code must equal, or "stellar-asset"; None for third-party code)
    rows = [(oracle, "Blend oracle-aggregator", "Etesia", True, WASM["oracle"]), (comet, "Blend backstop token (Comet)", "Etesia", True, WASM["comet"]),
            (backstop, "Blend backstop", "Etesia", True, WASM["backstop"]), (factory, "Blend pool factory", "Etesia", True, WASM["factory"]),
            (p, "Blend pool", "Etesia", True, WASM["pool"]), (aggregator, "Soroswap aggregator v3 copy", "Etesia", True, WASM["aggregator"]),
            (copy, "Tranche 2 aggregator copy", "Etesia", True, "soroswap_aggregator_v3.wasm"),
            (tblnd, "tBLND SAC", "Etesia", True, "stellar-asset"), (taqua, "tAQUA SAC", "Etesia", True, "stellar-asset"),
            (TRESERVE["address"], "tRESERVE SAC", "Etesia", True, "stellar-asset"),
            (USDC, "USDC SAC", "Blend", False, None), (XLM, "XLM SAC", None, False, None),
            (ROUTER, "Soroswap router", "Soroswap", False, None), (FACTORY, "Soroswap factory", "Soroswap", False, None),
            (XLM_PAIR, "Soroswap pair", "Soroswap", False, None), (TRESERVE_PAIR, "Soroswap pair", "Soroswap", False, None),
            (taqua_pair, "Soroswap pair", "Soroswap", False, None), (inputs["aqua_router"], "Aquarius router", "Aquarius", False, None),
            (FEED, "Reflector feed", "Reflector", False, None), (STELLAR_FEED["contract"], "Reflector feed", "Reflector", False, None)]
    code, mismatches = [], []
    for address, role, by, made, expected in rows:
        found, ledger = executable(address)
        row = {"address": address, "role": role, "code_hash": found, "ledger": ledger, "deployed_by": by, "etesia_made": made, "pinned_file": sums.get(found)}
        if expected and found != (expected if expected == "stellar-asset" else files[expected]):
            mismatches.append(row)
        if not made and role in MAINNET_PIN:
            row["equals_mainnet_pin"] = found == files[MAINNET_PIN[role]]
        code.append(row)
    if mismatches:
        sys.exit(f"code hash differs from the pinned file; nothing written: {json.dumps(mismatches, indent=2)}")
    pair_rows = [(XLM_PAIR, "third-party pair"), (TRESERVE_PAIR, "Etesia-seeded pair"), (taqua_pair, "Etesia-seeded pair")]
    result = {
        "label": "Testnet dependency stack of the vault revision; Etesia-deployed copies of mainnet code and Etesia-issued stand-in assets are labelled; no mainnet claim",
        "passphrase": PASSPHRASE, "ledgers": None,
        "identities": [{"alias": a, "address": address_of(a), "role": ROLES[a]} for a in ROLES],
        "assets": [{"symbol": "USDC", "address": USDC, "classic": inputs["assets"]["USDC"]["classic"], "decimals": 7, "etesia_made": False, "label": "Blend testnet USDC"},
                   {"symbol": "XLM", "address": XLM, "classic": "native", "decimals": 7, "etesia_made": False, "label": "native XLM SAC"},
                   {"symbol": "tRESERVE", "address": TRESERVE["address"], "classic": TRESERVE["classic"], "decimals": 7, "etesia_made": True, "label": TRESERVE["stand_in"]},
                   *({"symbol": c, "address": sac_id(c), "classic": ASSETS[c], "decimals": 7, "etesia_made": True, "label": STAND_INS[c]} for c in ("tAQUA", "tBLND"))],
        "stand_in": {"asset": taqua, "classic": ASSETS["tAQUA"], "pair": taqua_pair, "feed": STELLAR_FEED},
        "blend": {"pool": p, "name": POOL["name"], "admin": view(p, "get_admin"), "config": view(p, "get_config"),
                  "reserves": [{"asset": TOKENS[s], "config": view(p, "get_reserve", asset=TOKENS[s])["config"]} for s, _ in RESERVES],
                  "oracle": {"address": oracle, "base": view(oracle, "base"), "decimals": view(oracle, "decimals"), "max_age": view(oracle, "max_age"),
                             "oracles": view(oracle, "oracles"), "asset_configs": view(oracle, "asset_configs")},
                  "backstop": backstop, "backstop_token": comet, "pool_factory": factory, "emitter": {"address": admin, "note": "an account: no emissions"},
                  "backstop_pool_data": view(backstop, "pool_data", pool=p)},
        "aggregator": {"address": aggregator, "config": view(aggregator, "config"),
                       "tranche_2_copy": {"address": copy, "code_hash": executable(copy)[0], "label": "Tranche 2 copy, other code, not used by the revision"}},
        "soroswap": {"factory": FACTORY, "router": ROUTER,
                     "pairs": [{"address": a, "tokens": [view(a, "token_0"), view(a, "token_1")], "label": label} for a, label in pair_rows]},
        "reflector": [{"contract": FEED, "base": ORACLE["base"], "decimals": 14, "resolution": 300, "role": "external feed, read by the Blend oracle"},
                      {**STELLAR_FEED, "role": "Stellar-assets feed, the stand-in's price"}],
        "code": code,
        "proof": {"borrow": state["borrow"]["transactions"][-1], "swap_check": state["swap_check"]["transactions"][-1], "oracle_proof": state["oracle_proof"]},
        "transactions": {k: {"signer": r["signer"], "transactions": r["transactions"]} for k, r in state.items() if isinstance(r, dict) and "transactions" in r}}
    ledgers = [first, latest()[0]] + [r["ledger"] for r in code]
    result["ledgers"] = {"first": min(ledgers), "last": max(ledgers)}
    MANIFEST.write_text(json.dumps(result, indent=2) + "\n")
    print("wrote", MANIFEST.relative_to(ROOT), hashlib.sha256(MANIFEST.read_bytes()).hexdigest())


def status(_yes):
    for mode, build in BUILDERS.items():
        print(f"mode {mode}:")
        for n, s in enumerate(build(), 1):
            print(describe(n, s))
    known = {**{a: address_of(a) for a in ROLES}, **{a: contract_id(a) for a in ("etesia-t3-blend-oracle", "etesia-t3-comet", "etesia-t3-backstop",
                                                                                 "etesia-t3-pool-factory", "etesia-t3-v3-copy")},
             "pool": pool(), "tBLND SAC": sac_id("tBLND"), "tAQUA SAC": sac_id("tAQUA"), "tAQUA pair": state.get("pair_add", {}).get("after", {}).get("pair")}
    print("addresses known so far:")
    for name, address in known.items():
        print(f"  {name}: {address}{deployed_text(address) if address else ''}")


# Both the RPC this script reads and the network the CLI signs for must be testnet.
if __name__ == "__main__":
    cli_network = json.loads(command(["network", "info", "--network", "testnet", "--output", "json"])[0])
    if PASSPHRASE != rpc("getNetwork")["passphrase"] or PASSPHRASE != inputs["passphrase"] or PASSPHRASE != cli_network["passphrase"]:
        sys.exit("Refuse: testnet only")
    mode, rest = (sys.argv[1], sys.argv[2:]) if len(sys.argv) > 1 else (None, [])
    if rest not in ([], ["--yes"]):
        sys.exit(USAGE)
    if INSTANCE:
        sys.exit("refuse: the stack is shared; an instance has no mode here")
    if mode in BUILDERS:
        mode_run(mode, rest == ["--yes"])
    elif mode in ("manifest", "status"):
        {"manifest": manifest, "status": status}[mode](rest == ["--yes"])
    else:
        sys.exit(USAGE)
