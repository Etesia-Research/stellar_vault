#!/usr/bin/env python3
"""D7-01 harness: the scenario runner (prototype-design.md sections 4 and 5; profiles: handoff-07/design-stage-1.md section 3).

usage: measure.py <node> --profile release1|revision [--build FOLDER] [--rows ROW ...] [--label LABEL] [--exits | --dfx | --killswitch | --flatten] [--out FOLDER]

On a node with stack.json and venues.json (stack.py, stack_venues.py): deploys a fresh price provider and Etesia vault
from the build folder (default target/d7-05, each file checked against its SHA256SUMS). Profile `release1` (the release
code: target v1, Soroswap hops): the long state, two opens run as a hedge of the long XLM position, two closes.
Profile `revision` (the C1 scenario: target v2, four venues), with the adapter and a DeFindex vault: the long state,
opens the short, runs the withdraw and DeFindex rows, the release variants, then the closes. Every
transaction is a row: prices refreshed, state read, the build-only envelope simulated three times back to back (the
node's simulateTransaction, simmem default, simmem --lift), sent (from the node's simulation, or from the --lift
envelope when the node's simulation fails on budget), its receipt and the state after recorded. A row whose node
simulation fails on a contract error is a rule revert: written to rule-reverts.md and the run stops.
`--rows` names rows to stop after (the run goes in order). `--exits` (release1): after close-part-soroswap, with debt
open, the stage 2 exit rows (design-stage-2.md section 6) in place of close-last-soroswap. `--dfx` (release1): the same
place, with the adapter and a DeFindex vault deployed: the stage 2 DeFindex rows and `adapter-harvest`. `--killswitch`
(release1): after close-part-soroswap, the D7-10 rows (Run.killswitch_steps). `--flatten` (release1): a variant without
the XLM buy, so the debt opened is above spot XLM, and the full flatten with its buy-back (Run.flatten_steps).

Writes runs/<label>/<profile>/<nn>-<row>.json and run.json in the evidence folder (EVIDENCE), or in `--out`.
"""
import argparse
import base64
from fractions import Fraction
import hashlib
import importlib.util
import json
import math
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from common import CAPTIVE_404, Node, ROOT  # noqa: E402
import defindex  # noqa: E402
import stack as core  # noqa: E402
import venues  # noqa: E402

_spec = importlib.util.spec_from_file_location('simmem_check', HERE / 'simmem/check.py')
simmem_check = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(simmem_check)

VAULT = HERE.parents[1]
BUILD = 'target/d7-05'
SIMMEM = HERE / 'simmem/target/release/simmem'
EVIDENCE = Path('/home/dev/workspace/doc/t3-sessions/handoff-07/d7-05-harness')
WASM = 'etesia_vault.wasm'
# A profile fixes the vault's Config, the target format and the venues. release1: the release code's Config (no
# aqua_pools, no max_health_bps), target v1, Soroswap hops only, route_contracts the Soroswap pairs. revision: what
# the harness ran at C1 (target v2, the four venues, max_health_bps, the DeFindex rows).
PROFILES = ('release1', 'revision')
S = 10**7
PRICE = {'USDC': Fraction(1), 'XLM': Fraction(1, 8), 'AQUA': Fraction(2, 10_000), 'USTRY': Fraction(105, 100)}
PROTOCOL_BPS = 10
KINDS = {'USDC': 'Settlement', 'XLM': 'Xlm', 'AQUA': 'Risk', 'USTRY': 'Reserve'}
LONG = {'USDC': 5750, 'XLM': 250, 'AQUA': 1000, 'USTRY': 3000}
SHORT = {'USDC': 6750, 'XLM': -750, 'AQUA': 1000, 'USTRY': 3000}
YIELD_BPS = 1000
# Target v1 (release1): unsigned weights, XLM 250-4,000, and usdc - 250 == (reserve + usdc - 250) * yield_bps / 10,000
# (execution.rs:127), so the USDC weight is at most 1,200 and the vault's USDC stays above it. LONG1 is the target of
# the buys (AQUA 1,000, USTRY 3,000, XLM 500 bps of equity, as C1 with twice its XLM) and of the closes; HEDGE lowers
# XLM to 250, below the vault's net XLM, so an open lowers net XLM toward its target.
LONG1 = {'USDC': 1075, 'XLM': 500, 'AQUA': 1000, 'USTRY': 7425}
HEDGE = {'USDC': 1100, 'XLM': 250, 'AQUA': 1000, 'USTRY': 7650}
for _w in (LONG1, HEDGE):
    assert sum(_w.values()) == 10_000 and _w['USDC'] - 250 == (_w['USTRY'] + _w['USDC'] - 250) * YIELD_BPS // 10_000
SLICE_BPS = 50          # debt of one open, bps of equity; collateral twice its value (health 14,250)
DEPOSIT = 100_000 * S
DFX_USER_USDC = 10_000 * S
# Split routes: the mainnet quote's XLM route from 2,500 USDC (Aquarius 60%, Sushi 40%), and four venues at 25% each.
SPLITS = {'split-aqua-sushi': [('aqua', Fraction(3, 5)), ('sushi', Fraction(2, 5))],
          'split-four': [('aqua', Fraction(1, 4)), ('sushi', Fraction(1, 4)), ('soroswap', Fraction(1, 4)), ('comet', Fraction(1, 4))]}
VAULT_ERRORS = {1: 'Invalid', 2: 'Overflow', 3: 'Unauthorized', 4: 'InsufficientBalance', 5: 'Expired', 6: 'Paused', 7: 'Pricing',
                8: 'Insolvent', 9: 'Liquidity', 10: 'ExternalClaim', 11: 'CatchUp', 12: 'Reentrant', 13: 'SeedLocked', 14: 'Slippage',
                15: 'Target', 16: 'Replay', 17: 'Limit', 18: 'Timelock', 19: 'BorrowingDisabled', 20: 'Rewards'}  # contracts/vault/src/types.rs
CONFIG = {'max_price_age': 900, 'max_slippage_bps': 100, 'max_leg_bps': 2000, 'max_turnover_bps': 10000, 'max_loss_bps': 200,
          'cooldown': 1, 'max_debt_bps': 3000, 'min_health_bps': 12500}


class RuleRevert(Exception):
    pass


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def sums(folder):
    return {line.split()[1]: line.split()[0] for line in (folder / 'SHA256SUMS').read_text().splitlines() if line.strip()}


def run_simmem(n, xdr, lift=False, lift_shadow=False):
    flags = (['--lift'] if lift else []) + (['--lift-shadow'] if lift_shadow else [])
    r = subprocess.run([str(SIMMEM), '--rpc', n.url, '--tx', xdr] + flags, text=True, capture_output=True)
    out = json.loads(r.stdout) if r.stdout.strip() else {'ok': False, 'error': r.stderr[-2000:]}
    out['exit_code'] = r.returncode
    return out


def footprint_counts(data):
    """Footprint of a decoded SorobanTransactionData: read-only, read-write, and the disk-read entries (keys that
    are not live Soroban state: accounts, trustlines and other classic entries)."""
    fp = data['resources']['footprint']
    keys = fp['read_only'] + fp['read_write']
    classic = sum(1 for k in keys if next(iter(k)) not in ('contract_data', 'contract_code'))
    return {'read_only': len(fp['read_only']), 'read_write': len(fp['read_write']), 'disk_read_entries': classic,
            'kinds': sorted({next(iter(k)) for k in keys})}


def contract_events_of(events, contract):
    """Count and XDR bytes (as simmem/check.py contract_events) of the contract events that `contract` published."""
    raw_id = base64.b32decode(contract)[1:33]
    count = size = 0
    for e in events:
        raw = base64.b64decode(e)
        successful, _, has_id = struct.unpack('>III', raw[:12])
        if has_id and raw[12:44] == raw_id and successful and struct.unpack('>I', raw[44:48])[0] == 1:
            count, size = count + 1, size + len(raw) - 4
    return {'count': count, 'xdr_bytes': size}


def _events(tx):
    """The contract events of an applied transaction (getTransaction, xdrFormat json), as {contract, topics, data}."""
    out = []
    for group in (tx.get('events') or {}).get('contractEventsJson') or []:
        for e in group:
            body = e['body']['v0']
            out.append({'contract': e.get('contract_id'), 'topics': body['topics'], 'data': body['data']})
    return out


def error_code(text):
    """'Error(Contract, #15)' and the like from a simulation error."""
    import re
    found = re.findall(r'Error\((\w+), ([#\w]+)\)', text or '')
    return [f'{a}, {b}' for a, b in found]


