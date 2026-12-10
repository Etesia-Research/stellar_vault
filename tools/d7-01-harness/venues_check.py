#!/usr/bin/env python3
"""Check of venues.py on a fresh node: SAC assets, the three venues, the pinned aggregator v3, the Aquarius
identifier, and six `swap_exact_in` (1,000 USDC -> XLM and 8,000 XLM -> USDC over one Aqua, Sushi and Comet hop) from a
plain funded identity, each footprint compared with the mainnet footprint of the same hop type.

usage: venues_check.py <node name>      (node started with node.py start <name> --offset N, nothing deployed on it)
Writes venues-check.json in the evidence folder (OUT).
"""
import base64
from collections import Counter
from fractions import Fraction
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from common import Node
import venues

OUT = Path('/home/dev/workspace/doc/t3-sessions/handoff-07/d7-05-harness/venues-check.json')
MAINNET = Path('/home/dev/workspace/.worktrees/doc-t3-02/doc/evidence/d7-19-mainnet-fact-sheet-2026-12-09/03-aggregator-venues.json')
AGGREGATOR = venues.PINNED / 'soroswap_aggregator_v3_72138d72.wasm'
KEY_CONTRACT = venues.HERE / 'stubs/aqua-pool-key'
TOOLING = Path('/home/dev/workspace/etesia-vault/.tooling')
PRICES = {'XLM': '0.125', 'AQUA': '0.0002'}
PROTOCOL_BPS = 10
TRADE_USDC = 1000
MAINNET_RUN = {'Aqua': 'aqua_xlm_usdc', 'Sushi': 'sushi_xlm_usdc', 'Comet': 'comet_usdc_blnd'}
# Mainnet addresses of the five simulations, by role. The simulation user is the Blend pool (it held USDC); its code
# a41fc53d… is in every mainnet footprint and is not part of a hop.
MAINNET_ROLES = {
    'CARVQXFP4JF5ELLXUMQ6DALR346YVGBMQOHB4ENA7SSVXAYABXLBDDC4': 'aggregator',
    'CBQDHNBFBZYE4MKPWBSJOPIYLW4SFSXAXUTSXJN76GNKYVYPCKWC6QUK': 'aqua_router',
    'CA6PUJLBYKZKUEKLZJMKBZLEKP2OTHANDEOWSFF44FTSYLKQPIICCJBE': 'pool',
    'CCR2CH4GQVCZHG7CHFVMNANCK45CU5DVKXZIIITDZQAU3CEJZ7RQH2MQ': 'pool',
    'CASYAKK3SHDN6S2E6IUOBVRXT3KKPVQCVQO4GNBDTVE6XZQQMW4UMIHE': 'pool',
    'CD3KRKGDRVWPXVB3VXLUMQKMX6XZ6Q2H334IVZD4XXNAMKSRVQL5GLYF': 'sushi_factory',
    'CCW67TSZV3SSS2HXMBQ5JFGCKJNXKZM7UQUWUZPUTHXSTZLEO7SJMI75': 'USDC',
    'CAS3J7GYLGXMF6TDJBBYYSE3HQ6BBSMLNUQ34T6TZMYMW2EVH34XOWMA': 'XLM',
    'CD25MNVTZDL4Y3XBCPCJXGXATV5WUHHOWMYFF4YBEGU5FCPGMYTVG5JY': 'BLND (Comet run: in place of XLM)',
    'CBAKAZUEJBAFA2DCGBRS2WKJT3FNIMJBHTFL76AY7XMAVEINQNNIQWAO': 'user',
    'CCIGFRCEKN33YOGN37URMPPCWLJ43U2BXNHCLKH7LKUXJJAUTJMFVASK': 'treasury',
}
SIM_USER_CODE = 'a41fc53d6753b6c04eb15b021c55052366a4c8e0e21bc72700f461264ec1350e'


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def toolchain_env():
    env = {k: v for k, v in os.environ.items() if not k.startswith(('STELLAR_', 'SOROBAN_'))}
    env.update(RUSTUP_HOME=str(TOOLING / 'rustup'), CARGO_HOME=str(TOOLING / 'cargo'), CARGO_NET_OFFLINE='true', RUSTUP_TOOLCHAIN='1.99.1',
               PATH=f'{TOOLING}/bin:{TOOLING}/cargo/bin:' + env['PATH'])
    return env


