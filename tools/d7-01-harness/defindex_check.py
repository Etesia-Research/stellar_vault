#!/usr/bin/env python3
"""D7-01 harness: stand-alone proof of the DeFindex wiring on a fresh node.

usage: defindex_check.py <node name>        # node started with node.py start <name> --offset N

SAC USDC and XLM; the Etesia vault (built prototype) with USDC as its only asset, `pool: null`, `borrowing: false`
(USDC needs no mark: no provider, no feed); the DeFindex stack (defindex.deploy_defindex). Then, in order:
deposit with `invest` true (first deposit: stays idle, nothing invested yet); deposit with `invest` false; rebalance
Invest of the idle amount; deposit with `invest` true (now invested); withdraw of part of the user's shares; rebalance
Unwind of part; rescue. Writes defindex-check.json in the evidence folder: each call's arguments, its receipt
(status, core_metrics, calls by function and by contract), and the state reads before and after.
"""
import base64
from datetime import UTC, datetime
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from common import Node, ROOT  # noqa: E402
import defindex  # noqa: E402

BUILD = HERE.parents[1] / 'target/d7-05'
OUT = Path('/home/dev/workspace/doc/t3-sessions/handoff-07/d7-05-harness/defindex-check.json')
S = 10**7


def raw_id(address):
    """Contract strkey -> the 32 bytes' hex, as fn_call topics carry it."""
    return base64.b32decode(address)[1:33].hex()


def calls_by_contract(receipt, names):
    """fn_call diagnostic events counted by (contract name, function)."""
    count = {}
    for event in receipt['raw']['json'].get('diagnosticEventsJson', []):
        topics = event['event']['body']['v0']['topics']
        if topics[:1] == [{'symbol': 'fn_call'}]:
            key = names.get(topics[1].get('bytes'), topics[1].get('bytes')) + '.' + topics[2]['symbol']
            count[key] = count.get(key, 0) + 1
    return dict(sorted(count.items()))


def main(name):
    n = Node(name)
    record = {'node': {k: n.info[k] for k in ('name', 'rpc_url', 'passphrase', 'versions', 'settings', 'label')},
              'started_at': datetime.now(UTC).isoformat(timespec='seconds')}
    usdc = n.command(['contract', 'asset', 'deploy', '--asset', f'USDC:{n.root}', '--source', ROOT, '--network', 'local']).splitlines()[-1]
    xlm = n.command(['contract', 'asset', 'deploy', '--asset', 'native', '--source', ROOT, '--network', 'local']).splitlines()[-1]
    # Etesia vault: USDC only, so no price is ever read; oracle and router are never called (placeholders: the root).
    config = {'assets': [{'address': usdc, 'decimals': 7, 'kind': 'Settlement'}], 'usdc': usdc, 'oracle': n.root, 'router': n.root,
              'route_contracts': [], 'aqua_pools': [], 'pool': None, 'pool_assets': [], 'admin': n.root, 'executor': n.root,
              'guardian': n.root, 'fees': {'management_bps': 200, 'performance_bps': 2000, 'recipient': n.root},
              'borrowing': False, 'max_price_age': 900, 'max_slippage_bps': 100, 'max_leg_bps': 2000, 'max_turnover_bps': 10000,
              'max_loss_bps': 200, 'cooldown': 1, 'max_debt_bps': 3000, 'min_health_bps': 12500, 'max_health_bps': 20000}
    etesia = n.deploy(BUILD / 'etesia_vault.wasm', config=config, seed_from=n.root)
    roles = {k: 'dfx-' + k.replace('_', '-') for k in (*defindex.ROLE_IDS, 'defindex_receiver')}
    for identity in roles.values():
        n.new_identity(identity, xlm=1000)
    user = 'dfx-user'
    n.new_identity(user, xlm=1000)
    defindex.trust_usdc(n, usdc, user)
    n.invoke(usdc, 'transfer', from_=n.root, to=n.address(user), amount=10_000 * S)
    # The DeFindex vault never calls its Soroswap router on these paths (swap instructions only): a placeholder.
    d = defindex.deploy_defindex(n, usdc, etesia, BUILD / 'etesia_defindex_adapter.wasm', roles, soroswap_router=n.root)
    names = {raw_id(a): label for label, a in (('usdc', usdc), ('etesia_vault', etesia), ('adapter', d['adapter']),
                                                 ('defindex_vault', d['vault']), ('factory', d['factory']))}
    record.update(usdc=usdc, xlm=xlm, etesia_vault=etesia, etesia_config=config, defindex=d)

    steps = []

    def run(label, call, note=''):
        before = defindex.state(n, d, user)
        sent = n.send(call['contract'], call['method'], _source=call['source'], **call['args'])
        step = {'label': label, 'note': note, 'call': call, 'returncode': sent['returncode'], 'return': sent['stdout'],
                'state_before': before}
        if sent['returncode']:
            step['stderr'] = sent['stderr'][-4000:]
        if sent['hash']:
            r = n.receipt(sent['hash'])
            step['receipt'] = {k: v for k, v in r.items() if k != 'raw'}
            step['receipt']['calls_by_contract'] = calls_by_contract(r, names)
        step['state_after'] = defindex.state(n, d, user)
        steps.append(step)
        status = step.get('receipt', {}).get('status', 'NOT SENT')
        print(label, status, step.get('receipt', {}).get('core_metrics', {}).get('cpu_insn'), flush=True)
        return step

    run('deposit-invest-first', defindex.deposit(n, d, 100 * S, True, user),
        'first deposit, invest true: nothing invested yet, so it stays idle (generate_investment_allocations skips the asset)')
    run('deposit-idle', defindex.deposit(n, d, 50 * S, False, user))
    run('rebalance-invest', defindex.rebalance_invest(d, defindex.managed(n, d)['idle']), 'Invest of the whole idle amount')
    run('deposit-invest', defindex.deposit(n, d, 40 * S, True, user), 'invest true with an allocation in place: invested in the same transaction')
    run('withdraw', defindex.withdraw(n, d, user, shares=defindex.shares(n, d, user) // 2), 'half of the user shares; no idle USDC, paid by the adapter')
    run('rebalance-unwind', defindex.rebalance_unwind(d, 30 * S), 'Unwind of 30 USDC')
    run('rescue', defindex.rescue(d))
    record['steps'] = steps
    record['finished_at'] = datetime.now(UTC).isoformat(timespec='seconds')
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(record, indent=1) + '\n')
    print('wrote', OUT)


if __name__ == '__main__':
    main(sys.argv[1])