class Run:
    def __init__(self, node, profile, build, label, exits=False, out=None, dfx=False, killswitch=False, flatten=False):
        self.n = n = Node(node)
        self.profile = profile
        self.build = VAULT / build
        self.label = label
        self.exits = exits
        self.with_dfx = profile == 'revision' or dfx
        self.killswitch = killswitch
        self.flatten_variant = flatten
        self.price_moves = []
        self.stack = json.loads((n.data / 'stack.json').read_text())
        self.venues = json.loads((n.data / 'venues.json').read_text())
        assert self.stack['aggregator']['config']['aqua_router'] == self.venues['venues']['Aqua']['router']
        self.tokens = {s: self.stack['tokens'][s] for s in ('USDC', 'XLM', 'AQUA', 'USTRY')}
        self.pool = self.stack['blend']['pool']
        self.out = Path(out) if out else EVIDENCE / 'runs' / label / profile
        if self.out.exists():
            shutil.rmtree(self.out)
        self.out.mkdir(parents=True)
        self.rows = []
        self.rule_rows = {}
        self.unmeasured = []
        self.d = None
        self.tag = f'm{int(time.time()) % 10**6}'
        self.epoch = 0
        info = self.venues['venues']
        pairs = self.stack['soroswap']['pairs']
        t = self.tokens

        def soroswap(a, b):
            other = b if a == 'USDC' else a
            return {'Soroswap': {'pair': pairs[f'{other}/USDC']['pair'], 'token_in': t[a], 'token_out': t[b]}}
        # Hops by venue name; the pool fee in bps.
        self.hops = {'soroswap': soroswap,
                     'aqua': lambda a, b: venues.hop('Aqua', info['Aqua'], a, b),
                     'sushi': lambda a, b: venues.hop('Sushi', info['Sushi'], a, b),
                     'comet': lambda a, b: venues.hop('Comet', info['Comet'], a, b)}
        self.fee_bps = {'soroswap': lambda pair: 30, 'aqua': lambda pair: info['Aqua']['pools'][pair]['fee_bps'],
                        'sushi': lambda pair: info['Sushi']['pools'][pair]['fee_bps'], 'comet': lambda pair: info['Comet']['pools'][pair]['fee_bps']}

    # ---- deployment ----
    def deploy(self):
        n, t, root = self.n, self.tokens, self.n.root
        build = sums(self.build)
        for name, digest in build.items():
            assert sha(self.build / name) == digest, name
        feed = self.stack['feeds']['A']['contract']
        provider_config = {'usdc': t['USDC'], 'sources': [
            {'asset': t[s], 'numerator': {'contract': feed, 'asset': {'Stellar': t[s]}, 'base': {'Stellar': t['USDC']}, 'decimals': 14,
                                          'resolution': 300, 'max_age': 900}, 'denominator': []} for s in ('XLM', 'AQUA', 'USTRY')]}
        core.refresh_prices(n, self.stack)
        self.restore_prices()
        self.provider = n.deploy(self.build / 'etesia_pricing.wasm', c=provider_config, authority=root)
        self.unmeasured.append({'what': 'deploy price provider (constructor)', 'address': self.provider})
        allow = self.venues['allow']
        route = [p['pair'] for p in self.stack['soroswap']['pairs'].values()]
        if self.profile == 'revision':
            route += allow['Sushi']['route_contracts'] + allow['Comet']['route_contracts']
        assets = venues.sorted_addresses(list(t.values()))
        self.symbol = {a: s for s, a in t.items()}
        self.config = {'assets': [{'address': a, 'decimals': 7, 'kind': KINDS[self.symbol[a]]} for a in assets], 'usdc': t['USDC'],
                       'oracle': self.provider, 'router': self.stack['aggregator']['contract'], 'route_contracts': route,
                       'pool': self.pool, 'pool_assets': [t['USDC'], t['XLM']], 'admin': root,
                       'executor': root, 'guardian': root,
                       'fees': {'management_bps': 200, 'performance_bps': 2000, 'recipient': root}, 'borrowing': True, **CONFIG}
        if self.profile == 'revision':
            self.config.update(aqua_pools=allow['Aqua']['aqua_keys'], max_health_bps=20000)
        assert len(route) <= 16
        self.vault = n.deploy(self.build / WASM, config=self.config, seed_from=root)
        self.unmeasured.append({'what': 'deploy Etesia vault (constructor, 1,000 USDC seed from root)', 'address': self.vault})
        self.order = [self.symbol[a] for a in assets]
        # Identities: payee (receives the root's withdrawals: a transfer to the issuer would burn), the DeFindex user.
        self.payee = n.new_identity(f'{self.tag}-payee', xlm=1000)
        defindex.trust_usdc(n, t['USDC'], f'{self.tag}-payee')
        self.unmeasured.append({'what': 'payee identity, USDC trustline', 'address': self.payee})
        if self.with_dfx:
            self.user = f'{self.tag}-user'
            n.new_identity(self.user, xlm=1000)
            defindex.trust_usdc(n, t['USDC'], self.user)
            n.invoke(t['USDC'], 'transfer', from_=root, to=n.address(self.user), amount=DFX_USER_USDC)
            roles = {k: f'{self.tag}-' + k.replace('_', '-') for k in (*defindex.ROLE_IDS, 'defindex_receiver')}
            for identity in roles.values():
                n.new_identity(identity, xlm=1000)
            self.d = defindex.deploy_defindex(n, t['USDC'], self.vault, self.build / 'etesia_defindex_adapter.wasm', roles,
                                              self.stack['soroswap']['router'], etesia_admin=ROOT)
            self.unmeasured.append({'what': 'DeFindex: user and role identities, trustlines, user funded with 10,000 USDC, factory deploy, '
                                            'vault code upload, adapter deploy, create_defindex_vault, adapter bind', **{
                                                k: self.d[k] for k in ('factory', 'vault', 'adapter')}})

    def restore_prices(self):
        """Before a run: the root trades each constant-product pool the runs move one way (the Soroswap pairs, the
        Aquarius pools) back to the feed price, within 5 bps, through the aggregator. The scenario buys AQUA and USTRY
        and nothing sells them back, so without this each run would start at a worse price than the last."""
        n, t = self.n, self.tokens
        info = self.venues['venues']['Aqua']['pools']
        for venue, sym in (('soroswap', 'XLM'), ('soroswap', 'AQUA'), ('soroswap', 'USTRY'), ('aqua', 'XLM'), ('aqua', 'AQUA')):
            if venue == 'soroswap':
                pair = self.stack['soroswap']['pairs'][f'{sym}/USDC']['pair']
                x, y = (int(n.invoke(t[s], 'balance', id=pair)) for s in ('USDC', sym))
            else:
                pool = info[f'{sym}/USDC']
                reserves = dict(zip(pool['tokens'], (int(r) for r in n.invoke(pool['address'], 'get_reserves'))))
                x, y = reserves[t['USDC']], reserves[t[sym]]
            price, target = Fraction(x, y), PRICE[sym]
            if abs(price / target - 1) < Fraction(5, 10_000):
                continue
            fee = Fraction(PROTOCOL_BPS + self.fee_bps[venue](f'{sym}/USDC'), 10_000)
            if price > target:   # the token is dear: sell it
                a, b, amount = sym, 'USDC', int((math.isqrt(int(x * y / target)) - y) / (1 - fee))
            else:
                a, b, amount = 'USDC', sym, int((math.isqrt(int(x * y * target)) - x) / (1 - fee))
            net = amount - amount * PROTOCOL_BPS // 10_000
            # With instruction leeway: an Aquarius swap can use more instructions applied than simulated (seen: 133 over).
            venues.invoke_leeway(n, self.stack['aggregator']['contract'], 'swap_exact_in', user=n.root, token_in=t[a], amount_in=amount, token_out=t[b],
                     min_out=1, routes=[{'amount_in': str(net), 'hops': [self.hops[venue](a, b)]}])
            self.unmeasured.append({'what': f'price restore: root swaps {amount} {a} -> {b} on {venue} {sym}/USDC',
                                    'price_before': float(price), 'feed_price': float(target)})
            print('restored', venue, sym, float(price), '->', float(target), flush=True)

    # ---- reads ----
    def health(self, positions):
        """The vault's health as blend::health computes it: risk-weighted collateral and debt (pool oracle, 7 decimals)."""
        n, oracle = self.n, self.stack['blend_oracle']['contract']
        coll = debt = 0
        for s in ('USDC', 'XLM'):
            r = n.invoke(self.pool, 'get_reserve', asset=self.tokens[s])
            i = str(r['config']['index'])
            b, d = int(positions['collateral'].get(i, 0)), int(positions['liabilities'].get(i, 0))
            if not b and not d:
                continue
            p = int(n.invoke(oracle, 'lastprice', asset={'Stellar': self.tokens[s]})['price'])
            scalar = int(r['scalar'])
            b_amount = b * int(r['data']['b_rate']) // 10**12
            d_amount = -(-d * int(r['data']['d_rate']) // 10**12)                # rounded up
            effective_d = -(-d_amount * S // r['config']['l_factor'])             # rounded up
            coll += b_amount * r['config']['c_factor'] // S * p // scalar
            debt += -(-effective_d * p // scalar)
        return {'collateral': coll, 'debt': debt, 'health_bps': coll * 10_000 // debt if debt else None}

    def snapshot(self):
        """The state reads, tried again (3 attempts) when a read fails: the RPC once answered a read with 'setting
        ContractComputeV0 is not present in the snapshot' (r2, default, after close-part-soroswap)."""
        for attempt in range(1, 4):
            try:
                return self._snapshot()
            except RuntimeError as e:
                if attempt == 3:
                    raise
                print('  state read failed, read again:', str(e).splitlines()[-1][:200], flush=True)
                time.sleep(3)

    def _snapshot(self):
        n, v = self.n, self.vault
        holdings = {self.symbol[h['asset']]: {k: int(h[k]) for k in ('spot', 'supply', 'collateral', 'debt')} for h in n.invoke(v, 'holdings')}
        positions = n.invoke(self.pool, 'get_positions', address=v)
        out = {'holdings': holdings, 'positions': positions, 'equity': int(n.invoke(v, 'total_assets')),
               'supply': int(n.invoke(v, 'total_supply')), 'spot_usdc': holdings['USDC']['spot'], 'health': self.health(positions),
               'state': n.invoke(v, 'state'), 'root_max_withdraw': int(n.invoke(v, 'max_withdraw', owner=n.root))}
        if self.d:
            out['defindex'] = defindex.state(self.n, self.d, self.user)
        return out

    # ---- one row ----
    def simulate(self, xdr):
        """The node's simulateTransaction, simmem default and simmem --lift, back to back; again (up to 5 times) until
        the node's simulation and simmem default ran at one ledger."""
        for attempt in range(1, 11):
            try:
                before = self.n.simulate(xdr, xdr_format=None)
                default = run_simmem(self.n, xdr)
                after = self.n.simulate(xdr, xdr_format=None)
                node = next((x for x in (after, before) if x.get('latestLedger') == default.get('ledger')), after)
                lift = run_simmem(self.n, xdr, lift=True)
            except RuntimeError as e:  # the RPC's transient captive-core 404: simulated again
                if CAPTIVE_404 not in str(e) or attempt == 10:
                    raise
                continue
            if CAPTIVE_404 in json.dumps([before, default, after, lift]) and attempt < 10:
                print('  captive-core 404 in a simulation, simulated again', flush=True)
                continue
            if node.get('latestLedger') == default.get('ledger'):
                break
        # Only when the default simulation fails on budget: the same with only the shadow limits raised.
        lift_shadow = (run_simmem(self.n, xdr, lift_shadow=True)
                       if 'Budget, ExceededLimit' in (default.get('error') or '') else None)
        return {'node': node, 'simmem_default': default, 'simmem_lift': lift, 'simmem_lift_shadow': lift_shadow, 'attempts': attempt,
                'ledgers': {'node': node.get('latestLedger'), 'simmem_default': default.get('ledger'), 'simmem_lift': lift.get('ledger')},
                'same_ledger': node.get('latestLedger') == default.get('ledger') == lift.get('ledger')}

    def figures(self, sims):
        """The row's simulation figures: the node's where it succeeded, else simmem --lift's (budget failure)."""
        node, default, lift = sims['node'], sims['simmem_default'], sims['simmem_lift']
        n = self.n
        out = {'node_ok': 'error' not in node, 'node_error': node.get('error', '').split('\n')[0][:300] or None,
               'node_error_codes': error_code(node.get('error')), 'simmem_default_ok': default.get('ok'),
               'simmem_default_error': default.get('error'), 'simmem_lift_ok': lift.get('ok'),
               'memory_bytes': default.get('memory_bytes'), 'instructions_unadjusted': default.get('instructions'),
               'lift_memory_bytes': lift.get('memory_bytes'), 'lift_instructions_unadjusted': lift.get('instructions'),
               'node_cost': node.get('cost')}
        # Shadow budget: the figures of the default simulation, or of --lift when the default one failed (shadow_from);
        # shadow_exceeded is always the default simulation's, under the network's shadow limits.
        source = 'default' if default.get('ok') else 'lift'
        shadow = (default if source == 'default' else lift).get('shadow') or {}
        out.update(shadow_from=source if shadow else None, shadow_instructions=shadow.get('instructions_used'),
                   shadow_instructions_limit=shadow.get('instructions_limit'), shadow_memory_bytes=shadow.get('memory_used'),
                   shadow_memory_bytes_limit=shadow.get('memory_limit'), shadow_exceeded=(default.get('shadow') or {}).get('exceeded'),
                   shadow_same_main_figures=shadow.get('same_main_figures'),
                   lift_shadow_ok=sims['simmem_lift_shadow']['ok'] if sims.get('simmem_lift_shadow') else None)
        if 'error' not in node:
            data = simmem_check.decode(n, 'SorobanTransactionData', node['transactionData'])
            r = data['resources']
            fp = footprint_counts(data)
            out.update(instructions=r['instructions'], disk_read_bytes=r['disk_read_bytes'], write_bytes=r['write_bytes'],
                       footprint_read_only=fp['read_only'], footprint_read_write=fp['read_write'], disk_read_entries=fp['disk_read_entries'],
                       footprint_kinds=fp['kinds'], min_resource_fee=int(node['minResourceFee']),
                       event_bytes=simmem_check.contract_events(node.get('events', []))['xdr_bytes'],
                       event_count=simmem_check.contract_events(node.get('events', []))['count'])
            if self.d:
                out['adapter_events'] = contract_events_of(node.get('events', []), self.d['adapter'])
            if default.get('ok'):
                adj = default['adjusted']
                equal = {k: out[k] == adj[k] for k in ('instructions', 'disk_read_bytes', 'write_bytes', 'footprint_read_only', 'footprint_read_write')}
                equal['min_resource_fee'] = out['min_resource_fee'] == default['min_resource_fee']
                equal['event_bytes'] = out['event_bytes'] == default['contract_events']['xdr_bytes']
                out['node_equals_simmem'] = equal
                out['compared_at_one_ledger'] = sims['ledgers']['node'] == sims['ledgers']['simmem_default']
                if not all(equal.values()):
                    print('!!! MISMATCH node simulateTransaction vs simmem default:', {k: v for k, v in equal.items() if not v},
                          'ledgers', sims['ledgers'], flush=True)
                out['envelope_bytes'] = len(base64.b64decode(default['assembled_envelope'])) + 72  # + one decorated signature
        elif lift.get('ok'):
            adj = lift['adjusted']
            fp = footprint_counts(simmem_check.decode(n, 'SorobanTransactionData', lift['transaction_data']))
            out.update(instructions=adj['instructions'], disk_read_bytes=adj['disk_read_bytes'], write_bytes=adj['write_bytes'],
                       footprint_read_only=adj['footprint_read_only'], footprint_read_write=adj['footprint_read_write'],
                       disk_read_entries=fp['disk_read_entries'], footprint_kinds=fp['kinds'], min_resource_fee=lift['min_resource_fee'],
                       event_bytes=lift['contract_events']['xdr_bytes'], event_count=lift['contract_events']['count'],
                       envelope_bytes=len(base64.b64decode(lift['assembled_envelope'])) + 72, from_lift=True)
        return out

    def receipt(self, tx_hash):
        r = self.n.receipt(tx_hash)
        raw = r.pop('raw')
        result = raw['json']['resultJson']['result']
        r['result'] = result
        r['resource_limit_exceeded'] = 'resource_limit_exceeded' in json.dumps(result)
        r['return_value'] = (raw['json'].get('resultMetaJson', {}).get('v4', {}).get('soroban_meta') or {}).get('return_value')
        r['created_at'] = raw['json'].get('createdAt')
        # A storage access outside the declared footprint: the diagnostic events that say so (they name the key).
        r['footprint_error'] = [e for e in raw['json'].get('diagnosticEventsJson', []) if 'outside of the footprint' in json.dumps(e)] or None
        return r

    def short_of_declared(self, r):
        """Which declared resource a failed transaction's use exceeded, and by how much."""
        m, d = r['core_metrics'], r['declared'] or {}
        out = {}
        for metric, declared in (('cpu_insn', 'instructions'), ('ledger_read_byte', 'disk_read_bytes'), ('ledger_write_byte', 'write_bytes')):
            if metric in m and declared in d and m[metric] > d[declared]:
                out[declared] = {'declared': d[declared], 'used': m[metric], 'short_by': m[metric] - d[declared]}
        return out

    def send(self, contract, method, source, args, sims):
        """Send the row: through the CLI (simulate, sign, send) when the node's simulation passed, else the --lift
        envelope signed by the source. A transaction not found after the send timed out is sent again (the first
        transaction after a node start can be lost). A transaction that fails on its own declared resources is
        recorded and sent again with venues.send_leeway."""
        n = self.n
        node_ok = 'error' not in sims['node']
        for attempt in range(1, 4):
            if node_ok:
                sent = n.send(contract, method, _source=source, **args)
                sent_from = 'node'
            else:
                try:
                    sent = n.send_xdr(sims['simmem_lift']['assembled_envelope'], _source=source)
                except AssertionError as e:
                    sent = {'hash': None, 'lost': str(e)}
                sent_from = 'lifted'
            tx_hash = sent.get('hash')
            if tx_hash and n.rpc('getTransaction', hash=tx_hash)['status'] in ('SUCCESS', 'FAILED'):
                break
            if not node_ok and sent.get('send') and not sent.get('lost'):
                return {'sent_from': sent_from, 'refused': sent['send'], 'attempts': attempt}
            if node_ok and not tx_hash:
                return {'sent_from': sent_from, 'cli_error': sent['stderr'][-3000:], 'attempts': attempt}
            print('  transaction lost, sent again', tx_hash, flush=True)
            time.sleep(5)
            if not node_ok:  # the lifted envelope carries the old sequence number only if it was never applied
                sims = self.simulate(n.build_only(contract, method, _source=source, **args))
        out = {'sent_from': sent_from, 'attempts': attempt, 'returned': sent.get('stdout'), 'receipt': self.receipt(tx_hash)}
        if out['receipt']['status'] == 'FAILED' and out['receipt']['resource_limit_exceeded'] and node_ok:
            first = out['receipt']
            out['declared_limit_exceeded'] = {'receipt': first, 'short': self.short_of_declared(first)}
            print('  failed on its declared resources:', out['declared_limit_exceeded']['short'], '- sent again with leeway', flush=True)
            again = venues.send_leeway(n, contract, method, _source=source, **args)
            out['declared_limit_exceeded']['leeway'] = {'instruction_leeway': venues.LEEWAY, 'attempts': again['attempts'],
                                                        'returncode': again['returncode']}
            out['receipt'] = self.receipt(again['hash'])
            out['returned'] = again['stdout']
        return out

    def row(self, name, contract, method, source=ROOT, send=True, expect_error=False, note=None, refresh=True, **args):
        n = self.n
        refreshed = core.refresh_prices(n, self.stack) if refresh else None
        before = self.snapshot()
        xdr = n.build_only(contract, method, _source=source, **args)
        sims = self.simulate(xdr)
        fig = self.figures(sims)
        rec = {'row': name, 'profile': self.profile, 'note': note, 'call': {'contract': contract, 'method': method, 'source': source, 'args': args},
               'prices_refreshed': refreshed, 'state_before': before, 'build_only_envelope': xdr,
               'simulation': {'figures': fig, 'node_simulateTransaction': sims['node'], 'simmem': {
                   'default': sims['simmem_default'], 'lift': sims['simmem_lift'], 'lift_shadow': sims['simmem_lift_shadow']}, 'ledgers': sims['ledgers'],
                   'same_ledger': sims['same_ledger'], 'attempts': sims['attempts']}}
        budget = not fig['node_ok'] and 'Budget, ExceededLimit' in (sims['node'].get('error') or '')
        rec['simulation']['budget_failure'] = budget
        if not fig['node_ok'] and not budget and not expect_error:
            self.write(rec, 'rule-revert')
            self.revert(name, rec)
            raise RuleRevert(f'{name}: {fig["node_error_codes"]} {fig["node_error"]}')
        failures = []
        if send and (fig['node_ok'] or budget):
            for attempt in range(1, 4):
                cli_from = n.rpc('getLatestLedger')['sequence']
                rec['applied'] = self.send(contract, method, source, args, sims)
                r = rec['applied'].get('receipt') or {}
                if not (r.get('status') == 'FAILED' and r.get('footprint_error')) or attempt == 3:
                    break
                # Applied outside its footprint (a Sushi pool's oracle bucket follows the minute the transaction applies
                # in): recorded, then simulated and sent again. The row's simulation is the one of the attempt that applied.
                failures.append({'attempt': attempt, 'receipt': r, 'footprint_error_events': r['footprint_error'],
                                 'simulation': rec['simulation'], 'build_only_envelope': xdr,
                                 'simulation_ledger': sims['ledgers']['node'], 'simulation_close_time': sims['simmem_default'].get('close_time'),
                                 'cli_send_started_at_ledger': cli_from, 'apply_ledger': r['ledger'], 'apply_close_time': r['created_at']})
                print(f'  applied outside its footprint (attempt {attempt}): simulated ledger {sims["ledgers"]["node"]}, applied {r["ledger"]};'
                      ' simulated and sent again', flush=True)
                core.refresh_prices(n, self.stack)
                xdr = n.build_only(contract, method, _source=source, **args)
                sims = self.simulate(xdr)
                fig = self.figures(sims)
                rec['build_only_envelope'] = xdr
                rec['simulation'] = {'figures': fig, 'node_simulateTransaction': sims['node'], 'simmem': {
                    'default': sims['simmem_default'], 'lift': sims['simmem_lift'], 'lift_shadow': sims['simmem_lift_shadow']}, 'ledgers': sims['ledgers'],
                    'same_ledger': sims['same_ledger'], 'attempts': sims['attempts'], 'budget_failure': budget}
                if not fig['node_ok']:
                    break
            rec['applied']['cli_send_started_at_ledger'] = cli_from
            rec['state_after'] = self.snapshot()
            if rec['applied'].get('cli_error'):
                self.write(rec, 'send-error')
                raise RuleRevert(f'{name}: the CLI did not send: {rec["applied"]["cli_error"][-600:]}')
        rec['footprint_failure'] = failures or None
        self.write(rec)
        a = (rec.get('applied') or {}).get('receipt') or {}
        print(f'{len(self.rows):02d} {name}: sim {"ok" if fig["node_ok"] else fig["node_error_codes"]} insn {fig.get("instructions")} '
              f'mem {fig.get("memory_bytes")} | applied {a.get("status")} {a.get("core_metrics", {}).get("cpu_insn")} '
              f'{a.get("core_metrics", {}).get("mem_byte")}', flush=True)
        if a and a['status'] != 'SUCCESS' and not budget:
            raise RuleRevert(f'{name}: applied {a["status"]} {a.get("result")}')
        return rec

    def write(self, rec, suffix=None):
        index = len(self.rows) + 1
        name = f'{index:02d}-{rec["row"]}' + (f'-{suffix}' if suffix else '') + '.json'
        (self.out / name).write_text(json.dumps(rec, indent=1) + '\n')
        if suffix:
            return
        fig, applied = rec['simulation']['figures'], rec.get('applied') or {}
        r = applied.get('receipt') or {}
        m = r.get('core_metrics', {})
        self.rows.append({
            'n': index, 'row': rec['row'], 'file': name, 'method': rec['call']['method'],
            'simulation': {k: fig.get(k) for k in (
                'node_ok', 'node_error', 'node_error_codes', 'instructions', 'instructions_unadjusted', 'memory_bytes', 'disk_read_bytes',
                'write_bytes', 'footprint_read_only', 'footprint_read_write', 'disk_read_entries', 'event_bytes', 'event_count',
                'envelope_bytes', 'min_resource_fee', 'simmem_default_ok', 'simmem_default_error', 'simmem_lift_ok', 'lift_instructions_unadjusted',
                'lift_memory_bytes', 'node_equals_simmem', 'compared_at_one_ledger', 'from_lift', 'shadow_from', 'shadow_instructions',
                'shadow_instructions_limit', 'shadow_memory_bytes', 'shadow_memory_bytes_limit', 'shadow_exceeded', 'shadow_same_main_figures',
                'lift_shadow_ok', 'adapter_events')} | {'budget_failure': rec['simulation']['budget_failure'],
                                                                             'same_ledger': rec['simulation']['same_ledger']},
            'applied': {'sent_from': applied.get('sent_from'), 'status': r.get('status'),
                        **{k: m.get(k) for k in ('cpu_insn', 'mem_byte', 'read_entry', 'write_entry', 'ledger_read_byte', 'ledger_write_byte',
                                                 'emit_event', 'emit_event_byte')},
                        'envelope_bytes': r.get('envelope_bytes'), 'fee_charged': r.get('fee_charged'), 'declared': r.get('declared'),
                        'refused': applied.get('refused'), 'cli_error': (applied.get('cli_error') or '')[-500:] or None} if applied else None,
            'declared_limit_exceeded': {'short': applied['declared_limit_exceeded']['short'],
                                        'status': applied['declared_limit_exceeded']['receipt']['status'],
                                        'core_metrics': applied['declared_limit_exceeded']['receipt']['core_metrics'],
                                        'declared': applied['declared_limit_exceeded']['receipt']['declared'],
                                        'leeway': applied['declared_limit_exceeded']['leeway']} if applied.get('declared_limit_exceeded') else None,
            'footprint_failure': [{
                'attempt': f['attempt'], 'status': f['receipt']['status'], 'core_metrics': f['receipt']['core_metrics'],
                'declared': f['receipt']['declared'], 'missing': [json.dumps(e['event']['body'])[:600] for e in f['footprint_error_events']],
                'simulation_ledger': f['simulation_ledger'], 'simulation_close_time': f['simulation_close_time'],
                'cli_send_started_at_ledger': f['cli_send_started_at_ledger'], 'apply_ledger': f['apply_ledger'],
                'apply_close_time': f['apply_close_time']} for f in rec.get('footprint_failure') or []] or None})

    def revert(self, name, rec):
        fig = rec['simulation']['figures']
        events = rec['simulation']['simmem']['default'].get('last_diagnostic_events') or []
        path = self.out.parent / 'rule-reverts.md'
        if not path.exists():
            path.write_text(f'# Rule reverts, run `{self.label}`\n\nKnown facts (design): a Collateral-only or Release-only execute cannot '
                            'pass the distance rule; Blend legs count toward turnover.\n\n')
        with path.open('a') as f:
            f.write(f'## {time.strftime("%Y-%m-%d %H:%M:%S")} {self.profile} `{name}`\n\n- error: `{fig["node_error"]}` codes {fig["node_error_codes"]}\n'
                    f'- call: `{json.dumps(rec["call"])[:1500]}`\n- last diagnostic events (simmem): `{json.dumps(events)[-2500:]}`\n'
                    '- resolution: (pending)\n\n')

    # ---- vault calls ----
    def target(self, weights, name):
        n = self.n
        core.refresh_prices(n, self.stack)
        self.epoch += 1
        target = {'network': hashlib.sha256(n.info['passphrase'].encode()).hexdigest(), 'vault': self.vault, 'epoch': self.epoch,
                  'expiry': n.now() + 3600, 'model': hashlib.sha256(b'd7-01 model').hexdigest(),
                  'dataset': hashlib.sha256(b'd7-01 dataset').hexdigest(), 'holdings': n.invoke(self.vault, 'holdings_hash'),
                  'assets': [self.tokens[s] for s in self.order], 'weights': [weights[s] for s in self.order], 'yield_bps': YIELD_BPS,
                  'equity': str(int(n.invoke(self.vault, 'total_assets'))), 'supply': str(int(n.invoke(self.vault, 'total_supply')))}
        rec = self.row(name, self.vault, 'publish_target', target=target)
        self.last_target = target
        self.target_hash = json.loads(rec['applied']['returned'])
        return rec

    def execute(self, name, weights, actions, note=None, send=True, expect_error=False):
        """publish_target (row `setup-target-<name>`), then the execute (row `name`)."""
        self.target(weights, f'setup-target-{name.removeprefix("setup-")}')
        actions = actions() if callable(actions) else actions
        s = self.n.invoke(self.vault, 'state')
        plan = {'target': self.target_hash, 'epoch': self.epoch, 'nonce': s['nonce'], 'deadline': self.n.now() + 600,
                'version': s['version'], 'actions': actions}
        return self.row(name, self.vault, 'execute', note=note, send=send, expect_error=expect_error, plan=plan)

    def swap(self, venue, a, b, amount):
        """Swap action: `amount` of a into b, one route of one hop per venue. `venue` is a name, or a list of
        (name, share of the net amount); the last route gets the remainder. Minimum = the vault's slippage floor (99% of
        the input's value at the marks), plus one unit."""
        value = math.ceil(Fraction(amount) * PRICE[a])                 # mark_value(token_in, amount, ceil), USDC units
        required = math.ceil(Fraction(value * 99, 100))                 # the vault's floor, rounded up
        minimum = math.ceil(required / PRICE[b]) + 1                     # mark_value(token_out, minimum) rounds down
        net = amount - amount * PROTOCOL_BPS // 10_000
        split = [(venue, Fraction(1))] if isinstance(venue, str) else venue
        parts = [int(net * share) for _, share in split[:-1]]
        parts.append(net - sum(parts))
        return {'Swap': {'token_in': self.tokens[a], 'token_out': self.tokens[b], 'amount': str(amount), 'minimum': str(minimum),
                         'routes': [{'amount_in': str(x), 'hops': [self.hops[v](a, b)]} for (v, _), x in zip(split, parts)]}}

    def equity(self):
        return int(self.n.invoke(self.vault, 'total_assets'))

    def buy(self, venue, symbol, bps):
        return lambda: [self.swap(venue, 'USDC', symbol, self.equity() * bps // 10_000)]

    def open_short(self, venue):
        def actions():
            debt = self.equity() * SLICE_BPS // 10_000                  # USDC value of the debt
            borrow = int(Fraction(debt) / PRICE['XLM'])                  # XLM
            return [{'Collateral': [self.tokens['USDC'], str(2 * debt)]}, {'Borrow': [self.tokens['XLM'], str(borrow)]},
                    self.swap(venue, 'XLM', 'USDC', borrow)]
        return actions

    def close_short(self, venue, last=False):
        def actions():
            snap = self.snapshot()
            h = snap['holdings']
            debt_xlm = h['XLM']['debt']
            slice_xlm = int(Fraction(self.slice_debt_usdc) / PRICE['XLM'])
            repay = debt_xlm if last else min(slice_xlm, debt_xlm)
            buy_usdc = math.ceil(Fraction(repay) * PRICE['XLM'] * Fraction(1007, 1000))   # fees, impact: buys at least `repay`
            if last:
                release = h['USDC']['collateral'] * 101 // 100                     # above the collateral: capped by the pool
                repay_req = debt_xlm * 101 // 100                                   # above the debt: capped (leg_expect)
            else:
                hl = snap['health']
                debt_after = hl['debt'] * (debt_xlm - repay) // debt_xlm
                keep = debt_after * 12_500 * 102 // (10_000 * 100)                  # health floor with 2% margin
                release = max(0, (hl['collateral'] - keep)) * S // 9_500_000        # c_factor 0.95, USDC at 1
                release = min(release, 2 * self.slice_debt_usdc)
                repay_req = repay
            out = [self.swap(venue, 'USDC', 'XLM', buy_usdc), {'Repay': [self.tokens['XLM'], str(repay_req)]}]
            if release > 0:
                out.append({'Release': [self.tokens['USDC'], str(release)]})
            return out
        return actions

    def withdraw(self, name, amount, send=True, note=None, expect_error=False, refresh=True):
        return self.row(name, self.vault, 'withdraw', send=send, note=note, expect_error=expect_error, refresh=refresh, assets=str(amount),
                        receiver=self.payee, owner=self.n.root, operator=self.n.root)

    def deposit(self, name, amount):
        root = self.n.root
        return self.row(name, self.vault, 'deposit', assets=str(amount), receiver=root, from_=root, operator=root)

    def dfx(self, name, call, send=True, expect_error=False, note=None):
        return self.row(name, call['contract'], call['method'], source=call['source'], send=send, expect_error=expect_error, note=note,
                        **call['args'])

    # ---- the scenario ----
    def scenario(self, stop):
        steps = self.release1_steps() if self.profile == 'release1' else self.revision_steps()
        for name, step in steps:
            step()
            if stop and name in stop:
                print('stopped after', name, flush=True)
                return

    def supply(self, weights):
        e = self.equity()
        residual = weights['USDC'] + weights['USTRY'] - 250
        limit = e * residual * YIELD_BPS // 10**8
        return [{'Supply': [self.tokens['USDC'], str(limit - 10 * S)]}]

    def release1_steps(self):
        """Target v1, Soroswap hops only (design-stage-1.md section 3, item 4). The buys of C1 with XLM at 500 bps; the
        opens against HEDGE (XLM 250, below the vault's net XLM), the closes against LONG1 (XLM 500, above it)."""
        steps = [('setup-deposit', lambda: self.deposit('setup-deposit', DEPOSIT))]
        for name, symbol, bps in (('setup-buy-aqua', 'AQUA', 1000), ('setup-buy-ustry-1', 'USTRY', 1500),
                                  ('setup-buy-ustry-2', 'USTRY', 1500), ('setup-buy-xlm', 'XLM', 500)):
            if self.flatten_variant and symbol == 'XLM':
                continue
            steps.append((name, lambda name=name, symbol=symbol, bps=bps: self.execute(name, LONG1, self.buy('soroswap', symbol, bps))))
        steps.append(('setup-supply', lambda: self.execute('setup-supply', LONG1, lambda: self.supply(LONG1))))
        if self.flatten_variant:
            return steps + self.flatten_steps()
        for name in ('open-first-soroswap', 'open-next-soroswap'):
            steps.append((name, lambda name=name: self.open(name, 'soroswap', HEDGE)))
        steps.append(('close-part-soroswap', lambda: self.execute('close-part-soroswap', LONG1, self.close_short('soroswap'))))
        if self.exits:
            return steps + self.exit_steps()
        if self.with_dfx:
            return steps + self.dfx_stage2_steps()
        if self.killswitch:
            return steps + self.killswitch_steps()
        steps.append(('close-last-soroswap', lambda: self.execute('close-last-soroswap', LONG1, self.close_short('soroswap', last=True))))
        return steps

    # ---- stage 2, D7-10: unwind exemption and the auction-deletion request ----
    def killswitch_steps(self):
        """After close-part-soroswap: close-last-soroswap; two opens again; `unwind-flatten-soroswap` as specified
        ([buy-back of the whole debt, Repay all, Release all], simulated; sent only if it passes) and, if it reverts,
        `unwind-flatten-held` ([Repay all from the XLM held, Release all], sent); two opens again; the pool oracle's and
        the marks' XLM price raised until pool health is 0.95 and a liquidation auction opened (`new_auction`); then
        `unwind-auction-soroswap` as specified ([buy-back, Repay, Release], simulated) and `unwind-auction-held` ([Repay
        half the debt from XLM held, Release a quarter of the collateral], sent, carries request 9); `repay-no-auction`
        (repay 2% of the debt, the same shape without an auction); the price raised again and a second auction;
        `close-auction-soroswap` (repay half the debt from XLM held, carries request 9). The XLM price is put back last."""
        steps = [('close-last-soroswap', lambda: self.execute('close-last-soroswap', LONG1, self.close_short('soroswap', last=True)))]
        for i in (1, 2):
            steps.append((f'setup-reopen-{i}', lambda i=i: self.open(f'setup-reopen-{i}', 'soroswap', HEDGE)))
        steps.append(('unwind-flatten-soroswap', self.flatten))
        for i in (3, 4):
            steps.append((f'setup-reopen-{i}', lambda i=i: self.open(f'setup-reopen-{i}', 'soroswap', HEDGE)))
        steps += [('setup-auction-1', self.open_auction),
                  ('unwind-auction-soroswap', self.unwind_auction),
                  ('repay-no-auction', lambda: self.auction_row('repay-no-auction', 'repay', self.repay_args(Fraction(2, 100)))),
                  ('setup-auction-2', self.open_auction),
                  ('close-auction-soroswap', lambda: self.auction_row('close-auction-soroswap', 'repay', self.repay_args(Fraction(1, 2)))),
                  ('setup-restore-price', self.restore_xlm_price)]
        return steps

    def positions(self):
        h = self.snapshot()['holdings']
        return h['XLM']['debt'], h['USDC']['collateral']

    def unwind(self, name, legs, expect_error=False, note=None):
        n = self.n
        return self.auction_row(name, 'unwind', {'actions': legs, 'nonce': n.invoke(self.vault, 'state')['nonce'], 'deadline': n.now() + 600},
                                expect_error=expect_error, note=note)

    def buy_back(self, xlm):
        """Swap USDC -> XLM over Soroswap for `xlm` XLM (fees and impact covered as in close_short)."""
        return self.swap('soroswap', 'USDC', 'XLM', math.ceil(Fraction(xlm) * PRICE['XLM'] * Fraction(1007, 1000)))

    def flatten(self):
        debt, coll = self.positions()
        t = self.tokens
        self.flatten_size = {'xlm_debt': debt, 'usdc_collateral': coll, 'equity': self.equity(), 'spot_xlm': self.snapshot()['holdings']['XLM']['spot'],
                             'max_leg_bps': self.config['max_leg_bps']}
        print('  flatten size', self.flatten_size, flush=True)
        legs = [{'Repay': [t['XLM'], str(debt * 101 // 100)]}, {'Release': [t['USDC'], str(coll * 101 // 100)]}]
        spec = self.unwind('unwind-flatten-soroswap', [self.buy_back(debt)] + legs, expect_error=True,
                           note='as specified: buy-back of the whole debt, Repay all, Release all')
        if spec['simulation']['figures']['node_ok']:
            return spec
        return self.unwind('unwind-flatten-held', legs, note='Repay all from the XLM held, Release all (no buy-back)')

    def unwind_auction(self):
        debt, coll = self.positions()
        t = self.tokens
        legs = [{'Repay': [t['XLM'], str(debt // 2)]}, {'Release': [t['USDC'], str(coll // 4)]}]
        spec = self.unwind('unwind-auction-soroswap', [self.buy_back(debt // 2)] + legs, expect_error=True,
                           note='as specified: buy-back from spot USDC, Repay half the debt, Release a quarter of the collateral')
        if spec['simulation']['figures']['node_ok']:
            return spec
        return self.unwind('unwind-auction-held', legs, note='Repay half the debt from the XLM held, Release a quarter of the collateral')

    def repay_args(self, share):
        return {'asset': self.tokens['XLM'], 'amount': str(int(self.positions()[0] * share))}

    def auction(self):
        """get_auction(0, vault): the auction, or the error the pool answers when there is none."""
        try:
            return {'open': True, 'auction': self.n.invoke(self.pool, 'get_auction', auction_type=0, user=self.vault)}
        except RuntimeError as e:
            return {'open': False, 'error': str(e).strip().splitlines()[-1][:300]}

    def auction_row(self, name, method, args, expect_error=False, note=None):
        """A row of the vault's `method` with the auction state and the row's contract events (decoded) recorded."""
        before = self.auction()
        rec = self.row(name, self.vault, method, expect_error=expect_error, note=note, **args)
        after = self.auction()
        node = rec['simulation']['node_simulateTransaction']
        events = []
        for e in ([] if 'error' in node else node.get('events', [])):
            raw = base64.b64decode(e)
            successful, _, has_id = struct.unpack('>III', raw[:12])
            if successful and struct.unpack('>I', raw[12 + 32 * has_id:16 + 32 * has_id])[0] == 1:
                body = simmem_check.decode(self.n, 'DiagnosticEvent', e)['event']
                events.append({'contract': body.get('contract_id'), 'topics': body['body']['v0']['topics'], 'xdr_bytes': len(raw) - 4})
        extra = {'auction_before': before, 'auction_after': after, 'contract_events': events,
                 'health_before': rec['state_before']['health'], 'health_after': (rec.get('state_after') or {}).get('health')}
        self.rows[-1].update(extra)
        print('  ', name, 'auction', before['open'], '->', after['open'], 'health', extra['health_before']['health_bps'], '->',
              (extra['health_after'] or {}).get('health_bps'), flush=True)
        return rec

    def move_xlm_price(self, factor, why):
        """Both feeds' XLM price times `factor` (feed A: the vault's marks; feed B: the pool's oracle), written as a new
        round at the next 300 s grid point (each feed refuses a timestamp at or below its last; the pool's
        oracle-aggregator refuses a round more than max_dev 60% from the one before)."""
        n, feeds = self.n, self.stack['feeds']
        last = max(int(n.invoke(feeds[k]['contract'], 'last_timestamp')) for k in ('A', 'B'))
        while n.now() // core.RESOLUTION * core.RESOLUTION <= last:
            time.sleep(5)
        old = {}
        for k in ('A', 'B'):
            i = str(feeds[k]['ours']['XLM']['index'])
            old[k] = int(feeds[k]['prices'][i])
            feeds[k]['prices'][i] = int(Fraction(old[k]) * factor)
        assert abs(Fraction(feeds['B']['prices'][str(feeds['B']['ours']['XLM']['index'])], old['B']) - 1) <= Fraction(60, 100)
        written = core.refresh_prices(n, self.stack)
        move = {'why': why, 'factor': str(factor), 'xlm_price_14_decimals': {k: [old[k], int(feeds[k]['prices'][str(feeds[k]['ours']['XLM']['index'])])] for k in old},
                'rounds_written': written, 'pool_oracle_lastprice_xlm': n.invoke(self.stack['blend_oracle']['contract'], 'lastprice',
                                                                               asset={'Stellar': self.tokens['XLM']}),
                'vault_health': self.health(n.invoke(self.pool, 'get_positions', address=self.vault))}
        self.price_moves.append(move)
        print('  price moved', json.dumps(move)[:400], flush=True)
        return move

    def open_auction(self):
        """Pool health (pool oracle) brought to 0.95 by raising XLM, then `new_auction(0, vault, [XLM], [USDC], percent)`
        from the root (no authorization needed): the first of 50, 40, 60, 30, 70 the pool accepts (post-liquidation
        health estimate in [1.03, 1.15])."""
        n, t = self.n, self.tokens
        hf = self.health(n.invoke(self.pool, 'get_positions', address=self.vault))['health_bps']
        move = self.move_xlm_price(Fraction(hf, 9_500), f'pool health {hf} bps -> 9,500')
        tried = []
        for percent in (50, 40, 60, 30, 70):
            try:
                data = n.invoke(self.pool, 'new_auction', auction_type=0, user=self.vault, bid=[t['XLM']], lot=[t['USDC']], percent=percent)
                tried.append({'percent': percent, 'accepted': True, 'auction': data})
                break
            except RuntimeError as e:
                tried.append({'percent': percent, 'accepted': False, 'error': str(e).strip().splitlines()[-1][:300]})
        assert tried[-1]['accepted'], tried
        record = {'price_move': move, 'new_auction': {'contract': self.pool, 'source': 'root', 'args': {
            'auction_type': 0, 'user': self.vault, 'bid': [t['XLM']], 'lot': [t['USDC']]}, 'tried': tried}, 'get_auction': self.auction()}
        self.unmeasured.append({'what': 'liquidation auction opened', **record})
        self.auctions = getattr(self, 'auctions', []) + [record]
        print('  auction opened', json.dumps(tried)[:300], flush=True)

    def restore_xlm_price(self):
        """The feeds' XLM price back to the stack's (stack.json), at the next grid point."""
        saved = json.loads((self.n.data / 'stack.json').read_text())['feeds']
        feeds = self.stack['feeds']
        now = Fraction(int(feeds['B']['prices'][str(feeds['B']['ours']['XLM']['index'])]))
        target = Fraction(int(saved['B']['prices'][str(saved['B']['ours']['XLM']['index'])]))
        if now != target:
            self.move_xlm_price(target / now, 'back to the stack price')

    # ---- stage 2, D7-10, variant `--flatten`: debt above spot XLM, the full flatten with its buy-back ----
    def flatten_steps(self):
        """After setup-supply, with no XLM bought (spot XLM 0): `open-short-soroswap`, one execute against HEDGE of
        [Collateral USDC 2% of equity, Borrow XLM 1%, the XLM sold for USDC, 2% of equity of USDC into USTRY (far below its
        target): the leg that makes the total distance fall]; `unwind-flatten-soroswap` as specified ([buy-back of the
        whole shortfall, Repay all, Release all]; simulated, sent only if it passes); `unwind-flatten-residual` (the same
        legs with the buy-back 1 XLM short of the shortfall, its Repay exactly the XLM bought, the collateral released down
        to 10 USDC; sent); `setup-reopen-1` (the opening plan again); auction 1; `unwind-auction-soroswap` ([buy-back of
        half the shortfall from spot USDC, Repay of exactly the XLM bought, Release a quarter of the collateral]; sent).
        The XLM price is put back last."""
        self.flatten_record = {'distance': 'execution.rs distance() recomputed by the harness from the state reads at the '
                                           'test marks (PRICE), USDC units; not a vault read', 'openings': [], 'flattens': []}
        return [('open-short-soroswap', lambda: self.open_debt('open-short-soroswap')),
                ('unwind-flatten-soroswap', self.flatten_whole),
                ('unwind-flatten-residual', self.flatten_residual),
                ('setup-reopen-1', lambda: self.open_debt('setup-reopen-1')),
                ('setup-auction-1', self.open_auction),
                ('unwind-auction-soroswap', self.unwind_auction_bought),
                ('setup-restore-price', self.restore_xlm_price)]

    def distance(self, weights, snap):
        """execution.rs distance() at the test marks: sum over assets of |net value - equity x weight|, plus the USDC
        supply's distance to the yield limit."""
        h, equity = snap['holdings'], snap['equity']
        total = 0
        for sym in self.order:
            x = h[sym]
            net = math.floor((x['spot'] + x['supply'] + x['collateral']) * PRICE[sym]) - math.ceil(x['debt'] * PRICE[sym])
            total += abs(net - equity * weights[sym] // 10_000)
        trend = weights['AQUA'] + weights['XLM'] - 250
        return total + abs(h['USDC']['supply'] - equity * (9_500 - trend) * YIELD_BPS // 10**8)

    def open_debt(self, name):
        def actions():
            debt = self.equity() * 2 * SLICE_BPS // 10_000               # USDC value of the debt: 1% of equity, the two stage 1 opens
            borrow = int(Fraction(debt) / PRICE['XLM'])
            return [{'Collateral': [self.tokens['USDC'], str(2 * debt)]}, {'Borrow': [self.tokens['XLM'], str(borrow)]},
                    self.swap('soroswap', 'XLM', 'USDC', borrow), self.swap('soroswap', 'USDC', 'USTRY', 2 * debt)]
        # The buys leave the USTRY/USDC pair about 0.6% above the mark, so the USTRY leg filled below its minimum (99% of
        # the mark value) in attempt 1 (runs/flatten-attempt-1): the pairs are put back at the marks first.
        self.restore_prices()
        rec = self.execute(name, HEDGE, actions)
        tx = self.n.rpc('getTransaction', hash=rec['applied']['receipt']['hash'], xdrFormat='json')
        opening = {'row': name, 'target_published': self.last_target, 'target_hash': self.target_hash, 'weights': HEDGE,
                   'plan': rec['call']['args']['plan'], 'plan_events': [e for e in _events(tx) if {'symbol': 'plan'} in e['topics']],
                   'distance_before': self.distance(HEDGE, rec['state_before']), 'distance_after': self.distance(HEDGE, rec['state_after']),
                   'holdings_before': rec['state_before']['holdings'], 'holdings_after': rec['state_after']['holdings'],
                   'equity_before': rec['state_before']['equity'], 'equity_after': rec['state_after']['equity'],
                   'health_after': rec['state_after']['health']}
        self.flatten_record['openings'].append(opening)
        print('  opened', {k: opening[k] for k in ('distance_before', 'distance_after', 'equity_after')}, flush=True)
        return rec

    def pair_fill(self):
        """XLM out of the Soroswap XLM/USDC pair for `amount` USDC through the aggregator at the reserves now: the
        protocol fee off the input, the pair's 0.3% fee rounded up, then (net - fee) x r_out / (r_in + net - fee). The
        net x 997 / 1,000 form overstated the fill by 1 and 3 units in attempt 2 (runs/flatten-attempt-2)."""
        pair = self.stack['soroswap']['pairs']['XLM/USDC']['pair']
        r0, r1 = (int(x) for x in self.n.invoke(pair, 'get_reserves'))
        r_in, r_out = (r0, r1) if self.n.invoke(pair, 'token_0') == self.tokens['USDC'] else (r1, r0)

        def fill(amount):
            net = amount - amount * PROTOCOL_BPS // 10_000
            net -= -(-net * 3 // 1000)
            return net * r_out // (r_in + net)
        return fill

    def usdc_for(self, xlm, fill, cover):
        """The least USDC whose fill is at least `xlm` (cover), or the most whose fill is at most `xlm`."""
        lo, hi = 1, math.ceil(xlm * PRICE['XLM'] * 2) + 10
        while lo < hi:
            mid = (lo + hi) // 2
            if fill(mid) >= xlm:
                hi = mid
            else:
                lo = mid + 1
        return lo if cover or fill(lo) == xlm else lo - 1

    def flatten_sizing(self, name, want, cover):
        snap = self.snapshot()
        h = snap['holdings']
        fill = self.pair_fill()
        debt, spot = h['XLM']['debt'], h['XLM']['spot']
        amount = self.usdc_for(want(debt - spot), fill, cover)
        size = {'row': name, 'sizing_ledger': self.n.rpc('getLatestLedger')['sequence'], 'equity': snap['equity'], 'xlm_debt': debt,
                'spot_xlm': spot, 'shortfall_xlm': debt - spot, 'usdc_collateral': h['USDC']['collateral'], 'buy_back_usdc': amount,
                'buy_back_xlm_expected': fill(amount), 'max_leg_bps': self.config['max_leg_bps'],
                'max_leg_usdc': snap['equity'] * self.config['max_leg_bps'] // 10_000}
        self.flatten_record['flattens'].append(size)
        print('  sizing', size, flush=True)
        return size

    def flatten_whole(self):
        """As specified: the buy-back, Repay all, Release all. The buy-back is the least USDC whose fill reaches the middle
        of the range the build admits, shortfall + tolerance(shortfall) // 2, with tolerance(x) = floor(x x
        max_slippage_bps / 10,000) (design-stage-2.md 3.4; the build before it admits the shortfall alone, so there the
        tolerance read is applied to nothing: the run `flatten` sized at the shortfall)."""
        bps = self.config['max_slippage_bps']
        size = self.flatten_sizing('unwind-flatten-soroswap', lambda x: x + x * bps // 10_000 // 2, cover=True)
        tol = size['shortfall_xlm'] * bps // 10_000
        size.update(max_slippage_bps=bps, tolerance_xlm=tol, range_xlm=[size['shortfall_xlm'], size['shortfall_xlm'] + tol])
        t = self.tokens
        legs = [self.swap('soroswap', 'USDC', 'XLM', size['buy_back_usdc']), {'Repay': [t['XLM'], str(size['xlm_debt'] * 101 // 100)]},
                {'Release': [t['USDC'], str(size['usdc_collateral'] * 101 // 100)]}]
        try:
            rec = self.unwind('unwind-flatten-soroswap', legs, expect_error=True,
                              note='as specified: buy-back of the whole shortfall, Repay all, Release all (sent only if the simulation passes)')
        except RuleRevert as e:
            size['applied_error'] = str(e)
            print('  applied and failed:', e, flush=True)
            return
        receipt = (rec.get('applied') or {}).get('receipt')
        if receipt and receipt['status'] == 'SUCCESS':
            tx = self.n.rpc('getTransaction', hash=receipt['hash'], xdrFormat='json')
            repay = [e for e in _events(tx) if e['topics'][:1] == [{'symbol': 'repay'}]]
            repaid = int(repay[0]['data']['vec'][0]['i128'])         # the pool's repay event: underlying repaid, d-tokens burned
            spot_before, after = rec['state_before']['holdings']['XLM']['spot'], rec['state_after']['holdings']
            size.update(applied_ledger=receipt['ledger'], pool_repay_events=repay, debt_at_applied_ledger=repaid,
                        xlm_received=after['XLM']['spot'] - spot_before + repaid, xlm_spot_left=after['XLM']['spot'],
                        state_after={k: after[k] for k in ('XLM', 'USDC')}, health_after=rec['state_after']['health'])
            print('  flatten applied', {k: size[k] for k in ('debt_at_applied_ledger', 'xlm_received', 'xlm_spot_left')}, flush=True)
        return rec

    def flatten_residual(self):
        """The same legs with the buy-back 1 XLM short of the shortfall, the Repay exactly the XLM bought, and the
        collateral released down to 10 USDC (the pool's min_collateral is 5). Skipped when the whole flatten left no debt."""
        if self.positions()[0] == 0:
            print('  no debt left: unwind-flatten-residual skipped', flush=True)
            return
        size = self.flatten_sizing('unwind-flatten-residual', lambda x: x - S, cover=False)
        t = self.tokens
        legs = [self.swap('soroswap', 'USDC', 'XLM', size['buy_back_usdc']), {'Repay': [t['XLM'], str(size['buy_back_xlm_expected'])]},
                {'Release': [t['USDC'], str(size['usdc_collateral'] - 10 * S)]}]
        return self.unwind('unwind-flatten-residual', legs,
                           note='buy-back 1 XLM short of the shortfall, Repay of the XLM bought, Release of the collateral down to 10 USDC')

    def unwind_auction_bought(self):
        size = self.flatten_sizing('unwind-auction-soroswap', lambda x: x // 2, cover=False)
        t = self.tokens
        legs = [self.swap('soroswap', 'USDC', 'XLM', size['buy_back_usdc']), {'Repay': [t['XLM'], str(size['buy_back_xlm_expected'])]},
                {'Release': [t['USDC'], str(size['usdc_collateral'] // 4)]}]
        return self.unwind('unwind-auction-soroswap', legs,
                           note='auction open: buy-back of half the shortfall from spot USDC, Repay of the XLM bought, Release a quarter of the collateral')

    def exit_steps(self):
        """Stage 2 (D7-08), debt open: a withdraw from spot (1,000 USDC, as C1), one of spot + 100 USDC (100 released
        from collateral, as C1 after its drain), a refill deposit (1,100 USDC, so spot is back), then max_withdraw(root)
        and a withdraw of exactly the amount it returned, sent, with no price refresh in between."""
        def exact():
            n = self.n
            rec = self.row('max-withdraw', self.vault, 'max_withdraw', send=False, owner=n.root)
            value = int(n.invoke(self.vault, 'max_withdraw', owner=n.root))
            rec['value'] = self.rows[-1]['value'] = value
            exact = self.withdraw('max-withdraw-exact', value, refresh=False, note='a withdraw of exactly max_withdraw(root), sent')
            self.rows[-1]['value'] = value
            self.max_withdraw_check = {'max_withdraw_root': value, 'max_withdraw_root_at_exact_state_before': exact['state_before']['root_max_withdraw'],
                                       'exact_withdraw_status': exact['applied']['receipt']['status'], 'state_before': exact['state_before'],
                                       'state_after': exact['state_after']}
        return [('withdraw-spot', lambda: self.withdraw('withdraw-spot', 1_000 * S, note='paid from spot USDC, debt open')),
                ('withdraw-release', lambda: self.withdraw('withdraw-release', self.snapshot()['spot_usdc'] + 100 * S,
                                                           note='spot + 100 USDC: 100 released from collateral, debt open')),
                ('setup-refill', lambda: self.deposit('setup-refill', 1_100 * S)),
                ('max-withdraw-exact', exact)]

    def revision_steps(self):
        """The C1 scenario (the `default` variant of D7-01)."""
        steps = []
        steps.append(('setup-deposit', lambda: self.deposit('setup-deposit', DEPOSIT)))
        # Long state, one leg per execute: AQUA and XLM over Aquarius (the mainnet route), USTRY over Soroswap; then supply.
        steps.append(('setup-buy-aqua', lambda: self.execute('setup-buy-aqua', LONG, self.buy('aqua', 'AQUA', LONG['AQUA']))))
        steps.append(('setup-buy-ustry-1', lambda: self.execute('setup-buy-ustry-1', LONG, self.buy('soroswap', 'USTRY', LONG['USTRY'] // 2))))
        steps.append(('setup-buy-ustry-2', lambda: self.execute('setup-buy-ustry-2', LONG, self.buy('soroswap', 'USTRY', LONG['USTRY'] // 2))))
        steps.append(('setup-buy-xlm', lambda: self.execute('setup-buy-xlm', LONG, self.buy('aqua', 'XLM', LONG['XLM']))))
        steps.append(('setup-supply', lambda: self.execute('setup-supply', LONG, lambda: self.supply(LONG))))
        for i, venue in enumerate(['aqua', 'soroswap', 'aqua', 'sushi', 'comet']):
            name = 'open-first-aqua' if i == 0 else f'open-next-{venue}'
            steps.append((name, lambda name=name, venue=venue: self.open(name, venue)))
        for name, split in SPLITS.items():
            steps.append((f'open-{name}', lambda name=name, split=split: self.open(f'open-{name}', split)))
        steps += self.rule_steps()
        steps.append(('max-withdraw', self.max_withdraw))
        steps.append(('withdraw-spot', lambda: self.withdraw('withdraw-spot', 1_000 * S)))
        steps += self.dfx_steps()
        steps += self.release_steps()
        for venue in ['soroswap', 'aqua', 'sushi', 'comet']:
            steps.append((f'close-part-{venue}', lambda venue=venue: self.execute(f'close-part-{venue}', LONG, self.close_short(venue))))
        for name, split in SPLITS.items():
            steps.append((f'close-{name}', lambda name=name, split=split: self.execute(f'close-{name}', LONG, self.close_short(split))))
        steps.append(('close-last-aqua', lambda: self.execute('close-last-aqua', LONG, self.close_short('aqua', last=True))))
        return steps

    def open(self, name, venue, weights=SHORT):
        if not hasattr(self, 'slice_debt_usdc'):
            self.slice_debt_usdc = self.equity() * SLICE_BPS // 10_000
        return self.execute(name, weights, self.open_short(venue))

    def rule_steps(self):
        """Simulation only, with the short open: plans whose only leg is Collateral, or Release, each after its own
        published short target. Expected to fail (design: neither can pass the distance rule); recorded as they come."""
        def rule(name, actions):
            def step():
                rec = self.execute(name, SHORT, actions, send=False, expect_error=True,
                                   note='simulation only: a plan with this one leg')
                fig = rec['simulation']['figures']
                code = next((int(c.split('#')[1]) for c in fig['node_error_codes'] if c.startswith('Contract, #')), None)
                result = {'passes_in_simulation': fig['node_ok'], 'error_code': code, 'vault_error': VAULT_ERRORS.get(code),
                          'node_error': fig['node_error'], 'actions': rec['call']['args']['plan']['actions']}
                rec_row = self.rows[-1]
                rec_row['rule'] = result
                self.rule_rows[name] = result
                print('  ', name, result['passes_in_simulation'], code, VAULT_ERRORS.get(code), flush=True)
            return step
        t = self.tokens
        return [('rule-collateral-only', rule('rule-collateral-only', lambda: [{'Collateral': [t['USDC'], str(2 * self.slice_debt_usdc)]}])),
                ('rule-release-only', rule('rule-release-only', lambda: [{'Release': [t['USDC'], str(10 * S)]}]))]

    def max_withdraw(self):
        n = self.n
        rec = self.row('max-withdraw', self.vault, 'max_withdraw', send=False, owner=n.root)
        value = int(n.invoke(self.vault, 'max_withdraw', owner=n.root))
        rec['value'] = value
        self.rows[-1]['value'] = value
        exact = self.withdraw('max-withdraw-exact', value, send=False, expect_error=True,
                              note='simulation only: a withdraw of exactly max_withdraw(root)')
        self.rows[-1]['value'] = value
        self.rows[-1]['passes_in_simulation'] = exact['simulation']['figures']['node_ok']
        self.max_withdraw_check = {'max_withdraw_root': value, 'state': rec['state_before'],
                                   'exact_withdraw_passes_in_simulation': exact['simulation']['figures']['node_ok'],
                                   'exact_withdraw_error': exact['simulation']['figures']['node_error']}

    def dfx_steps(self):
        d, n = self.d, self.n
        return [
            ('dfx-deposit-first', lambda: self.dfx('dfx-deposit-first', defindex.deposit(n, d, 1_000 * S, True, self.user),
                                                   note='first deposit with invest: stays idle')),
            ('dfx-invest', lambda: self.dfx('dfx-invest', defindex.rebalance_invest(d, defindex.managed(n, d)['idle']))),
            ('dfx-deposit', lambda: self.dfx('dfx-deposit', defindex.deposit(n, d, 1_000 * S, True, self.user))),
            ('dfx-withdraw-spot', lambda: self.dfx('dfx-withdraw-spot', defindex.withdraw(n, d, self.user, amount=500 * S),
                                                   note='paid by the adapter from Etesia spot USDC')),
            ('dfx-unwind', lambda: self.dfx('dfx-unwind', defindex.rebalance_unwind(d, 300 * S))),
            ('dfx-rescue', self.rescue),
            ('setup-dfx-unpause', lambda: self.dfx('setup-dfx-unpause', {
                'contract': d['vault'], 'method': 'unpause_strategy', 'source': d['roles']['manager'],
                'args': {'strategy_address': d['adapter'], 'caller': d['role_addresses']['manager']}})),
            ('setup-dfx-reinvest', lambda: self.dfx('setup-dfx-reinvest', defindex.rebalance_invest(d, defindex.managed(n, d)['idle']))),
        ]

    def rescue(self):
        n, d = self.n, self.d
        balance, bound = defindex.adapter_balance(n, d), defindex.etesia_max_withdraw(n, d)
        assert balance <= bound, (balance, bound)
        return self.dfx('dfx-rescue', defindex.rescue(d), note=f'adapter balance {balance} <= max_withdraw(adapter) {bound}')

    def rescue_bound_row(self):
        n, d = self.n, self.d
        balance, bound = defindex.adapter_balance(n, d), defindex.etesia_max_withdraw(n, d)
        assert balance > bound, (balance, bound)
        rec = self.dfx('dfx-rescue-bound', defindex.rescue(d), expect_error=True,
                       note=f'adapter balance {balance} > max_withdraw(adapter) {bound}')
        self.rows[-1]['adapter_balance'], self.rows[-1]['etesia_max_withdraw_adapter'] = balance, bound
        self.rescue_bound = {'adapter_balance': balance, 'etesia_max_withdraw_adapter': bound,
                             'figures': rec['simulation']['figures'],
                             'simmem_last_events': rec['simulation']['simmem']['default'].get('last_diagnostic_events'),
                             'node_error': rec['simulation']['node_simulateTransaction'].get('error')}
        return rec

    def dfx_stage2_steps(self):
        """Stage 2 (D7-11), debt open: the C1 DeFindex rows on the release1 vault. After the reinvest, the executor's
        `adapter-harvest`; then spot USDC brought to 40 (`setup-drain`), so `dfx-withdraw-release` (80 USDC, idle 0)
        is paid 40 from spot and 40 released from collateral; then `dfx-rescue-bound`, which must revert as a whole with
        the DeFindex vault's StrategyWithdrawError (#142): a pass, or another error, stops the run."""
        n, d = self.n, self.d

        def drain():
            self.drained = self.snapshot()['spot_usdc'] - 40 * S
            return self.withdraw('setup-drain', self.drained, note='spot USDC brought to 40')

        def bound():
            rec = self.rescue_bound_row()
            fig = rec['simulation']['figures']
            if fig['node_ok'] or 'Contract, #142' not in fig['node_error_codes']:
                raise RuleRevert(f'dfx-rescue-bound: expected StrategyWithdrawError (#142), got {fig["node_error_codes"] or "a pass"}')
        return self.dfx_steps() + [
            ('adapter-harvest', self.harvest),
            ('setup-drain', drain),
            ('dfx-withdraw-release', lambda: self.dfx('dfx-withdraw-release', defindex.withdraw(n, d, self.user, amount=80 * S),
                                                      note='idle 0: the adapter withdraws 80 from Etesia, 40 from spot and 40 released')),
            ('dfx-rescue-bound', bound)]

    def harvest(self):
        """`harvest(from = executor, data = None)` on the adapter, sent; its applied HarvestEvent, and the vault's
        convert_to_assets(10^17) and (10^12) read just before and just after."""
        n, v = self.n, self.vault
        reads = lambda: {'convert_to_assets_1e17': int(n.invoke(v, 'convert_to_assets', shares=10**17)),
                         'convert_to_assets_1e12': int(n.invoke(v, 'convert_to_assets', shares=10**12)),
                         'latest_ledger': n.rpc('getLatestLedger')['sequence']}
        before = reads()
        rec = self.row('adapter-harvest', self.d['adapter'], 'harvest', from_=n.root)
        after = reads()
        tx = n.rpc('getTransaction', hash=rec['applied']['receipt']['hash'], xdrFormat='json')
        events = [e for e in _events(tx) if {'symbol': 'harvest'} in e.get('topics', [])]
        self.harvest_check = {'applied_ledger': rec['applied']['receipt']['ledger'], 'harvest_events': events,
                              'reads_before': before, 'reads_after': after}
        self.rows[-1]['harvest'] = self.harvest_check
        print('  harvest', json.dumps(self.harvest_check)[:600], flush=True)
        return rec

    def release_steps(self):
        n, d = self.n, self.d

        def drain():
            spot = self.snapshot()['spot_usdc']
            self.drained = spot - 300 * S
            return self.withdraw('setup-drain', self.drained, note='spot USDC brought to 300')

        return [
            ('setup-drain', drain),
            ('withdraw-release', lambda: self.withdraw('withdraw-release', self.snapshot()['spot_usdc'] + 100 * S,
                                                       note='spot + 100 USDC: 100 released from collateral')),
            ('dfx-withdraw-release', lambda: self.dfx('dfx-withdraw-release', defindex.withdraw(n, d, self.user, amount=80 * S),
                                                      note='idle 0: the adapter withdraws 80 from Etesia, spot 0: released')),
            ('dfx-rescue-bound', self.rescue_bound_row),
            ('setup-refill', lambda: self.deposit('setup-refill', self.drained + 1_100 * S)),
        ]

    def write_run(self, stopped=None):
        n = self.n
        if not hasattr(self, 'vault'):
            return
        record = {
            'label': 'Isolated local protocol-30 network; not Stellar Testnet or Mainnet', 'run_label': self.label, 'profile': self.profile,
            'node': n.info['name'], 'versions': n.info['versions'], 'settings': n.info.get('settings'),
            'script_sha256': {'measure.py': sha(__file__), 'stack.py': sha(HERE / 'stack.py'), 'stack_venues.py': sha(HERE / 'stack_venues.py'),
                              'venues.py': sha(HERE / 'venues.py'), 'defindex.py': sha(HERE / 'defindex.py'), 'common.py': sha(HERE / 'common.py'),
                              'simmem/check.py': sha(HERE / 'simmem/check.py'), 'simmem binary': sha(SIMMEM)},
            'wasm_sha256': {'build': str(self.build), 'build (SHA256SUMS)': sums(self.build), 'vault_used': {WASM: sha(self.build / WASM)},
                            'stack (fixtures/wasm)': self.stack['wasm_sha256'],
                            'venues': {k: v['code'] for k, v in self.venues['venues'].items()},
                            'defindex': self.d['code'] if self.d else None},
            'addresses': {'vault': self.vault, 'provider': self.provider, 'tokens': self.tokens, 'blend_pool': self.pool,
                          'blend_oracle': self.stack['blend_oracle']['contract'], 'aggregator': self.stack['aggregator']['contract'],
                          'feed_a': self.stack['feeds']['A']['contract'], 'soroswap_pairs': {k: v['pair'] for k, v in self.stack['soroswap']['pairs'].items()},
                          'venues': {k: {p: x['address'] for p, x in v['pools'].items()} for k, v in self.venues['venues'].items()},
                          'aqua_router': self.venues['venues']['Aqua']['router'], 'payee': self.payee,
                          'defindex': {k: self.d[k] for k in ('factory', 'vault', 'adapter', 'role_addresses')} if self.d else None,
                          'defindex_user': n.address(self.user) if self.d else None},
            'config': self.config,
            'scenario': {'deposit': DEPOSIT, 'yield_bps': YIELD_BPS, 'slice_bps': SLICE_BPS,
                         **({'long': LONG1, 'hedge': HEDGE, 'buys_bps': {'AQUA': 1000, 'USTRY': 3000, 'XLM': 500}} if self.profile == 'release1'
                            else {'long': LONG, 'short': SHORT}),
                         'exits': self.exits, 'dfx': self.with_dfx and self.profile == 'release1', 'killswitch': self.killswitch, 'flatten': self.flatten_variant, 'slice_debt_usdc': getattr(self, 'slice_debt_usdc', None), 'swap_minimum': '99% of the input value at the marks + 1 unit'},
            'limits_mainnet': {'instructions': 400_000_000, 'memory_bytes': 41_943_040, 'disk_read_entries': 200, 'write_entries': 200,
                               'footprint_entries': 400, 'disk_read_bytes': 200_000, 'write_bytes': 132_096, 'contract_event_bytes': 16_384,
                               'transaction_bytes': 132_096},
            'unmeasured_transactions': self.unmeasured,
            'harvest': getattr(self, 'harvest_check', None), 'price_moves': self.price_moves or None,
            'auctions': getattr(self, 'auctions', None), 'flatten_size': getattr(self, 'flatten_size', None), 'flatten_variant': getattr(self, 'flatten_record', None), 'rule_rows': self.rule_rows or None, 'max_withdraw': getattr(self, 'max_withdraw_check', None), 'rescue_bound': getattr(self, 'rescue_bound', None),
            'stopped': stopped, 'rows': self.rows}
        (self.out / 'run.json').write_text(json.dumps(record, indent=1) + '\n')


def main():
    p = argparse.ArgumentParser()
    p.add_argument('node')
    p.add_argument('--profile', choices=PROFILES, required=True)
    p.add_argument('--build', default=BUILD, help='build folder with SHA256SUMS, relative to the vault worktree (default %(default)s)')
    p.add_argument('--rows', nargs='*')
    p.add_argument('--label', default=time.strftime('%Y%m%d-%H%M'))
    p.add_argument('--exits', action='store_true', help='release1: the stage 2 exit rows after close-part-soroswap')
    p.add_argument('--dfx', action='store_true', help='release1: the stage 2 DeFindex rows after close-part-soroswap')
    p.add_argument('--killswitch', action='store_true', help='release1: the stage 2 D7-10 rows after close-part-soroswap')
    p.add_argument('--flatten', action='store_true', help='release1: no XLM buy, debt above spot XLM, the full flatten (Run.flatten_steps)')
    p.add_argument('--out', help='run folder (default EVIDENCE/runs/<label>/<profile>)')
    a = p.parse_args()
    assert not (a.exits or a.dfx or a.killswitch or a.flatten) or a.profile == 'release1'
    assert a.exits + a.dfx + a.killswitch + a.flatten <= 1
    run = Run(a.node, a.profile, a.build, a.label, a.exits, a.out, a.dfx, a.killswitch, a.flatten)
    stopped = None
    try:
        run.deploy()
        run.scenario(a.rows)
    except RuleRevert as e:
        stopped = f'rule revert: {e}'
        print('RULE REVERT', e, flush=True)
    finally:
        if run.price_moves:
            run.restore_xlm_price()
        run.write_run(stopped)
        print('wrote', run.out / 'run.json', flush=True)
    sys.exit(1 if stopped else 0)


if __name__ == '__main__':
    main()
