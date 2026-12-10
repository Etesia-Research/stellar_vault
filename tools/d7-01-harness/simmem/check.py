#!/usr/bin/env python3
"""Evidence that simmem agrees with a node's own simulateTransaction, and how its recording-mode figures compare with
the applied receipt's `core_metrics`. Writes simmem-check.json in the evidence folder (OUT).

usage: check.py <node>   (a fresh node started with node.py start <node>, the default settings)

The --lift cases lower the running node's limits through config upgrades after the main cases (see lift_cases).
"""
import base64
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from common import Node  # noqa: E402
from node import CORE, VAULT, http, run  # noqa: E402

BIN = HERE / 'target/release/simmem'
WASM = VAULT / 'fixtures/wasm'
OUT = Path('/home/dev/workspace/doc/t3-sessions/handoff-07/d7-05-harness/simmem-check.json')


def simmem(n, xdr, lift=False):
    result = subprocess.run([str(BIN), '--rpc', n.url, '--tx', xdr] + (['--lift'] if lift else []), text=True, capture_output=True)
    assert result.returncode == 0, result.stdout + result.stderr
    return json.loads(result.stdout)


def decode(n, kind, b64):
    return json.loads(n.command(['xdr', 'decode', '--type', kind, '--input', 'single-base64', '--output', 'json'], stdin=b64))


def contract_events(events):
    """Count and XDR bytes of the contract events among the RPC's diagnostic events: DiagnosticEvent is a bool
    (in_successful_contract_call) then a ContractEvent (ext, optional contract id, type: 0 system, 1 contract, 2 diagnostic)."""
    count = size = 0
    for e in events:
        raw = base64.b64decode(e)
        successful, ext, has_id = struct.unpack('>III', raw[:12])
        kind = struct.unpack('>I', raw[12 + 32 * has_id:16 + 32 * has_id])[0]
        if successful and kind != 2:
            count, size = count + 1, size + len(raw) - 4
    return {'count': count, 'xdr_bytes': size}


def rpc_figures(n, sim):
    r = decode(n, 'SorobanTransactionData', sim['transactionData'])['resources']
    return {'latest_ledger': sim['latestLedger'], 'instructions': r['instructions'], 'disk_read_bytes': r['disk_read_bytes'],
            'write_bytes': r['write_bytes'], 'footprint_read_only': len(r['footprint']['read_only']),
            'footprint_read_write': len(r['footprint']['read_write']), 'min_resource_fee': int(sim['minResourceFee']),
            'contract_events': contract_events(sim.get('events', [])), 'diagnostic_events': len(sim.get('events', [])),
            'auth': sim['results'][0].get('auth', []), 'transaction_data': sim['transactionData']}


def tool_figures(t):
    return {'ledger': t['ledger'], **t['adjusted'], 'min_resource_fee': t['min_resource_fee'],
            'contract_events': {'count': t['contract_events']['count'], 'xdr_bytes': t['contract_events']['xdr_bytes']},
            'diagnostic_events': t['diagnostic_events'], 'auth': t['auth'], 'transaction_data': t['transaction_data']}


