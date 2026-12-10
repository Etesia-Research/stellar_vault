"""Helpers bound to one harness node by name (its node.json), after scripts/d6-local-resources.py.

    import sys; sys.path.insert(0, '/home/dev/workspace/.worktrees/vault-t3-03/tools/d7-01-harness')
    from common import Node
    n = Node('a')                     # started with: node.py start a --offset N
    usdc = n.command(['contract', 'asset', 'deploy', '--asset', f'USDC:{n.root}', '--source', 'local-root', '--network', 'local'])
    bob = n.new_identity('bob')       # a funded key on this node only
    n.invoke(contract, 'transfer', _source='bob', from_=bob, to=n.root, amount=1)

Every CLI call uses the node's own config dir and network `local`; `_source` names the signing identity
(default the standalone root). Keyword arguments become contract arguments: `from_` -> `--from`,
`pool_id` -> `--pool-id`, dicts and lists as JSON.
"""
import base64
import json
from pathlib import Path
import re
import subprocess
import time
import urllib.request

from node import CLI, environment, folder

ROOT = 'local-root'
CAPTIVE_404 = 'could not query captive core'
SIGNED = re.compile(r'Signing transaction|Transaction hash')
METRICS = ('cpu_insn', 'mem_byte', 'read_entry', 'write_entry', 'ledger_read_byte', 'ledger_write_byte',
           'read_key_byte', 'write_key_byte', 'read_data_byte', 'write_data_byte', 'read_code_byte',
           'write_code_byte', 'emit_event', 'emit_event_byte', 'max_rw_key_byte', 'max_rw_data_byte',
           'max_rw_code_byte', 'max_emit_event_byte', 'invoke_time_nsecs')


def arguments(kwargs):
    args = []
    for key, value in kwargs.items():
        args += ['--' + key.removesuffix('_').replace('_', '-'),
                 json.dumps(value, separators=(',', ':')) if isinstance(value, (dict, list)) else str(value)]
    return args


def metrics(diagnostic):
    # The host's `core_metrics` diagnostic events: topic 1 names the metric, data is its u64 value.
    found = {}
    for event in diagnostic:
        body = event['event']['body']['v0']
        if body['topics'][:1] == [{'symbol': 'core_metrics'}]:
            found[body['topics'][1]['symbol']] = int(body['data']['u64'])
    return {k: found[k] for k in METRICS if k in found}


def calls(diagnostic):
    # Contract invocations by function name (`fn_call` diagnostic events): each one instantiates a VM.
    count = {}
    for event in diagnostic:
        topics = event['event']['body']['v0']['topics']
        if topics[:1] == [{'symbol': 'fn_call'}]:
            count[topics[2]['symbol']] = count.get(topics[2]['symbol'], 0) + 1
    return dict(sorted(count.items(), key=lambda kv: -kv[1]))


def resources(data):
    r = data['resources']
    return {'instructions': r['instructions'], 'disk_read_bytes': r['disk_read_bytes'], 'write_bytes': r['write_bytes'],
            'footprint_read_only': len(r['footprint']['read_only']), 'footprint_read_write': len(r['footprint']['read_write']),
            'resource_fee': int(data['resource_fee'])}


