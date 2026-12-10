#!/usr/bin/env python3
"""Isolated local protocol-30 Stellar network (Core, history server, RPC) for the D7-01 harness.

usage: node.py start <name> [--offset N] [--settings <file>]
       node.py stop <name>
       node.py status <name>

Data, logs, PIDs, node.json and the node's own Stellar CLI config live in
/home/dev/workspace/etesia-vault/.tooling/harness-node-<name>/. Every port is the Tranche 2 port plus N
(N a multiple of 10 in 0-190, 400-590, 800-990, ...; see start); start refuses a port that is in use. Only the public standalone root key is used; no other CLI config
is read. Started from scripts/local-node.py (Tranche 2); nothing is imported from scripts/.
"""
import argparse
import base64
import binascii
import hashlib
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import time
import urllib.parse
import urllib.request

HERE = Path(__file__).resolve().parent
VAULT = HERE.parents[1]  # the vault worktree
TOOLING = Path('/home/dev/workspace/etesia-vault/.tooling')
CORE = str(TOOLING / 'stellar/usr/bin/stellar-core')
RPC = str(TOOLING / 'stellar/usr/bin/stellar-rpc')
CLI = str(TOOLING / 'bin/stellar')
LIBS = str(TOOLING / 'stellar/usr/lib/x86_64-linux-gnu')
PASSPHRASE = 'Standalone Network ; September 2026'
# Tranche 2 ports. core_query is captive core's query server (getLedgerEntries), opened by RPC's captive
# core; the RPC admin endpoint stays disabled (its default); the validator opens no query port.
PORTS = {'core_peer': 11625, 'core_http': 11626, 'captive_peer': 11825, 'captive_http': 11826,
         'captive_query': 11628, 'rpc': 8003, 'history': 1570}
PROCESSES = ('core', 'history', 'rpc')


def folder(name):
    assert name and all(c.isalnum() or c in '-_' for c in name), 'Node names use letters, digits, - and _'
    return TOOLING / f'harness-node-{name}'


def environment(data):
    """The environment of every child: pinned libraries, no inherited Stellar settings, every config home in the node folder."""
    env = {k: v for k, v in os.environ.items() if not k.startswith(('STELLAR_', 'SOROBAN_', 'XDG_'))}
    env.update(LD_LIBRARY_PATH=LIBS, STELLAR_CONFIG_HOME=str(data / 'stellar-config'), XDG_CONFIG_HOME=str(data / 'xdg/config'),
               XDG_DATA_HOME=str(data / 'xdg/data'), XDG_CACHE_HOME=str(data / 'xdg/cache'))
    return env


def cli(data, args, **kwargs):
    result = subprocess.run([CLI, '--config-dir', str(data / 'stellar-config'), *args], text=True, capture_output=True,
                            env=environment(data), cwd='/', **kwargs)  # from /: the CLI looks for a .stellar folder in every parent of its cwd
    if result.returncode:
        raise RuntimeError('stellar ' + ' '.join(args[:4]) + '\n' + result.stderr)
    return result.stdout.strip()


def run(data, args, **kwargs):
    return subprocess.run(args, text=True, capture_output=True, check=True, env=environment(data), cwd=data, **kwargs).stdout.strip()


def http(port, path, **params):
    url = f'http://127.0.0.1:{port}/{path}' + ('?' + urllib.parse.urlencode(params) if params else '')
    return urllib.request.urlopen(url, timeout=5).read().decode()


def rpc_call(port, method, **params):
    request = urllib.request.Request(f'http://127.0.0.1:{port}', headers={'Content-Type': 'application/json'},
                                     data=json.dumps({'jsonrpc': '2.0', 'id': 1, 'method': method, 'params': params}).encode())
    return json.load(urllib.request.urlopen(request, timeout=10))['result']


def core_version(data):
    """`stellar-core version`: its first lines and the last (protocol-30) soroban-env-host it embeds."""
    lines = run(data, [CORE, 'version']).splitlines()
    last = max(i for i, line in enumerate(lines) if line.strip().startswith('host['))
    return lines[:3] + [line.strip() for line in lines[last:]]


