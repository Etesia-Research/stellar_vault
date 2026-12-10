#!/usr/bin/env python3
"""Compare a running harness node's network settings with mainnet's, and check that transactions apply.

usage: check.py <name>

Reads every ConfigSetting entry through the node's RPC (getLedgerEntries) and the node's `sorobaninfo`,
and compares them, field by field and cost-parameter entry by entry, with mainnet (the D7-19 fact sheet,
01-network.json) and the settings file the node was started with. Then deploys one Stellar Asset Contract
and sends one transfer as a second account, and records the receipts' `core_metrics` and one simulation in
both formats. Writes limits-comparison.json, limits-comparison.md and node-check.json in the evidence folder.
"""
import base64
from datetime import UTC, datetime
import hashlib
import json
from pathlib import Path
import re
import statistics
import struct
import sys
import urllib.request

from common import Node

MAINNET = Path('/home/dev/workspace/.worktrees/doc-t3-02/doc/evidence/d7-19-mainnet-fact-sheet-2026-12-09/01-network.json')
OUT = Path('/home/dev/workspace/doc/t3-sessions/handoff-07/d7-05-harness')
PER_TX = {'contract_compute_v0': ('tx_max_instructions', 'tx_memory_limit'),
          'contract_ledger_cost_v0': ('tx_max_disk_read_entries', 'tx_max_disk_read_bytes', 'tx_max_write_ledger_entries', 'tx_max_write_bytes'),
          'contract_ledger_cost_ext_v0': ('tx_max_footprint_entries',), 'contract_events_v0': ('tx_max_contract_events_size_bytes',),
          'contract_bandwidth_v0': ('tx_max_size_bytes',), 'contract_max_size_bytes': (None,), 'contract_data_key_size_bytes': (None,),
          'contract_data_entry_size_bytes': (None,)}
PER_LEDGER = {'contract_compute_v0': ('ledger_max_instructions',),
              'contract_ledger_cost_v0': ('ledger_max_disk_read_entries', 'ledger_max_disk_read_bytes', 'ledger_max_write_ledger_entries', 'ledger_max_write_bytes'),
              'contract_bandwidth_v0': ('ledger_max_txs_size_bytes',), 'contract_execution_lanes': ('ledger_max_tx_count',),
              'contract_parallel_compute_v0': ('ledger_max_dependent_tx_clusters',)}
RENT = ('soroban_state_target_size_bytes', 'rent_fee1_kb_soroban_state_size_low', 'rent_fee1_kb_soroban_state_size_high', 'soroban_state_rent_fee_growth_factor')
# Settings the network rewrites itself, or that hold data rather than limits: shown, not compared.
MAINTAINED = ('live_soroban_state_size_window', 'eviction_iterator', 'frozen_ledger_keys', 'frozen_ledger_keys_delta',
              'freeze_bypass_txs', 'freeze_bypass_txs_delta')