def case(n, name, xdr):
    """The RPC's simulation and simmem's default mode at the same ledger, then the transaction simmem assembled, applied."""
    for _ in range(20):
        before = n.simulate(xdr, xdr_format=None)
        t = simmem(n, xdr)
        after = n.simulate(xdr, xdr_format=None)
        sim = next((s for s in (before, after) if s['latestLedger'] == t['ledger']), None)
        if sim:
            break
    assert sim and 'error' not in sim and t['ok'], (sim, t)
    rpc, tool = rpc_figures(n, sim), tool_figures(t)
    keys = [k for k in rpc if k not in ('latest_ledger',)]
    equal = {k: rpc[k] == tool[k] for k in keys}
    sent = n.send_xdr(t['assembled_envelope'])
    assert sent['hash'], sent
    receipt = n.receipt(sent['hash'])
    m = receipt['core_metrics']
    row = {'case': name, 'ledger': t['ledger'], 'rpc_simulateTransaction': rpc, 'simmem_default': tool,
           'adjusted_identical': all(equal.values()), 'field_equal': equal,
           'unadjusted': {'instructions': t['instructions'], 'memory_bytes': t['memory_bytes']},
           'applied': {'hash': receipt['hash'], 'status': receipt['status'], 'ledger': receipt['ledger'], 'core_metrics': m,
                       'declared': receipt['declared'], 'fee_charged': receipt['fee_charged'], 'calls': receipt['calls']},
           'recording_minus_applied': {'instructions': t['instructions'] - m['cpu_insn'], 'memory_bytes': t['memory_bytes'] - m['mem_byte'],
                                       'instructions_ratio': round(t['instructions'] / m['cpu_insn'], 4),
                                       'memory_ratio': round(t['memory_bytes'] / m['mem_byte'], 4)},
           'raw': {'envelope': xdr, 'rpc_simulateTransaction': sim, 'simmem': t}}
    print(name, 'identical' if row['adjusted_identical'] else equal, row['unadjusted'], {k: m[k] for k in ('cpu_insn', 'mem_byte')},
          receipt['status'], flush=True)
    return row, t


def build(n, args):
    return n.command(args + ['--source', 'local-root', '--network', 'local', '--build-only'])


def address(n, t):
    return decode(n, 'ScVal', t['return_value'])['address']


def main_cases(n):
    rows = []
    xlm = n.command(['contract', 'asset', 'deploy', '--asset', 'native', '--source', 'local-root', '--network', 'local']).splitlines()[-1]
    usdc = n.command(['contract', 'asset', 'deploy', '--asset', f'USDC:{n.root}', '--source', 'local-root', '--network', 'local']).splitlines()[-1]
    bob = n.new_identity('bob')
    row, _ = case(n, 'sac_transfer', n.build_only(xlm, 'transfer', from_=n.root, to=bob, amount=10_000_000))
    rows.append(row)
    row, t = case(n, 'upload_soroswap_pair', build(n, ['contract', 'upload', '--wasm', str(WASM / 'soroswap_pair.wasm')]))
    rows.append(row)
    pair_hash = decode(n, 'ScVal', t['return_value'])['bytes']
    n.upload(WASM / 'soroswap_factory.wasm')
    # CLI 28.1.0 refuses --wasm-hash with --build-only; with --wasm it builds the create-contract transaction only.
    row, t = case(n, 'deploy_soroswap_factory', build(n, ['contract', 'deploy', '--wasm', str(WASM / 'soroswap_factory.wasm')]))
    rows.append(row)
    factory = address(n, t)
    n.invoke(factory, 'initialize', setter=n.root, pair_wasm_hash=pair_hash)
    router = n.deploy(WASM / 'soroswap_router.wasm')
    n.invoke(router, 'initialize', factory=factory)
    depth = 10_000_000_000
    row, _ = case(n, 'soroswap_add_liquidity_creating_pair', n.build_only(
        router, 'add_liquidity', token_a=usdc, token_b=xlm, amount_a_desired=depth, amount_b_desired=depth,
        amount_a_min=0, amount_b_min=0, to=n.root, deadline=n.now() + 3600))
    rows.append(row)
    row, _ = case(n, 'soroswap_swap_exact_tokens_for_tokens', n.build_only(
        router, 'swap_exact_tokens_for_tokens', amount_in=10_000_000, amount_out_min=0, path=[usdc, xlm], to=n.root,
        deadline=n.now() + 3600))
    rows.append(row)
    return rows, {'xlm_sac': xlm, 'usdc_sac': usdc, 'factory': factory, 'router': router, 'pair_wasm_hash': pair_hash}