def alive(data, pid):
    """True if `pid` runs and its command line names this node's folder (a reused PID is not ours)."""
    try:
        return str(data) + '/' in Path(f'/proc/{pid}/cmdline').read_bytes().decode(errors='replace')
    except OSError:
        return False


def port_free(port):
    for host in ('127.0.0.1', '0.0.0.0'):
        with socket.socket() as s:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)  # a TIME_WAIT connection does not block a restart
            try:
                s.bind((host, port))
            except OSError:
                return False
    return True


def start(name, offset, settings):
    data = folder(name)
    if (data / 'core.db').exists():
        raise SystemExit(f'{data} already has a ledger; choose another name or stop and delete it. Ledgers are never reset.')
    # Captive ports are the validator's plus 200, so two offsets 200 apart would collide once both nodes run; a free-port
    # check cannot see that while both are still starting. Multiples of 10 in 0-190, 400-590, 800-990, ... never collide.
    if offset < 0 or offset % 10 or offset % 400 >= 200:
        raise SystemExit('--offset must be a multiple of 10 in 0-190, 400-590, 800-990, 1200-1390, ...')
    settings = Path(settings).resolve()
    port = {k: v + offset for k, v in PORTS.items()}
    busy = [f'{k} {p}' for k, p in port.items() if not port_free(p)]
    if busy:
        raise SystemExit('Ports in use (choose another --offset): ' + ', '.join(busy))
    data.mkdir(parents=True, exist_ok=True)
    (data / 'history').mkdir()
    config = data / 'stellar-config'
    pids = {}

    def spawn(args, label):
        with (data / (label + '.log')).open('w') as stream:
            # Own session, so stop can signal the whole group (RPC's captive core included) after this script exits.
            process = subprocess.Popen(args, stdout=stream, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                                       env=environment(data), cwd=data, start_new_session=True)
        pids[label] = process.pid
        (data / 'pids.json').write_text(json.dumps(pids, indent=1) + '\n')
        return process

    def wait_for(check, timeout=180):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            for label, pid in pids.items():
                if not alive(data, pid):
                    raise RuntimeError(f'{label} stopped; see the logs in {data}')
            try:
                if check():
                    return
            except (OSError, ValueError, KeyError):
                pass
            time.sleep(1)
        raise TimeoutError(f'Node not ready; see the logs in {data}')

    def info():
        return json.loads(http(port['core_http'], 'info'))['info']

    def soroban_info():
        return json.loads(http(port['core_http'], 'sorobaninfo'))

    (data / 'core.cfg').write_text(f'''HTTP_PORT={port['core_http']}
PUBLIC_HTTP_PORT=false
PEER_PORT={port['core_peer']}
NETWORK_PASSPHRASE="{PASSPHRASE}"
# Public standalone validator seed; never use on a funded external network.
NODE_SEED="SDQVDISRYN2JXBS7ICL7QJAEKB3HWBJFP2QECXG7GZICAHBK4UNJCWK2 self"
NODE_IS_VALIDATOR=true
DATABASE="sqlite3://{data}/core.db"
BUCKET_DIR_PATH="{data}/buckets"
LOG_FILE_PATH="{data}/core-internal.log"
ARTIFICIALLY_ACCELERATE_TIME_FOR_TESTING=true
# Milliseconds in core 30: one-second ledgers.
ARTIFICIALLY_SET_CLOSE_TIME_FOR_TESTING=1000
FAILURE_SAFETY=0
UNSAFE_QUORUM=true
[QUORUM_SET]
THRESHOLD_PERCENT=100
VALIDATORS=["$self"]
[HISTORY.local]
get="cp {data}/history/{{0}} {{1}}"
put="cp {{0}} {data}/history/{{1}}"
mkdir="mkdir -p {data}/history/{{0}}"
''')
    (data / 'captive.cfg').write_text(f'''NETWORK_PASSPHRASE="{PASSPHRASE}"
HTTP_PORT={port['captive_http']}
PUBLIC_HTTP_PORT=false
PEER_PORT={port['captive_peer']}
DATABASE="sqlite3://{data}/captive.db"
ARTIFICIALLY_ACCELERATE_TIME_FOR_TESTING=true
ENABLE_SOROBAN_DIAGNOSTIC_EVENTS=true
ENABLE_DIAGNOSTICS_FOR_TX_SUBMISSION=true
UNSAFE_QUORUM=true
FAILURE_SAFETY=0
[[VALIDATORS]]
NAME="local_core"
HOME_DOMAIN="core.local"
PUBLIC_KEY="GCTI6HMWRH2QGMFKWVU5M5ZSOTKL7P7JAHZDMJJBKDHGWTEC4CJ7O3DU"
ADDRESS="127.0.0.1:{port['core_peer']}"
QUALITY="MEDIUM"
HISTORY="curl -sf http://127.0.0.1:{port['history']}/{{0}} -o {{1}}"
''')
    (data / 'rpc.cfg').write_text(f'''ENDPOINT="127.0.0.1:{port['rpc']}"
NETWORK_PASSPHRASE="{PASSPHRASE}"
STELLAR_CORE_URL="http://127.0.0.1:{port['captive_http']}"
CAPTIVE_CORE_CONFIG_PATH="{data}/captive.cfg"
CAPTIVE_CORE_STORAGE_PATH="{data}/captive"
STELLAR_CORE_BINARY_PATH="{CORE}"
HISTORY_ARCHIVE_URLS=["http://127.0.0.1:{port['history']}"]
DB_PATH="{data}/rpc.sqlite"
STELLAR_CAPTIVE_CORE_HTTP_PORT={port['captive_http']}
STELLAR_CAPTIVE_CORE_HTTP_QUERY_PORT={port['captive_query']}
CHECKPOINT_FREQUENCY=8
''')
    # Standalone genesis account: its seed is SHA-256(network passphrase).
    raw = bytes([144]) + hashlib.sha256(PASSPHRASE.encode()).digest()
    seed = base64.b32encode(raw + binascii.crc_hqx(raw, 0).to_bytes(2, 'little')).decode()
    identity = config / 'identity/local-root.toml'
    identity.parent.mkdir(parents=True)
    identity.write_text('secret_key = ' + json.dumps(seed) + '\n')
    identity.chmod(0o600)
    root = cli(data, ['keys', 'address', 'local-root'])
    cli(data, ['network', 'add', 'local', '--rpc-url', f'http://127.0.0.1:{port["rpc"]}', '--network-passphrase', PASSPHRASE])
    for step in ('new-db', 'new-hist', 'force-scp'):
        run(data, [CORE, step, *(['local'] if step == 'new-hist' else []), '--conf', str(data / 'core.cfg')])
    try:
        spawn([CORE, 'run', '--conf', str(data / 'core.cfg')], 'core')
        wait_for(lambda: info()['ledger']['num'] > 2)
        http(port['core_http'], 'upgrades', mode='set', upgradetime='1970-01-01T00:00:00Z', protocolversion=30)
        wait_for(lambda: info()['ledger']['version'] == 30)
        # As quickstart does: a small upgrade first raises the genesis limits that the full profile's upload
        # transaction exceeds. The first run uses root sequence numbers 1-4.
        profile = {k: v for e in json.loads(settings.read_text())['updated_entry'] for k, v in e.items()}
        for path, sequence in ((VAULT / 'fixtures/local-network-enable-upgrades.json', '0'), (settings, '4')):
            encoded = cli(data, ['xdr', 'encode', '--type', 'ConfigUpgradeSet', str(path)])
            upgrades = run(data, [CORE, 'get-settings-upgrade-txs', root, sequence, PASSPHRASE, '--xdr', encoded, '--signtxs'],
                           input=seed + '\n').splitlines()
            # Optional restore, install, deploy and upload transactions, each followed by its hash, then the key.
            assert len(upgrades) in (7, 9), 'Unexpected core upgrade output'
            for envelope in upgrades[:-1:2]:
                result = json.loads(http(port['core_http'], 'tx', blob=envelope))
                assert result['status'] == 'PENDING', result
                ledger = info()['ledger']['num']
                wait_for(lambda: info()['ledger']['num'] >= ledger + 2)
            http(port['core_http'], 'upgrades', mode='set', upgradetime='1970-01-01T00:00:00Z', configupgradesetkey=upgrades[-1])
            if path == settings:
                wait_for(lambda: soroban_info()['tx']['max_instructions'] == int(profile['contract_compute_v0']['tx_max_instructions'])
                         and soroban_info()['tx']['memory_limit'] == int(profile['contract_compute_v0']['tx_memory_limit'])
                         and soroban_info()['tx']['max_contract_events_size_bytes'] == int(profile['contract_events_v0']['tx_max_contract_events_size_bytes']))
            else:  # local-network-enable-upgrades.json sets 100 read entries
                wait_for(lambda: soroban_info()['tx']['max_read_ledger_entries'] == 100)
        limits = soroban_info()
        spawn([sys.executable, '-m', 'http.server', str(port['history']), '--bind', '127.0.0.1', '--directory', str(data / 'history')], 'history')
        spawn([RPC, '--config-path', str(data / 'rpc.cfg')], 'rpc')
        wait_for(lambda: rpc_call(port['rpc'], 'getHealth')['status'] == 'healthy')
    except BaseException:
        stop(name)
        raise
    node = {'name': name, 'offset': offset, 'data': str(data), 'ports': port,
            'rpc_url': f'http://127.0.0.1:{port["rpc"]}', 'core_http_url': f'http://127.0.0.1:{port["core_http"]}',
            'passphrase': PASSPHRASE, 'network': 'local', 'config_dir': str(config), 'root_identity': 'local-root', 'root_account': root,
            'versions': {'stellar_core': core_version(data), 'stellar_rpc': run(data, [RPC, 'version']).splitlines(),
                         'stellar_cli': cli(data, ['--version']).splitlines(), 'rpc_getVersionInfo': rpc_call(port['rpc'], 'getVersionInfo')},
            'settings': {'file': str(settings), 'sha256': hashlib.sha256(settings.read_bytes()).hexdigest()},
            'sorobaninfo': limits, 'pids': pids, 'started_at': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()),
            'label': 'Isolated local protocol-30 network; not Stellar Testnet or Mainnet'}
    (data / 'node.json').write_text(json.dumps(node, indent=1) + '\n')
    print(f'{name}: RPC {node["rpc_url"]}, core {node["core_http_url"]}, data {data}', flush=True)