# `sorobaninfo` (basic format) names of the same settings.
SOROBANINFO = {('contract_compute_v0', 'tx_max_instructions'): ('tx', 'max_instructions'), ('contract_compute_v0', 'tx_memory_limit'): ('tx', 'memory_limit'),
               ('contract_ledger_cost_v0', 'tx_max_disk_read_entries'): ('tx', 'max_read_ledger_entries'),
               ('contract_ledger_cost_v0', 'tx_max_disk_read_bytes'): ('tx', 'max_read_bytes'),
               ('contract_ledger_cost_v0', 'tx_max_write_ledger_entries'): ('tx', 'max_write_ledger_entries'),
               ('contract_ledger_cost_v0', 'tx_max_write_bytes'): ('tx', 'max_write_bytes'),
               ('contract_ledger_cost_ext_v0', 'tx_max_footprint_entries'): ('tx', 'max_footprint_size'),
               ('contract_events_v0', 'tx_max_contract_events_size_bytes'): ('tx', 'max_contract_events_size_bytes'),
               ('contract_bandwidth_v0', 'tx_max_size_bytes'): ('tx', 'max_size_bytes'),
               ('contract_max_size_bytes', None): ('max_contract_size',), ('contract_data_key_size_bytes', None): ('max_contract_data_key_size',),
               ('contract_data_entry_size_bytes', None): ('max_contract_data_entry_size',),
               ('contract_compute_v0', 'ledger_max_instructions'): ('ledger', 'max_instructions'),
               ('contract_ledger_cost_v0', 'ledger_max_disk_read_entries'): ('ledger', 'max_read_ledger_entries'),
               ('contract_ledger_cost_v0', 'ledger_max_disk_read_bytes'): ('ledger', 'max_read_bytes'),
               ('contract_ledger_cost_v0', 'ledger_max_write_ledger_entries'): ('ledger', 'max_write_ledger_entries'),
               ('contract_ledger_cost_v0', 'ledger_max_write_bytes'): ('ledger', 'max_write_bytes'),
               ('contract_bandwidth_v0', 'ledger_max_txs_size_bytes'): ('ledger', 'max_tx_size_bytes'),
               ('contract_execution_lanes', 'ledger_max_tx_count'): ('ledger', 'max_tx_count'),
               ('contract_parallel_compute_v0', 'ledger_max_dependent_tx_clusters'): ('max_dependent_tx_clusters',),
               ('contract_compute_v0', 'fee_rate_per_instructions_increment'): ('fee_rate_per_instructions_increment',),
               ('contract_ledger_cost_v0', 'fee_disk_read_ledger_entry'): ('fee_read_ledger_entry',),
               ('contract_ledger_cost_v0', 'fee_write_ledger_entry'): ('fee_write_ledger_entry',),
               ('contract_ledger_cost_v0', 'fee_disk_read1_kb'): ('fee_read_1kb',),
               ('contract_ledger_cost_ext_v0', 'fee_write1_kb'): ('fee_write_1kb',),
               ('contract_historical_data_v0', 'fee_historical1_kb'): ('fee_historical_1kb',),
               ('contract_events_v0', 'fee_contract_events1_kb'): ('fee_contract_events_size_1kb',),
               ('contract_bandwidth_v0', 'fee_tx_size1_kb'): ('fee_transaction_size_1kb',),
               **{('state_archival', f): ('state_archival', f) for f in ('max_entry_ttl', 'min_persistent_ttl', 'min_temporary_ttl',
                                                                       'persistent_rent_rate_denominator', 'temp_rent_rate_denominator',
                                                                       'max_entries_to_archive', 'eviction_scan_size', 'starting_eviction_scan_level')},
               ('state_archival', 'live_soroban_state_size_window_sample_size'): ('state_archival', 'bucketlist_size_window_sample_size'),
               ('state_archival', 'live_soroban_state_size_window_sample_period'): ('state_archival', 'bucket_list_size_snapshot_period'),
               ('scp_timing', 'ledger_target_close_time_milliseconds'): ('scp', 'ledger_close_time_ms'),
               ('scp_timing', 'nomination_timeout_initial_milliseconds'): ('scp', 'nomination_timeout_ms'),
               ('scp_timing', 'nomination_timeout_increment_milliseconds'): ('scp', 'nomination_timeout_inc_ms'),
               ('scp_timing', 'ballot_timeout_initial_milliseconds'): ('scp', 'ballot_timeout_ms'),
               ('scp_timing', 'ballot_timeout_increment_milliseconds'): ('scp', 'ballot_timeout_inc_ms')}


def snake(camel):
    return re.sub(r'(?<!^)(?=[A-Z])', '_', camel.removeprefix('configSetting')).lower()


def norm(value):
    """XDR JSON writes 64-bit integers as strings: compare numbers as numbers."""
    if isinstance(value, dict):
        return {k: norm(v) for k, v in value.items()}
    if isinstance(value, list):
        return [norm(v) for v in value]
    return int(value) if isinstance(value, str) and re.fullmatch(r'-?\d+', value) else value


def get(container, path):
    for key in path:
        container = container[key]
    return container


def category(setting, field):
    if field in PER_TX.get(setting, ()):
        return 'per_transaction'
    if field in PER_LEDGER.get(setting, ()):
        return 'per_ledger'
    if setting == 'state_archival' or field in RENT:
        return 'state_archival_and_rent'
    if setting == 'scp_timing':
        return 'close_time'
    return 'fee'