def upgrade(n, **compute):
    """Arm a contract_compute_v0 upgrade on the running node, as node.py does at start (core's get-settings-upgrade-txs,
    signed by the standalone root, then `upgrades?mode=set`), and wait until core reports it."""
    settings = json.loads(Path(n.info['settings']['file']).read_text())
    entry = dict(next(e for e in settings['updated_entry'] if 'contract_compute_v0' in e)['contract_compute_v0'], **compute)
    path = n.data / 'simmem-upgrade.json'
    path.write_text(json.dumps({'updated_entry': [{'contract_compute_v0': entry}]}))
    seed = Path(n.info['config_dir'], 'identity/local-root.toml').read_text().split('"')[1]
    key = base64.b64encode(struct.pack('>II', 0, 0) + base64.b32decode(n.root)[1:33]).decode()
    sequence = n.rpc('getLedgerEntries', keys=[key], xdrFormat='json')['entries'][0]['dataJson']['account']['seq_num']
    encoded = n.command(['xdr', 'encode', '--type', 'ConfigUpgradeSet', str(path)])
    lines = run(n.data, [CORE, 'get-settings-upgrade-txs', n.root, str(sequence), n.info['passphrase'], '--xdr', encoded, '--signtxs'],
                input=seed + '\n').splitlines()
    port = n.info['ports']['core_http']
    ledger = lambda: json.loads(http(port, 'info'))['info']['ledger']['num']  # noqa: E731
    for envelope in lines[:-1:2]:
        assert json.loads(http(port, 'tx', blob=envelope))['status'] == 'PENDING'
        target = ledger() + 2
        while ledger() < target:
            time.sleep(0.5)
    http(port, 'upgrades', mode='set', upgradetime='1970-01-01T00:00:00Z', configupgradesetkey=lines[-1])
    deadline = time.monotonic() + 60
    while json.loads(http(port, 'sorobaninfo'))['tx']['max_instructions'] != int(entry['tx_max_instructions']) or \
            json.loads(http(port, 'sorobaninfo'))['tx']['memory_limit'] != int(entry['tx_memory_limit']):
        assert time.monotonic() < deadline, 'upgrade not applied'
        time.sleep(0.5)
    time.sleep(3)  # let the RPC ingest the upgraded ledger
    return {'tx_max_instructions': int(entry['tx_max_instructions']), 'tx_memory_limit': int(entry['tx_memory_limit'])}


def lift_demo(n, name, xdr, limits):
    """At the lowered limit: the RPC's simulation, simmem default (expected: budget error) and --lift, then the --lift
    envelope applied."""
    sim = n.simulate(xdr, xdr_format=None)
    default = simmem(n, xdr)
    lifted = simmem(n, xdr, lift=True)
    assert not default['ok'] and lifted['ok'], (default, lifted)
    sent = n.send_xdr(lifted['assembled_envelope'])
    receipt = n.receipt(sent['hash']) if sent['hash'] else None
    applied = receipt and {'hash': receipt['hash'], 'status': receipt['status'], 'ledger': receipt['ledger'],
                           'core_metrics': receipt['core_metrics'], 'declared': receipt['declared'], 'fee_charged': receipt['fee_charged'],
                           'result': receipt['raw']['json']['resultJson']['result']}
    print(name, default['error'], {k: lifted[k] for k in ('instructions', 'memory_bytes')}, applied and applied['status'],
          applied and {k: applied['core_metrics'].get(k) for k in ('cpu_insn', 'mem_byte')}, flush=True)
    return {'case': name, 'network_limits': limits,
            'rpc_simulateTransaction': {'latest_ledger': sim['latestLedger'], 'error': sim.get('error')},
            'simmem_default': {k: default.get(k) for k in ('ok', 'error', 'instructions', 'memory_bytes', 'limits', 'ledger', 'last_diagnostic_events')},
            'simmem_lift': {k: lifted.get(k) for k in ('ok', 'instructions', 'memory_bytes', 'limits', 'ledger', 'adjusted', 'assembled_instructions', 'min_resource_fee')},
            'applied': applied if applied else {'send': sent['send']},
            'raw': {'envelope': xdr, 'rpc_simulateTransaction': sim, 'simmem_default': default, 'simmem_lift': lifted}}


