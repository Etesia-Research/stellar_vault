#!/usr/bin/env python3
"""Offline tests of `check` in scripts/mainnet-deploy.py: a well-formed unsigned deployment and tampered copies of it, made
from deploy/testnet/t3-19-rehearsal.json at release v0.2.0-rc.2 and encoded with the Stellar CLI. Nothing is signed or sent.
Run: python3 scripts/mainnet_deploy_test.py
"""
import contextlib
import copy
import importlib.util
import io
import json
from pathlib import Path
import re
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("mainnet_deploy", Path(__file__).resolve().parent / "mainnet-deploy.py")
md = importlib.util.module_from_spec(spec)
spec.loader.exec_module(md)
MANIFEST = json.loads((md.ROOT / "deploy/testnet/t3-19-rehearsal.json").read_text())
MANIFEST["release"] = {"tag": "v0.2.0-rc.2"}
OTHER = "GBRMIDTCRLFOOQR4UZWUOBZ6AAMOHZTD2ONQWKBQKHH7HCYILYNTFQEP"
RC1_VAULT = "926fbd4874b2d6ef439a20c59793c9b2b5e4b3b4fef3fe07b181515542fced4f"


def scval(v):
    if v is None:
        return "void"
    if isinstance(v, bool):
        return {"bool": v}
    if isinstance(v, int):
        return {"u32": v}
    if isinstance(v, str):
        return {"address": v} if re.fullmatch("[GC][A-Z2-7]{55}", v) else {"bytes": v} if re.fullmatch("[0-9a-f]{64}", v) else {"symbol": v}
    if isinstance(v, list):
        return {"vec": [scval(x) for x in v]}
    return {"map": [{"key": {"symbol": k}, "val": scval(x)} for k, x in sorted(v.items())]}


def envelope(m, kind):
    """The unsigned, simulated deployment that build makes for `kind`, as `stellar tx decode` prints it."""
    d = md.plan(m, kind, md.TESTNET)
    args = md.scval_form(d["args"])
    if kind == "vault":
        args["config"]["assets"] = [{**a, "kind": [a["kind"]]} for a in args["config"]["assets"]]
    create = {"contract_id_preimage": {"address": {"address": d["deployer"], "salt": d["salt"]}},
              "executable": {"wasm": md.listed(m)[kind]}, "constructor_args": [scval(v) for v in args.values()]}
    subs = []
    if kind == "vault":
        transfer = md.invocation(m["vaults"]["flagship"]["usdc"], "transfer", [{"address": m["seed"]["payer"]}, {"address": d["id"]}, {"i128": str(d["seed"])}], [])
        subs = [md.invocation(d["id"], "__constructor", create["constructor_args"], [transfer])]
    auth = [{"credentials": "source_account", "root_invocation": {"function": {"create_contract_v2_host_fn": create}, "sub_invocations": subs}}]
    return {"tx": {"tx": {"source_account": d["deployer"], "fee": 4068833, "seq_num": "1", "cond": "none", "memo": "none",
                          "operations": [{"source_account": None, "body": {"invoke_host_function": {"host_function": {"create_contract_v2": create}, "auth": auth}}}],
                          "ext": {"v1": {"ext": "v0", "resources": {"footprint": {"read_only": [], "read_write": []}, "instructions": 0, "disk_read_bytes": 0,
                                                                    "write_bytes": 0}, "resource_fee": "4068733"}}},
                   "signatures": []}}


def config_entries(e):
    """The constructor's config map in the operation and in the authorized __constructor call."""
    create = e["tx"]["tx"]["operations"][0]["body"]["invoke_host_function"]
    return [create["host_function"]["create_contract_v2"]["constructor_args"][0]["map"],
            create["auth"][0]["root_invocation"]["sub_invocations"][0]["function"]["contract_fn"]["args"][0]["map"]]


def set_field(e, name, value):
    for entries in config_entries(e):
        next(x for x in entries if x["key"] == {"symbol": name})["val"] = value


def run(m, e):
    """(check's verdict, its output) on the envelope encoded to XDR by the CLI; a refusal is a failure with its message."""
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "tx.xdr"
        (Path(folder) / "tx.json").write_text(json.dumps(e))
        path.write_text(md.cli("xdr", "encode", "--type", "TransactionEnvelope", "--input", "json", str(Path(folder) / "tx.json"), show=False))
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            try:
                return md.check(m, path, m["passphrase"], md.listed(m)), output.getvalue()
            except SystemExit as refusal:
                return False, str(refusal.code)


class Check(unittest.TestCase):
    def caught(self, m, e, text):
        ok, output = run(m, e)
        self.assertFalse(ok)
        self.assertIn(text, output)

    def test_good_pricing(self):
        self.assertTrue(run(MANIFEST, envelope(MANIFEST, "pricing"))[0])

    def test_good_vault(self):
        self.assertTrue(run(MANIFEST, envelope(MANIFEST, "vault"))[0])

    def test_wrong_admin(self):
        e = envelope(MANIFEST, "vault")
        set_field(e, "admin", {"address": OTHER})
        self.caught(MANIFEST, e, "DIFFERS  config.admin")

    def test_one_limit_changed(self):
        e = envelope(MANIFEST, "vault")
        set_field(e, "max_debt_bps", {"u32": MANIFEST["vaults"]["flagship"]["max_debt_bps"] + 1})
        self.caught(MANIFEST, e, "DIFFERS  config.max_debt_bps")

    def test_extra_auth_entry(self):
        e = envelope(MANIFEST, "vault")
        auth = e["tx"]["tx"]["operations"][0]["body"]["invoke_host_function"]["auth"]
        extra = copy.deepcopy(auth[0])
        extra["root_invocation"] = md.invocation(MANIFEST["vaults"]["flagship"]["usdc"], "transfer",
                                                 [{"address": MANIFEST["seed"]["payer"]}, {"address": OTHER}, {"i128": "10000000"}], [])
        auth.append(extra)
        self.caught(MANIFEST, e, "DIFFERS  authorization entries")

    def test_wrong_wasm_hash(self):
        e = envelope(MANIFEST, "vault")
        create = e["tx"]["tx"]["operations"][0]["body"]["invoke_host_function"]
        create["host_function"]["create_contract_v2"]["executable"]["wasm"] = RC1_VAULT
        create["auth"][0]["root_invocation"]["function"]["create_contract_v2_host_fn"]["executable"]["wasm"] = RC1_VAULT
        self.caught(MANIFEST, e, "DIFFERS  executable wasm hash")

    def test_wrong_network(self):
        mainnet = {**MANIFEST, "passphrase": md.MAINNET}
        self.caught(mainnet, envelope(MANIFEST, "vault"), "refuse: vaults.flagship.oracle")
        # the manifest's oracle made consistent with mainnet: the new vault's id in the authorization still differs
        mainnet["vaults"] = {"flagship": {**MANIFEST["vaults"]["flagship"], "oracle": md.contract_id(MANIFEST["provider"]["authority"], MANIFEST["provider"]["salt"], md.MAINNET)}}
        self.caught(mainnet, envelope(MANIFEST, "vault"), "DIFFERS  seed transfer: arguments")


if __name__ == "__main__":
    unittest.main(verbosity=2)