n = Node(sys.argv[1])
captured = datetime.now(UTC).isoformat(timespec='seconds')
mainnet_doc = json.loads(MAINNET.read_text())
mainnet = {snake(k): v for k, v in mainnet_doc['mainnet']['settings'].items()}
settings_file = Path(n.info['settings']['file'])
fixture = {k: v for e in json.loads(settings_file.read_text())['updated_entry'] for k, v in e.items()}
# Every ConfigSettingId the fact sheet read, by its XDR number, through the node's RPC.
keys = {name: base64.b64encode(struct.pack('>ii', 8, m['id'])).decode() for name, m in mainnet.items()}
response = n.rpc('getLedgerEntries', keys=list(keys.values()), xdrFormat='json')
node_entries, node_modified = {}, {}
for entry in response['entries']:
    (name, value), = entry['dataJson']['config_setting'].items()
    node_entries[name] = value
    node_modified[name] = entry['lastModifiedLedgerSeq']
sorobaninfo = json.loads(urllib.request.urlopen(n.info['core_http_url'] + '/sorobaninfo', timeout=5).read())

rows, cost_params, shown = [], {}, {}
for name, m in mainnet.items():
    if name in MAINTAINED:
        shown[name] = {'mainnet': m.get('value', m.get('decoded_keys')), 'mainnet_missing': m.get('missing', False),
                       'node': node_entries.get(name), 'compared': False,
                       'why': 'maintained by the network each ledger or sample period, or a list of frozen keys / bypass transactions; not a limit'}
        continue
    if name.startswith('contract_cost_params_'):
        mv, fv, nv = (norm(x) for x in (m['value'], fixture.get(name), node_entries.get(name)))
        entries = [{'index': i, 'mainnet': mv[i], 'fixture': fv[i] if fv and i < len(fv) else None, 'node': nv[i] if nv and i < len(nv) else None,
                    'equal': mv[i] == (fv[i] if fv and i < len(fv) else None) == (nv[i] if nv and i < len(nv) else None)} for i in range(len(mv))]
        cost_params[name] = {'mainnet_last_modified': m['last_modified'], 'node_last_modified': node_modified.get(name),
                             'count': {'mainnet': len(mv), 'fixture': len(fv or []), 'node': len(nv or [])},
                             'equal': len(mv) == len(fv or []) == len(nv or []) and all(e['equal'] for e in entries),
                             'differences': [e for e in entries if not e['equal']], 'entries': entries}
        continue
    fields = m['value'].keys() if isinstance(m['value'], dict) else [None]
    for field in fields:
        mv = norm(m['value'][field] if field else m['value'])
        fv = norm((fixture.get(name) or {}).get(field) if field else fixture.get(name))
        nv = norm(node_entries[name][field] if field else node_entries[name])
        row = {'setting': name, 'field': field, 'category': category(name, field), 'mainnet': mv, 'mainnet_last_modified': m['last_modified'],
               'fixture': fv, 'node_ledger_entry': nv, 'node_last_modified': node_modified[name], 'equal': mv == fv == nv}
        if (name, field) in SOROBANINFO:
            row['node_sorobaninfo'] = get(sorobaninfo, SOROBANINFO[name, field])
            row['sorobaninfo_equal_to_entry'] = row['node_sorobaninfo'] == nv
        rows.append(row)

# The node's actual close interval, from its last 30 ledgers.
latest = n.rpc('getLatestLedger')['sequence']
closes = [int(l['ledgerCloseTime']) for l in n.rpc('getLedgers', startLedger=latest - 30, pagination={'limit': 31})['ledgers']]
close_interval = statistics.median(b - a for a, b in zip(closes, closes[1:]))