def lift_cases(n, contracts):
    """After the main cases, on the same node: a new EURC/USDC pair. (1) tx_max_instructions lowered to 99% of
    add_liquidity's recording-mode instructions (core's minimum is 2,500,000); (2) instructions restored and
    tx_memory_limit lowered to 98% of a swap's recording-mode memory (core's minimum is 2,000,000)."""
    eurc = n.command(['contract', 'asset', 'deploy', '--asset', f'EURC:{n.root}', '--source', 'local-root', '--network', 'local']).splitlines()[-1]
    usdc, router, depth = contracts['usdc_sac'], contracts['router'], 10_000_000_000
    # Built again after each upgrade: the upgrade transactions use the root's sequence numbers.
    add = lambda: n.build_only(router, 'add_liquidity', token_a=eurc, token_b=usdc, amount_a_desired=depth, amount_b_desired=depth,  # noqa: E731
                               amount_a_min=0, amount_b_min=0, to=n.root, deadline=n.now() + 3600)
    swap = lambda: n.build_only(router, 'swap_exact_tokens_for_tokens', amount_in=10_000_000, amount_out_min=0, path=[eurc, usdc],  # noqa: E731
                                to=n.root, deadline=n.now() + 3600)
    measured = simmem(n, add())
    limits = upgrade(n, tx_max_instructions=str(int(measured['instructions'] * 0.99)))
    rows = [lift_demo(n, 'add_liquidity_creating_pair_instructions_limited', add(), limits)]
    rows[0]['at_network_limits'] = {k: measured[k] for k in ('instructions', 'memory_bytes', 'ledger')}
    upgrade(n, tx_max_instructions='400000000')
    measured = simmem(n, swap())
    limits = upgrade(n, tx_memory_limit=int(measured['memory_bytes'] * 0.98))
    rows.append(lift_demo(n, 'swap_memory_limited', swap(), limits))
    rows[1]['at_network_limits'] = {k: measured[k] for k in ('instructions', 'memory_bytes', 'ledger')}
    return rows


if __name__ == '__main__':
    n = Node(sys.argv[1])
    rows, contracts = main_cases(n)
    lift = lift_cases(n, contracts)
    out = {'what': 'simmem (tools/d7-01-harness/simmem) against the node\'s own simulateTransaction; recording-mode figures against the applied core_metrics',
           'label': n.info['label'],
           'simmem': {'binary_sha256': hashlib.sha256(BIN.read_bytes()).hexdigest(),
                      'cargo_lock_sha256': hashlib.sha256((HERE / 'Cargo.lock').read_bytes()).hexdigest(),
                      'crates': 'soroban-env-host =30.0.0 (recording_mode, testutils), soroban-simulation =30.0.0 (unstable-next-api)'},
           'node': {'name': n.info['name'], 'versions': n.info['versions'], 'settings': n.info['settings'], 'limits_at_start': n.info['sorobaninfo']['tx']},
           'contracts': contracts,
           'summary': {'adjusted_identical_in_every_case': all(r['adjusted_identical'] for r in rows),
                       'cases': [{'case': r['case'], 'adjusted_identical': r['adjusted_identical'], **r['unadjusted'],
                                  'applied_cpu_insn': r['applied']['core_metrics']['cpu_insn'], 'applied_mem_byte': r['applied']['core_metrics']['mem_byte'],
                                  **{'recording_minus_applied_' + k: v for k, v in r['recording_minus_applied'].items()}} for r in rows],
                       'lift': [{'case': r['case'], 'network_limits': r['network_limits'], 'default_error': r['simmem_default']['error'],
                                 'rpc_error_head': (r['rpc_simulateTransaction']['error'] or '')[:160],
                                 'lift_instructions': r['simmem_lift']['instructions'], 'lift_memory_bytes': r['simmem_lift']['memory_bytes'],
                                 'applied_status': r['applied'].get('status'),
                                 'applied_cpu_insn': r['applied'].get('core_metrics', {}).get('cpu_insn'),
                                 'applied_mem_byte': r['applied'].get('core_metrics', {}).get('mem_byte')} for r in lift]},
           'cases': rows, 'lift_cases': lift}
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(out, indent=1) + '\n')
    print(json.dumps(out['summary'], indent=1))