def build_key_contract(work):
    """The ten-line test contract that hashes (tokens, pool_index).to_xdr(&env), built offline."""
    built = subprocess.run(['stellar', 'contract', 'build', '--manifest-path', str(KEY_CONTRACT / 'Cargo.toml'), '--out-dir', str(work),
                            '--config-dir', str(work / 'cli')], capture_output=True, text=True, cwd='/',
                           env={**toolchain_env(), 'CARGO_TARGET_DIR': str(work / 'target')})
    assert built.returncode == 0, built.stderr[-3000:]
    return work / 'aqua_pool_key.wasm'


def manual_key(tokens, pool_index):
    """The same XDR written by hand: SCV_VEC(16), present, n, [SCV_ADDRESS(18), SC_ADDRESS_TYPE_CONTRACT(1), id],
    SCV_BYTES(13), 32, index."""
    u32 = lambda v: v.to_bytes(4, 'big')
    out = u32(16) + u32(1) + u32(2) + u32(16) + u32(1) + u32(len(tokens))
    for t in tokens:
        out += u32(18) + u32(1) + base64.b32decode(t)[1:33]
    out += u32(13) + u32(32) + bytes.fromhex(pool_index)
    return hashlib.sha256(out).hexdigest()


def scval_native(v):
    """ScVal JSON (RPC xdrFormat json) to the plain form the mainnet evidence uses for keys."""
    if isinstance(v, str):
        return v
    (kind, x), = v.items()
    if kind == 'vec':
        return [scval_native(e) for e in x]
    if kind == 'map':
        return {json.dumps(scval_native(e['key'])): scval_native(e['val']) for e in x}
    return x


def entries_local(footprint, roles):
    out = []
    for side in ('read_only', 'read_write'):
        for e in footprint[side]:
            (kind, body), = e.items()
            if kind == 'contract_code':
                out.append((side, 'code', body['hash'], ''))
            elif kind == 'contract_data':
                key = body['key']
                head = 'instance' if key == 'ledger_key_contract_instance' else head_of(scval_native(key))
                out.append((side, 'data', roles.get(body['contract'], body['contract']), head + ' ' + body['durability']))
            elif kind == 'account':
                out.append((side, 'account', roles.get(body['account_id'], body['account_id']), ''))
            elif kind == 'trustline':
                out.append((side, 'trustline', roles.get(body['account_id'], body['account_id']), json.dumps(body['asset'])))
            else:
                out.append((side, kind, json.dumps(body), ''))
    return out


def entries_mainnet(footprint):
    out = []
    for side in ('read_only', 'read_write'):
        for e in footprint[side]:
            if e['type'] == 'contractCode':
                out.append((side, 'code', e['hash'], ''))
            elif e['type'] == 'contractData':
                head = 'instance' if e.get('instance') else head_of(json.loads(e['key']))
                out.append((side, 'data', MAINNET_ROLES.get(e['contract'], e['contract']), head + ' ' + e['durability']))
            else:
                out.append((side, e['type'], e.get('account', ''), ''))
    return out


def head_of(key):
    """Key shape without the variable parts: the variant name and role-free arguments ('Balance', 'nonce', ...)."""
    if isinstance(key, dict):
        return 'nonce' if 'nonce' in key or '"nonce"' in key else 'map'
    if isinstance(key, list):
        return str(key[0])
    return str(key)


def code_names(n_hash, names):
    return names.get(n_hash, n_hash)