by_design = [r for r in rows if not r['equal'] and r['category'] in ('state_archival_and_rent', 'close_time')]
unexpected = [r for r in rows if not r['equal'] and r not in by_design]
comparison = {
    'captured_at': captured, 'node': {k: n.info[k] for k in ('name', 'offset', 'rpc_url', 'passphrase', 'versions', 'settings')},
    'mainnet_source': {'file': str(MAINNET), 'sha256': hashlib.sha256(MAINNET.read_bytes()).hexdigest(),
                       'ledger': mainnet_doc['mainnet']['ledger'], 'captured_at': mainnet_doc['mainnet']['captured_at'],
                       'endpoint': mainnet_doc['mainnet']['endpoint'], 'getVersionInfo': mainnet_doc['mainnet']['getVersionInfo']},
    'node_read': {'method': 'getLedgerEntries on LedgerKey.configSetting for each ConfigSettingId 0-20, xdrFormat json, through the node RPC',
                  'latest_ledger': response['latestLedger'], 'sorobaninfo': sorobaninfo},
    'result': {'per_transaction_all_equal': all(r['equal'] for r in rows if r['category'] == 'per_transaction'),
               'per_ledger_all_equal': all(r['equal'] for r in rows if r['category'] == 'per_ledger'),
               'fees_all_equal': all(r['equal'] for r in rows if r['category'] == 'fee'),
               'cost_params_all_equal': all(c['equal'] for c in cost_params.values()),
               'unexpected_differences': [{k: r[k] for k in ('setting', 'field', 'mainnet', 'fixture', 'node_ledger_entry')} for r in unexpected],
               'differences_by_design': [{k: r[k] for k in ('setting', 'field', 'category', 'mainnet', 'fixture', 'node_ledger_entry')} for r in by_design],
               'sorobaninfo_disagrees_with_entry': [{k: r[k] for k in ('setting', 'field', 'node_ledger_entry', 'node_sorobaninfo')}
                                                    for r in rows if r.get('sorobaninfo_equal_to_entry') is False]},
    'by_design': {
        'state_archival_and_rent': 'The fixture is the testnet profile: minimum TTLs and the rent target size are testnet values. They change rent fees '
                                   'and TTL extension amounts, not the instructions, memory, entries or bytes a transaction uses.',
        'close_time': f'scp_timing is configured as on mainnet, but the node closes a ledger every {close_interval} s '
                      '(ARTIFICIALLY_SET_CLOSE_TIME_FOR_TESTING=1000 ms) to run scenarios quickly; mainnet targets 5 s.',
        'not_compared': shown},
    'rows': rows, 'cost_params': cost_params, 'node_close_interval_seconds_median': close_interval}
OUT.mkdir(parents=True, exist_ok=True)
(OUT / 'limits-comparison.json').write_text(json.dumps(comparison, indent=1) + '\n')


def cell(v):
    return f'{v:,}' if isinstance(v, int) else str(v)


lines = ['# Local node settings against mainnet', '',
         f'Node `{n.info["name"]}` ({n.info["versions"]["rpc_getVersionInfo"]["version"]}, {n.info["versions"]["stellar_core"][0]}), '
         f'started with `{settings_file.name}` (SHA-256 `{n.info["settings"]["sha256"][:12]}…`), read {captured} through its RPC '
         f'(`getLedgerEntries` on every config-setting key). Mainnet: `01-network.json` of the D7-19 fact sheet, ledger '
         f'{mainnet_doc["mainnet"]["ledger"]:,}. Raw values in [limits-comparison.json](limits-comparison.json).', '',
         f'- Per-transaction limits equal: **{comparison["result"]["per_transaction_all_equal"]}**',
         f'- Per-ledger limits equal: **{comparison["result"]["per_ledger_all_equal"]}**',
         f'- Fee rates equal: **{comparison["result"]["fees_all_equal"]}**',
         '- CPU and memory cost parameters equal entry by entry: **' + str(comparison['result']['cost_params_all_equal']) + '** ('
         + ', '.join(f'{k.removeprefix("contract_cost_params_")}: {c["count"]["node"]} entries, {len(c["differences"])} different' for k, c in cost_params.items()) + ')',
         f'- Unexpected differences: **{len(unexpected)}**', '',
         '| Category | Setting | Field | Mainnet | Fixture | Node | Equal |', '| --- | --- | --- | ---: | ---: | ---: | --- |']
order = ('per_transaction', 'per_ledger', 'fee', 'state_archival_and_rent', 'close_time')
for r in sorted(rows, key=lambda r: order.index(r['category'])):
    lines.append(f'| {r["category"]} | {r["setting"]} | {r["field"] or "(value)"} | {cell(r["mainnet"])} | {cell(r["fixture"])} | '
                 f'{cell(r["node_ledger_entry"])} | {"yes" if r["equal"] else "**no**"} |')