class Node:
    def __init__(self, name):
        self.info = json.loads((folder(name) / 'node.json').read_text())
        self.data = Path(self.info['data'])
        self.url = self.info['rpc_url']
        self.root = self.info['root_account']
        assert self.rpc('getNetwork')['passphrase'] == self.info['passphrase'], 'RPC is not this local node'

    def run(self, args, stdin=None):
        """`stellar <args>` with this node's config dir; the completed process, whatever its exit code. Run again (up to 5
        times) when the RPC answered with its transient 'could not query captive core ... (404)' before anything was signed."""
        for attempt in range(1, 6):
            result = subprocess.run([CLI, '--config-dir', self.info['config_dir'], *args], text=True, capture_output=True,
                                    input=stdin, env=environment(self.data), cwd='/')  # see node.cli
            if not (result.returncode and CAPTIVE_404 in result.stderr and not SIGNED.search(result.stderr)) or attempt == 5:
                return result
            time.sleep(3)

    def command(self, args, stdin=None):
        result = self.run(args, stdin)
        if result.returncode:
            raise RuntimeError(' '.join(args[:6]) + '\n' + result.stderr)
        return result.stdout.strip()

    def rpc(self, method, **params):
        request = urllib.request.Request(self.url, headers={'Content-Type': 'application/json'},
                                         data=json.dumps({'jsonrpc': '2.0', 'id': 1, 'method': method, 'params': params}).encode())
        response = json.load(urllib.request.urlopen(request, timeout=60))
        if 'error' in response:
            raise RuntimeError(response['error'])
        return response['result']

    def address(self, identity):
        return self.command(['keys', 'address', identity])

    def new_identity(self, name, xlm=100_000_000):
        """A new key in this node's config dir, funded with `xlm` XLM by the root. Returns its address."""
        self.command(['keys', 'generate', name])
        address = self.address(name)
        self.command(['tx', 'new', 'create-account', '--source', ROOT, '--destination', address,
                      '--starting-balance', str(xlm * 10**7), '--network', 'local'])
        return address

    def invoke(self, contract, method, _source=ROOT, **kwargs):
        out = self.command(['contract', 'invoke', '--id', contract, '--source', _source, '--network', 'local', '--', method, *arguments(kwargs)])
        return json.loads(out) if out else None

    def deploy(self, wasm, _source=ROOT, **kwargs):
        args = ['contract', 'deploy', '--wasm', str(wasm), '--source', _source, '--network', 'local']
        return self.command(args + (['--', *arguments(kwargs)] if kwargs else [])).splitlines()[-1]

    def upload(self, wasm, _source=ROOT):
        return self.command(['contract', 'upload', '--wasm', str(wasm), '--source', _source, '--network', 'local']).splitlines()[-1]

    def build_only(self, contract, method, _source=ROOT, **kwargs):
        """The unsigned, unsimulated envelope (base64) of one invocation."""
        return self.command(['contract', 'invoke', '--id', contract, '--source', _source, '--network', 'local', '--build-only', '--',
                             method, *arguments(kwargs)])

    def simulate(self, xdr, xdr_format='json', **params):
        """The node's own simulateTransaction: the full RPC result (`xdrFormat` json by default, None for base64)."""
        return self.rpc('simulateTransaction', transaction=xdr, **({'xdrFormat': xdr_format} if xdr_format else {}), **params)

    def send(self, contract, method, _source=ROOT, **kwargs):
        """One invocation through the CLI (simulate, sign, send). Returns its exit code, output and the hash, None if never sent."""
        result = self.run(['contract', 'invoke', '--id', contract, '--source', _source, '--network', 'local', '--send', 'yes', '--',
                           method, *arguments(kwargs)])
        hashes = re.findall(r'(?:Signing transaction|Transaction hash):\s*([0-9a-f]{64})', result.stderr)
        return {'returncode': result.returncode, 'stdout': result.stdout.strip(), 'stderr': result.stderr, 'hash': hashes[-1] if hashes else None}

    def send_xdr(self, xdr, _source=ROOT, timeout=60):
        """Sign an assembled envelope (its resources as given, no simulation) and submit it through RPC. Returns the hash
        and the sendTransaction response; the hash is None if the RPC refused the transaction."""
        signed = self.command(['tx', 'sign', '--sign-with-key', _source, '--network', 'local'], stdin=xdr)
        sent = self.rpc('sendTransaction', transaction=signed)
        if sent['status'] not in ('PENDING', 'DUPLICATE'):
            return {'hash': None, 'send': sent}
        deadline = time.monotonic() + timeout
        while self.rpc('getTransaction', hash=sent['hash'])['status'] == 'NOT_FOUND':
            assert time.monotonic() < deadline, 'Transaction not applied in time: ' + sent['hash']
            time.sleep(0.5)
        return {'hash': sent['hash'], 'send': sent}

    def receipt(self, tx_hash):
        """The applied transaction: status, sizes, declared resources, fees, `core_metrics`, calls by function and both raw responses."""
        tx = self.rpc('getTransaction', hash=tx_hash, xdrFormat='json')
        assert tx['status'] in ('SUCCESS', 'FAILED'), tx
        raw = self.rpc('getTransaction', hash=tx_hash)
        v1 = tx['envelopeJson']['tx']['tx']
        meta = ((tx['resultMetaJson']['v4'].get('soroban_meta') or {}).get('ext') or {}).get('v1') or {}
        diagnostic = tx.get('diagnosticEventsJson', [])
        return {'hash': tx_hash, 'status': tx['status'], 'ledger': tx['ledger'], 'envelope_bytes': len(base64.b64decode(raw['envelopeXdr'])),
                'fee_bid': v1['fee'], 'fee_charged': int(tx['resultJson']['fee_charged']),
                'declared': resources(v1['ext']['v1']) if v1['ext'] != 'v0' else None,
                'charged': {k: int(meta[k]) for k in ('total_non_refundable_resource_fee_charged', 'total_refundable_resource_fee_charged', 'rent_fee_charged') if k in meta},
                'core_metrics': metrics(diagnostic), 'calls': calls(diagnostic), 'raw': {'json': tx, 'base64': raw}}

    def now(self):
        """Close time (unix seconds) of the latest ledger."""
        return int(self.rpc('getLedgers', startLedger=self.rpc('getLatestLedger')['sequence'], pagination={'limit': 1})['ledgers'][0]['ledgerCloseTime'])