def stop(name):
    data = folder(name)
    pids = json.loads((data / 'pids.json').read_text()) if (data / 'pids.json').exists() else {}
    running = [(label, pid) for label, pid in reversed(list(pids.items())) if alive(data, pid)]
    for label, pid in running:  # RPC first (it stops its captive core), then history, then the validator
        try:
            os.killpg(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        deadline = time.monotonic() + 30
        while alive(data, pid) and time.monotonic() < deadline:
            time.sleep(0.5)
        if alive(data, pid):
            os.killpg(pid, signal.SIGKILL)
    # A captive core left behind by a killed RPC: a stellar-core whose command line names this folder.
    for proc in Path('/proc').iterdir():
        try:
            line = (proc / 'cmdline').read_bytes().decode(errors='replace') if proc.name.isdigit() else ''
        except OSError:
            continue
        if 'stellar-core' in line.split('\0')[0] and str(data) + '/' in line:
            os.kill(int(proc.name), signal.SIGKILL)
    print(f'{name}: stopped {", ".join(label for label, _ in running) or "nothing (none running)"}', flush=True)


def status(name):
    data = folder(name)
    node = json.loads((data / 'node.json').read_text()) if (data / 'node.json').exists() else {}
    pids = json.loads((data / 'pids.json').read_text()) if (data / 'pids.json').exists() else {}
    out = {'name': name, 'data': str(data), 'exists': data.exists(), 'processes': {k: alive(data, p) for k, p in pids.items()}}
    if node:
        out['rpc_url'] = node['rpc_url']
        try:
            out['health'] = rpc_call(node['ports']['rpc'], 'getHealth')
        except OSError as error:
            out['health'] = str(error)
    print(json.dumps(out, indent=1))
    return out


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    parser.add_argument('action', choices=('start', 'stop', 'status'))
    parser.add_argument('name')
    parser.add_argument('--offset', type=int, default=0)
    parser.add_argument('--settings', default=str(VAULT / 'fixtures/local-network-settings.json'))
    a = parser.parse_args()
    if a.action == 'start':
        start(a.name, a.offset, a.settings)
    elif a.action == 'stop':
        stop(a.name)
    else:
        status(a.name)