lines += ['', '## Differences by design', '', '- ' + comparison['by_design']['state_archival_and_rent'], '- ' + comparison['by_design']['close_time'],
          '- Not compared: the live state-size window and the eviction iterator (maintained by each network), and the frozen-key and '
          f'freeze-bypass lists (mainnet freezes {len(mainnet["frozen_ledger_keys"].get("decoded_keys", []))} keys; the node none).']
if comparison['result']['sorobaninfo_disagrees_with_entry']:
    lines += ['', '## `sorobaninfo` against the ledger entry', '',
              'Where Core\'s `sorobaninfo` reports a value other than the ledger entry, the entry is the setting; `sorobaninfo` reports:', '']
    lines += [f'- {d["setting"]}.{d["field"]}: entry {cell(d["node_ledger_entry"])}, sorobaninfo {cell(d["node_sorobaninfo"])}'
              for d in comparison['result']['sorobaninfo_disagrees_with_entry']]
    lines += ['', 'Not established here: `sorobaninfo`\'s `fee_write_1kb` looks like a write rate derived from the live state size rather '
              'than the `fee_write1_kb` setting, and its `bucket_list_size_snapshot_period` repeats the sample size. Neither is a limit.']
lines += ['', 'Rent fees on the node are not mainnet\'s: its live Soroban state is a few tens of KB against about 1.5 GB on mainnet, and the '
          'target size differs. Instructions, memory, entries, bytes and the non-rent fee rates are unaffected.', '',
          'That transactions apply and that receipts carry `core_metrics` is shown in [node-check.json](node-check.json).']
(OUT / 'limits-comparison.md').write_text('\n'.join(lines) + '\n')
print('per-tx equal', comparison['result']['per_transaction_all_equal'], 'per-ledger', comparison['result']['per_ledger_all_equal'],
      'cost params', comparison['result']['cost_params_all_equal'], 'unexpected', len(unexpected), 'by design', len(by_design), flush=True)

# Transactions apply, and receipts carry `core_metrics`: one asset-contract deploy, one transfer by a second account.
check = {'captured_at': captured, 'node': n.info['name']}
deployed = n.run(['contract', 'asset', 'deploy', '--asset', f'CHK:{n.root}', '--source', 'local-root', '--network', 'local'])
assert deployed.returncode == 0, deployed.stderr
asset = deployed.stdout.strip().splitlines()[-1]
deploy_hash = re.findall(r'Signing transaction:\s*([0-9a-f]{64})', deployed.stderr)[-1]
second = n.new_identity('check-second')
n.command(['tx', 'new', 'change-trust', '--source', 'check-second', '--line', f'CHK:{n.root}', '--network', 'local'])
n.invoke(asset, 'mint', to=second, amount=10**9)
sent = n.send(asset, 'transfer', _source='check-second', from_=second, to=n.root, amount=12345)
assert sent['returncode'] == 0, sent['stderr']
for label, tx_hash in (('asset_deploy', deploy_hash), ('transfer_as_second_account', sent['hash'])):
    r = n.receipt(tx_hash)
    assert r['status'] == 'SUCCESS' and r['core_metrics'].get('cpu_insn'), (label, r['status'], r['core_metrics'])
    r['diagnostic_event_count'] = len(r['raw']['json'].get('diagnosticEventsJson', []))
    check[label] = r
built = n.build_only(asset, 'transfer', _source='check-second', from_=second, to=n.root, amount=1)
check['simulation'] = {'json': n.simulate(built), 'base64': n.simulate(built, xdr_format=None)}
check['simulation_has_cost'] = {k: 'cost' in v for k, v in check['simulation'].items()}
check['simulation_events_have_core_metrics'] = any(
    e['event']['body']['v0']['topics'][:1] == [{'symbol': 'core_metrics'}] for e in check['simulation']['json'].get('eventsJson', []))
(OUT / 'node-check.json').write_text(json.dumps(check, indent=1) + '\n')
print('deploy', check['asset_deploy']['core_metrics']['cpu_insn'], 'transfer mem', check['transfer_as_second_account']['core_metrics']['mem_byte'],
      'simulation cost', check['simulation_has_cost'], 'simulation core_metrics', check['simulation_events_have_core_metrics'], flush=True)