def main(name):
    n = Node(name)
    record = {'label': 'Isolated local protocol-30 network; not Stellar Testnet or Mainnet', 'node': n.info['name'],
              'versions': n.info['versions'], 'prices_usdc': PRICES, 'depth_usdc_per_side': venues.DEPTH_USDC}
    subprocess.run(['sha256sum', '--quiet', '-c', 'SHA256SUMS'], cwd=venues.PINNED, check=True)
    r = n.root
    tokens = {s: venues.sac(n, s) for s in ('USDC', 'AQUA')}
    tokens['XLM'] = venues.sac(n, 'native')
    with tempfile.TemporaryDirectory() as work:
        key_wasm = build_key_contract(Path(work))
        key_wasm_sha = sha(key_wasm)
        key_contract = n.deploy(key_wasm)
    info = {'Aqua': venues.deploy_aquarius(n, tokens, PRICES), 'Sushi': venues.deploy_sushi(n, tokens, PRICES),
            'Comet': venues.deploy_comet(n, tokens, PRICES)}
    print('venues deployed', flush=True)
    # The key contract doubles as the aggregator's treasury: a contract address, as the mainnet treasury is, so the
    # protocol fee lands in a contract balance entry as on mainnet. Nothing calls it during a swap.
    aggregator = n.deploy(AGGREGATOR, admin=r, treasury=key_contract, protocol_bps=PROTOCOL_BPS, min_partner_bps=25,
                          soroswap_router=r, aqua_router=info['Aqua']['router'])
    record.update(tokens=tokens, venues=info, aggregator={'address': aggregator, 'code': sha(AGGREGATOR), 'config': n.invoke(aggregator, 'config'),
                                                          'note': 'soroswap_router is the root account (placeholder; no Soroswap hop runs here)'},
                  allow={k: venues.allow(k, v) for k, v in info.items()})

    # Aquarius identifier: the hash encodings agree; what get_pool takes.
    aqua = info['Aqua']
    ident = {'key_contract': {'address': key_contract, 'wasm_sha256': key_wasm_sha, 'source': str(KEY_CONTRACT)}, 'pools': {}}
    for k, p in aqua['pools'].items():
        cli = venues.aqua_key(p['tokens'], p['pool_index'])
        contract = n.invoke(key_contract, 'key', tokens=p['tokens'], pool_index=p['pool_index'])
        ident['pools'][k] = {'tokens': p['tokens'], 'pool_index': p['pool_index'], 'cli_xdr_encode': cli,
                             'contract_to_xdr': contract, 'manual_xdr': manual_key(p['tokens'], p['pool_index']),
                             'agree': cli == contract == manual_key(p['tokens'], p['pool_index'])}
        unsorted = list(reversed(p['tokens']))
        res = n.run(['contract', 'invoke', '--id', aqua['router'], '--source', 'local-root', '--network', 'local', '--',
                     'get_pool', '--tokens', json.dumps(unsorted), '--pool-index', p['pool_index']])
        ident['pools'][k]['get_pool_unsorted_tokens'] = {'returncode': res.returncode, 'stdout': res.stdout.strip(),
                                                         'error': next((l.strip() for l in res.stderr.splitlines() if 'Error(' in l), res.stderr[-300:])}
        ident['pools'][k]['get_pools'] = n.invoke(aqua['router'], 'get_pools', tokens=p['tokens'])
    xlm, aq = aqua['pools']['XLM/USDC'], aqua['pools']['AQUA/USDC']
    # A second XLM/USDC pool at 30 bps: same index as AQUA/USDC's under another token set.
    idx, addr = n.invoke(aqua['router'], 'init_standard_pool', user=r, tokens=xlm['tokens'], fee_fraction=30)
    ident['same_index_other_token_set'] = {'xlm_usdc_30bps_index': idx, 'xlm_usdc_30bps_pool': addr, 'aqua_usdc_30bps_index': aq['pool_index'],
                                           'equal_index': idx == aq['pool_index'], 'different_pool': addr != aq['address'],
                                           'get_pools_xlm_usdc_after': n.invoke(aqua['router'], 'get_pools', tokens=xlm['tokens'])}
    ident['xlm_usdc_10bps_index_equals_mainnet'] = xlm['pool_index'] == 'b2e02fcfca6c96f8ad5cbd84e7784a777b36d9c96a2459402c4f458462aab7f0'
    record['aqua_identifier'] = ident
    print('aqua identifier', json.dumps({k: v['agree'] for k, v in ident['pools'].items()}), flush=True)

    # Six swaps from a plain funded identity.
    trader = n.new_identity('venues-trader')
    n.command(['tx', 'new', 'change-trust', '--source', 'venues-trader', '--line', f'USDC:{r}', '--network', 'local'])
    n.invoke(tokens['USDC'], 'transfer', from_=r, to=trader, amount=10 * TRADE_USDC * venues.UNIT)
    mainnet = json.loads(MAINNET.read_text())['simulations']['runs']
    names = {sha(AGGREGATOR): 'aggregator_v3_72138d72'} | {h: k for k, h in
             {**aqua['code'], **info['Sushi']['code'], **info['Comet']['code']}.items()}
    swaps = []
    for kind in ('Aqua', 'Sushi', 'Comet'):
        v = info[kind]
        pool = v['pools']['XLM/USDC']
        roles = {aggregator: 'aggregator', pool['address']: 'pool', tokens['USDC']: 'USDC', tokens['XLM']: 'XLM', trader: 'user',
                 key_contract: 'treasury', v.get('router'): 'aqua_router', v.get('factory'): 'sushi_factory'}
        for token_in, token_out in (('USDC', 'XLM'), ('XLM', 'USDC')):
            amount_in = venues.raw_amount(token_in, TRADE_USDC, PRICES)
            net = amount_in - amount_in * PROTOCOL_BPS // 10_000
            route = [{'amount_in': str(net), 'hops': [venues.hop(kind, v, token_in, token_out)]}]
            args = dict(user=trader, token_in=tokens[token_in], amount_in=str(amount_in), token_out=tokens[token_out], min_out=1, routes=route)
            # LEEWAY extra instructions declared, retried on ResourceLimitExceeded (venues.send_leeway); core_metrics are the applied use.
            sent = venues.send_leeway(n, aggregator, 'swap_exact_in', _source='venues-trader', **args)
            assert sent['returncode'] == 0 and sent['hash'], sent['stderr'][-2000:]
            receipt = n.receipt(sent['hash'])
            raw = receipt.pop('raw')
            out = int(json.loads(sent['stdout']))
            expected = Fraction(amount_in) * venues.price_of(token_in, PRICES) / venues.price_of(token_out, PRICES)
            after_fees = expected * (1 - Fraction(PROTOCOL_BPS, 10_000)) * (1 - Fraction(pool['fee_bps'], 10_000))
            footprint = raw['json']['envelopeJson']['tx']['tx']['ext']['v1']['resources']['footprint']
            local = entries_local(footprint, roles)
            mn_run = mainnet[MAINNET_RUN[kind]]
            mn = entries_mainnet(mn_run['footprint'])
            local_codes = sorted({e[2] for e in local if e[1] == 'code'})
            mn_codes = sorted({e[2] for e in mn if e[1] == 'code'})
            shape = lambda es: Counter(f'{s} {k} {who} {what}'.strip() for s, k, who, what in es if k != 'code')
            ls, ms = shape(local), shape(mn)
            swaps.append({
                'hop_type': kind, 'direction': f'{token_in}->{token_out}', 'args': args, 'amount_out': str(out),
                'expected_at_price': str(int(expected)), 'shortfall_bps': float((1 - out / expected) * 10_000),
                'fees_bps': {'aggregator': PROTOCOL_BPS, 'pool': pool['fee_bps']},
                'price_impact_bps': float((1 - out / after_fees) * 10_000),
                'receipt': receipt, 'instruction_leeway_declared': venues.LEEWAY, 'attempts': sent['attempts'],
                'footprint_entries': {'read_only': len(footprint['read_only']), 'read_write': len(footprint['read_write']),
                                      'mainnet_read_only': len(mn_run['footprint']['read_only']), 'mainnet_read_write': len(mn_run['footprint']['read_write'])},
                'code_hashes': {'local': {h: code_names(h, names) for h in local_codes},
                                'mainnet': {h: code_names(h, names) if h != SIM_USER_CODE else 'blend_pool (mainnet simulation user, not a hop)' for h in mn_codes},
                                'only_local': [h for h in local_codes if h not in mn_codes],
                                'only_mainnet': [h for h in mn_codes if h not in local_codes and h != SIM_USER_CODE],
                                'same_hop_code': not [h for h in local_codes if h not in mn_codes] and not [h for h in mn_codes if h not in local_codes and h != SIM_USER_CODE]},
                'entry_shapes': {'only_local': dict(ls - ms), 'only_mainnet': dict(ms - ls), 'common': dict(ls & ms)},
                'calls': {'local': receipt['calls'], 'mainnet': dict(Counter(c['fn'] for c in mn_run['calls']))},
                'mainnet_reference': {'run': MAINNET_RUN[kind], 'direction': f"{mn_run['args_native']['token_in']}->{mn_run['args_native']['token_out']}",
                                      'resources': mn_run['resources']},
            })
            print(kind, token_in, '->', token_out, receipt['status'], receipt['core_metrics'].get('cpu_insn'), flush=True)
    record['swaps'] = swaps
    record['wasm'] = {'pinned': {p.name: sha(p) for p in (AGGREGATOR, *venues.CODE.values())},
                      'key_contract': key_wasm_sha}
    OUT.write_text(json.dumps(record, indent=1) + '\n')
    print('wrote', OUT)


if __name__ == '__main__':
    main(sys.argv[1])
