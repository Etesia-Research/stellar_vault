#!/usr/bin/env python3
"""D7-01 harness: the core dependency stack on one fresh local node (prototype-design.md section 3).

usage: stack.py <node name>        # node started with node.py start <name> --offset N

Deploys, from the pinned mainnet code: six SAC assets; Reflector feed A (base USDC) and feed B (base USD) with
the mainnet feeds' asset lists; Blend's oracle-aggregator over feed B as the mainnet pool's oracle is configured;
the Blend backstop (Comet BLND:USDC 80:20 token), pool factory (fetched from mainnet, wasm-extra/sources.json) and pool with the
mainnet pool config and the three mainnet reserves at their indices; Soroswap with three pairs; aggregator v3.
Brings the pool to status 0, seeds the reserves from a lender, proves a borrow and one aggregator swap.
Writes <node data>/stack.json and the receipts to the evidence folder (stack-core-check.json).

    from stack import refresh_prices, set_aqua_router
    stack = json.loads((n.data / 'stack.json').read_text())
    refresh_prices(n, stack)          # every scenario, first: a round on both feeds at the current 300 s grid point
"""
import hashlib
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from common import Node, ROOT  # noqa: E402

FIXTURES = HERE.parents[1] / 'fixtures/wasm'
EVIDENCE = Path('/home/dev/workspace/doc/t3-sessions/handoff-07/d7-05-harness')
FEEDS = json.loads((HERE / 'mainnet-feeds.json').read_text())
MAINNET = '/home/dev/workspace/.worktrees/doc-t3-02/doc/evidence/d7-19-mainnet-fact-sheet-2026-12-09/'  # 04-blend-pool.json, 03-aggregator-venues.json
S = 10**7  # every asset has 7 decimals
P = 10**14  # Reflector prices carry 14 decimals
RESOLUTION = 300
# Feed A (base USDC): prices in USDC. Feed B (base USD): what the Blend oracle reads. USDC is 1 USD so that the two agree.
PRICES_A = {'XLM': 125 * P // 1000, 'AQUA': 2 * P // 10_000, 'USTRY': 105 * P // 100}
PRICES_B = {'XLM': 125 * P // 1000, 'USDC': P, 'EURC': 108 * P // 100}
FILLER_PRICE = P  # the mainnet assets that are not ours keep their place and get a constant price
# Feed A keys our contracts replace (mainnet index), feed B symbols the Blend oracle maps our contracts to.
FEED_A_INDEX = {'AQUA': 1, 'XLM': 7, 'USTRY': 13}
# Blend pool, mainnet (04-blend-pool.json, ledger 65,910,374): config and the three reserves in index order.
POOL_NAME = 'Fixed v2.1'
POOL_CONFIG = {'bstop_rate': 2_000_000, 'max_positions': 6, 'min_collateral': 50_000_000}
RESERVES = [  # (symbol, mainnet ReserveConfig); the third is EURC on mainnet
    ('XLM', {'index': 0, 'decimals': 7, 'c_factor': 7_500_000, 'l_factor': 7_500_000, 'util': 4_000_000, 'max_util': 7_000_000,
             'r_base': 100_000, 'r_one': 300_000, 'r_two': 3_000_000, 'r_three': 50_000_000, 'reactivity': 50,
             'supply_cap': '100000000000000000', 'enabled': True}),
    ('USDC', {'index': 1, 'decimals': 7, 'c_factor': 9_500_000, 'l_factor': 9_500_000, 'util': 8_000_000, 'max_util': 9_000_000,
              'r_base': 300_000, 'r_one': 400_000, 'r_two': 1_200_000, 'r_three': 50_000_000, 'reactivity': 20,
              'supply_cap': '10000000000000000', 'enabled': True}),
    ('EURC', {'index': 2, 'decimals': 7, 'c_factor': 9_500_000, 'l_factor': 9_500_000, 'util': 8_000_000, 'max_util': 9_000_000,
              'r_base': 300_000, 'r_one': 400_000, 'r_two': 1_200_000, 'r_three': 50_000_000, 'reactivity': 20,
              'supply_cap': '10000000000000000', 'enabled': True}),
]
ORACLE = {'decimals': 7, 'max_age': 900, 'max_dev': {'XLM': 60, 'USDC': 20, 'EURC': 20}}  # mainnet oracle-aggregator
# The mainnet pool's backstop share (ledger 65,910,375): 7,586,395 BLND and 7,420.99 USDC; the Comet holds 7,635,972 / 7,469.
COMET_BALANCES = {'BLND': 7_635_972 * S, 'USDC': 7_469 * S}
# Lender's supply (as collateral) and borrow per reserve, whole tokens: the mainnet totals rounded (fact sheet, Blend pool).
LENDER = {'XLM': (2_778_069, 153_771), 'USDC': (112_804, 91_220), 'EURC': (44_999, 38_074)}
SOROSWAP_USDC_DEPTH = 10_000_000 * S  # a side; the other side at the feed-A price
PROTOCOL_BPS, MIN_PARTNER_BPS = 10, 25  # aggregator config() on mainnet
SUPPLY_COLLATERAL, WITHDRAW_COLLATERAL, BORROW, REPAY = 2, 3, 4, 5


def checked_wasm():
    """{file: sha256} of every WASM in fixtures/wasm, each checked against its SHA256SUMS."""
    out = {}
    for line in (FIXTURES / 'SHA256SUMS').read_text().split('\n'):
        if line.strip():
            digest, name = line.split()
            actual = hashlib.sha256((FIXTURES / name).read_bytes()).hexdigest()
            assert actual == digest, f'{FIXTURES / name}: {actual} != SHA256SUMS {digest}'
            out[name] = digest
    return out


def mask(indices):
    """Reflector update mask: bit i % 8 of byte i // 8 set for each priced asset index (oracle/src/mapping.rs)."""
    m = bytearray(max(indices) // 8 + 1)
    for i in indices:
        m[i // 8] |= 1 << (i % 8)
    return m.hex()


def round_update(feed):
    indices = sorted(int(i) for i in feed['prices'])  # keys are strings, as in stack.json
    return {'mask': mask(indices), 'prices': [str(feed['prices'][str(i)]) for i in indices]}


def refresh_prices(n, stack):
    """Write a round on both feeds at the current 300 s grid point, and at the point before it if that is newer than
    the feed's last round: the Blend oracle (max_dev) needs a second price within max_age / resolution = 3 rounds of
    the newest. Reflector refuses a timestamp at or below its last one, so a point already written is skipped.
    Returns {feed: [timestamps written]}."""
    grid = n.now() // RESOLUTION * RESOLUTION
    written = {}
    for name in ('A', 'B'):
        feed = stack['feeds'][name]
        last = int(n.invoke(feed['contract'], 'last_timestamp'))
        written[name] = [t for t in (grid - RESOLUTION, grid) if t > last]
        for t in written[name]:
            n.invoke(feed['contract'], 'set_price', updates=round_update(feed), timestamp=t * 1000)
    return written


def set_aqua_router(n, stack, address):
    """Point the aggregator's Aquarius router at `address` (set_routers keeps the Soroswap router); rewrites stack.json."""
    n.invoke(stack['aggregator']['contract'], 'set_routers', soroswap_router=stack['soroswap']['router'], aqua_router=address)
    stack['aggregator']['config'] = n.invoke(stack['aggregator']['contract'], 'config')
    assert stack['aggregator']['config']['aqua_router'] == address
    (n.data / 'stack.json').write_text(json.dumps(stack, indent=1) + '\n')


def sac(n, asset):
    return n.command(['contract', 'asset', 'deploy', '--asset', asset, '--source', ROOT, '--network', 'local']).splitlines()[-1]


def trust_and_fund(n, identity, address, tokens, amounts):
    for symbol, amount in amounts.items():
        if symbol != 'XLM':
            n.command(['tx', 'new', 'change-trust', '--source', identity, '--line', f'{symbol}:{n.root}', '--network', 'local'])
            n.invoke(tokens[symbol], 'transfer', from_=n.root, to=address, amount=amount)  # from the issuer: minted


def submitted(n, pool, identity, address, requests):
    """One pool submit from `identity` (from = spender = to); its receipt, asserted successful."""
    sent = n.send(pool, 'submit', _source=identity, from_=address, spender=address, to=address,
                  requests=[{'request_type': t, 'address': a, 'amount': str(x)} for t, a, x in requests])
    assert sent['returncode'] == 0 and sent['hash'], sent['stderr'][-3000:]
    r = n.receipt(sent['hash'])
    assert r['status'] == 'SUCCESS', r['status']
    return r


def deploy_core(n):
    wasm = checked_wasm()
    root = n.root
    stack = {'node': n.info['name'], 'rpc_url': n.url, 'root': root, 'wasm_sha256': {}, 'label': n.info['label']}

    def use(name):
        stack['wasm_sha256'][name] = wasm[name]
        return FIXTURES / name

    # (1) Assets: SACs issued by root, XLM native.
    tokens = {s: sac(n, 'native' if s == 'XLM' else f'{s}:{root}') for s in ('USDC', 'XLM', 'AQUA', 'USTRY', 'BLND', 'EURC')}
    stack['tokens'] = tokens
    stack['identities'] = {}
    print('tokens', tokens, flush=True)

    # (2) Feeds. Each is the mainnet feed's asset list in its order, with our contracts at the indices of XLM, AQUA and
    # USTRY on feed A; feed B is the external feed's list (Other symbols) as it is. Prices on the indices the mainnet feed
    # priced in its last round, plus ours.
    reflector = use('reflector_mainnet_25fc3060.wasm')
    stack['feeds'] = {}
    for name in ('A', 'B'):
        m = FEEDS[name]
        assets = list(m['assets'])
        prices = {str(i): FILLER_PRICE for i in m['published']}
        if name == 'A':
            base = {'Stellar': tokens['USDC']}
            for symbol, i in FEED_A_INDEX.items():
                assets[i] = {'Stellar': tokens[symbol]}
                prices[str(i)] = PRICES_A[symbol]
        else:
            base = {'Other': 'USD'}
            for symbol, price in PRICES_B.items():
                prices[str(assets.index({'Other': symbol}))] = price
        contract = n.deploy(reflector)
        # fee_config None: the local network has no XRF token. config() sets every asset's expiration to now + 180 days
        # (pulse-contract INITIAL_EXPIRATION_PERIOD) whatever the fee config; set_price and the read path never check it.
        n.invoke(contract, 'config', config={'admin': root, 'assets': assets, 'base_asset': base, 'cache_size': m['cache_size'],
                                             'decimals': m['decimals'], 'fee_config': 'None',
                                             'history_retention_period': m['history_retention_ms'], 'resolution': m['resolution_ms']})
        assert n.invoke(contract, 'resolution') == RESOLUTION and n.invoke(contract, 'decimals') == 14
        stack['feeds'][name] = {'contract': contract, 'mainnet_contract': m['mainnet_contract'], 'base': base, 'decimals': 14,
                                'resolution': RESOLUTION, 'cache_size': m['cache_size'], 'history_retention_ms': m['history_retention_ms'],
                                'fee_config': 'None', 'asset_count': len(assets), 'assets': assets, 'prices': prices}
    stack['refreshed'] = [refresh_prices(n, stack)]
    feed_a, feed_b = stack['feeds']['A']['contract'], stack['feeds']['B']['contract']
    stack['feeds']['A']['ours'] = {s: {'index': i, 'lastprice': n.invoke(feed_a, 'lastprice', asset={'Stellar': tokens[s]}),
                                       'expires': n.invoke(feed_a, 'expires', asset={'Stellar': tokens[s]})} for s, i in FEED_A_INDEX.items()}
    stack['feeds']['B']['ours'] = {s: {'index': stack['feeds']['B']['assets'].index({'Other': s}),
                                       'lastprice': n.invoke(feed_b, 'lastprice', asset={'Other': s}),
                                       'expires': n.invoke(feed_b, 'expires', asset={'Other': s})} for s in PRICES_B}
    print('feeds', feed_a, feed_b, flush=True)

    # (3) Blend oracle-aggregator over feed B, as the mainnet one: base USD, 7 decimals, max age 900 s, one oracle,
    # each token contract mapped to its Other symbol with the mainnet max_dev.
    oracle = n.deploy(use('blend_oracle_41df0489.wasm'), admin=root, base={'Other': 'USD'}, decimals=ORACLE['decimals'], max_age=ORACLE['max_age'])
    n.invoke(oracle, 'add_oracle', oracle_id=feed_b)
    for symbol in ('XLM', 'USDC', 'EURC'):
        n.invoke(oracle, 'add_asset', asset={'Stellar': tokens[symbol]}, oracle_id=feed_b, oracle_asset={'Other': symbol},
                 max_dev=ORACLE['max_dev'][symbol])
    stack['blend_oracle'] = {'contract': oracle, 'oracles': n.invoke(oracle, 'oracles'), 'asset_configs': n.invoke(oracle, 'asset_configs'),
                             'max_age': n.invoke(oracle, 'max_age'), 'decimals': n.invoke(oracle, 'decimals'), 'base': n.invoke(oracle, 'base'),
                             'lastprice': {s: n.invoke(oracle, 'lastprice', asset={'Stellar': tokens[s]}) for s in ('XLM', 'USDC', 'EURC')}}
    print('blend oracle', oracle, stack['blend_oracle']['lastprice'], flush=True)

    # (4) Backstop token (Comet BLND:USDC 80:20, mainnet code and fee), backstop, pool factory, pool. The backstop and
    # the factory name each other: the factory's address is derived from its salt first.
    comet = n.deploy(use('comet_pool_d735c339.wasm'))
    n.invoke(comet, 'init', controller=root, tokens=[tokens['BLND'], tokens['USDC']], weights=['8000000', '2000000'],
             balances=[str(COMET_BALANCES['BLND']), str(COMET_BALANCES['USDC'])], swap_fee='30000')
    salt = hashlib.sha256(b'd7-01 blend pool factory').hexdigest()
    factory = n.command(['contract', 'id', 'wasm', '--salt', salt, '--source', ROOT, '--network', 'local'])
    # The emitter is root: only distribute and drop call it, and no harness path does (no emissions).
    backstop = n.deploy(use('blend_backstop_c1f4502a.wasm'), backstop_token=comet, emitter=root, blnd_token=tokens['BLND'],
                        usdc_token=tokens['USDC'], pool_factory=factory, drop_list=[])
    pool_hash = n.upload(use('blend_pool_a41fc53d.wasm'))
    assert pool_hash == wasm['blend_pool_a41fc53d.wasm']
    deployed = n.command(['contract', 'deploy', '--wasm', str(use('blend_pool_factory_31328050.wasm')), '--salt', salt, '--source', ROOT,
                          '--network', 'local', '--', '--pool-init-meta',
                          json.dumps({'backstop': backstop, 'blnd_id': tokens['BLND'], 'pool_hash': pool_hash})]).splitlines()[-1]
    assert deployed == factory, (deployed, factory)
    pool = n.invoke(factory, 'deploy', admin=root, name=POOL_NAME, salt=hashlib.sha256(b'd7-01 blend pool').hexdigest(), oracle=oracle,
                    backstop_take_rate=POOL_CONFIG['bstop_rate'], max_positions=POOL_CONFIG['max_positions'],
                    min_collateral=POOL_CONFIG['min_collateral'])
    assert n.invoke(factory, 'is_pool', pool_address=pool) is True
    # Status 6 (setup): queue_set_reserve has no timelock; set_reserve gives indices in call order.
    for symbol, config in RESERVES:
        n.invoke(pool, 'queue_set_reserve', asset=tokens[symbol], metadata=config)
        assert n.invoke(pool, 'set_reserve', asset=tokens[symbol]) == config['index']
    # Backstop: every LP token root holds goes to the pool's backstop (the first deposit runs the factory's is_pool).
    lp = int(n.invoke(comet, 'balance', id=root))
    n.invoke(backstop, 'deposit', from_=root, pool_address=pool, amount=lp)
    pool_data = n.invoke(backstop, 'pool_data', pool=pool)
    blnd, usdc = int(pool_data['blnd']) // S, int(pool_data['usdc']) // S
    threshold = min(blnd**4 * usdc * S, 2**127 - 1) // 10**25  # pool/src/pool/status.rs:129-148 (saturating)
    assert threshold >= S and int(pool_data['q4w_pct']) < 5_000_000
    n.invoke(pool, 'set_status', pool_status=0)
    status = n.invoke(pool, 'get_config')['status']
    assert status == 0
    stack['blend'] = {'pool': pool, 'name': POOL_NAME, 'backstop': backstop, 'backstop_token': comet, 'pool_factory': factory,
                      'pool_factory_salt': salt, 'emitter': root, 'pool_hash': pool_hash, 'config': n.invoke(pool, 'get_config'),
                      'reserve_list': n.invoke(pool, 'get_reserve_list'), 'reserve_configs': {s: c for s, c in RESERVES},
                      'backstop_deposit_lp': str(lp), 'backstop_pool_data': pool_data,
                      'status_rule': {'rule': 'set_status(0) by the admin needs calc_pool_backstop_threshold >= 1e7 and q4w_pct < 50% '
                                              '(pool/src/pool/status.rs:80-90); threshold = floor(blnd)^4 * floor(usdc) * 1e7 / 100k^5 '
                                              'over the pool\'s share of the backstop (status.rs:129-148)',
                                      'blnd_whole': blnd, 'usdc_whole': usdc, 'threshold_7dp': str(threshold), 'q4w_pct': pool_data['q4w_pct'],
                                      'status': status}}
    print('blend pool', pool, 'status', status, flush=True)

    # Lender: supplies each reserve as collateral and borrows from each, so every reserve has liquidity and utilisation.
    lender = n.new_identity('lender')
    stack['identities']['lender'] = lender
    trust_and_fund(n, 'lender', lender, tokens, {s: x * S for s, (x, _) in LENDER.items()})
    refresh_prices(n, stack)
    requests = [(SUPPLY_COLLATERAL, tokens[s], x * S) for s, (x, _) in LENDER.items()] + [(BORROW, tokens[s], y * S) for s, (_, y) in LENDER.items()]
    stack['blend']['lender_submit'] = summary(submitted(n, pool, 'lender', lender, requests))
    stack['blend']['reserves'] = {s: n.invoke(pool, 'get_reserve', asset=tokens[s]) for s, _ in RESERVES}
    for s, r in stack['blend']['reserves'].items():
        d = r['data']
        r['utilisation_7dp'] = -(-int(d['d_supply']) * int(d['d_rate']) // 10**12 * S // (int(d['b_supply']) * int(d['b_rate']) // 10**12))
    print('reserves', {s: r['utilisation_7dp'] for s, r in stack['blend']['reserves'].items()}, flush=True)

    # (6) Soroswap: pinned factory, router, pair; three pairs at the feed-A prices, 10M USDC a side.
    pair_hash = n.upload(use('soroswap_pair.wasm'))
    sfactory = n.deploy(use('soroswap_factory.wasm'))
    n.invoke(sfactory, 'initialize', setter=root, pair_wasm_hash=pair_hash)
    router = n.deploy(use('soroswap_router.wasm'))
    n.invoke(router, 'initialize', factory=sfactory)
    pairs = {}
    for symbol in ('XLM', 'AQUA', 'USTRY'):
        other = SOROSWAP_USDC_DEPTH * P // PRICES_A[symbol]
        n.invoke(router, 'add_liquidity', token_a=tokens[symbol], token_b=tokens['USDC'], amount_a_desired=other,
                 amount_b_desired=SOROSWAP_USDC_DEPTH, amount_a_min=0, amount_b_min=0, to=root, deadline=n.now() + 3600)
        pair = n.invoke(sfactory, 'get_pair', token_a=tokens[symbol], token_b=tokens['USDC'])
        pairs[f'{symbol}/USDC'] = {'pair': pair, 'reserves': {s: str(n.invoke(tokens[s], 'balance', id=pair)) for s in (symbol, 'USDC')}}
    stack['soroswap'] = {'factory': sfactory, 'router': router, 'pair_wasm_hash': pair_hash, 'pairs': pairs}
    print('soroswap', router, flush=True)

    # (7) Aggregator v3. The treasury is a contract address, as on mainnet, so a fee writes a contract balance entry: an
    # uninitialised instance of the pinned Soroswap factory code that nothing calls. The Aquarius router is a placeholder
    # (root) until venues.py calls set_aqua_router.
    treasury = n.command(['contract', 'deploy', '--wasm', str(use('soroswap_factory.wasm')), '--salt',
                          hashlib.sha256(b'd7-01 aggregator treasury').hexdigest(), '--source', ROOT, '--network', 'local']).splitlines()[-1]
    aggregator = n.deploy(use('soroswap_aggregator_v3_72138d72.wasm'), admin=root, treasury=treasury, protocol_bps=PROTOCOL_BPS,
                          min_partner_bps=MIN_PARTNER_BPS, soroswap_router=router, aqua_router=root)
    stack['aggregator'] = {'contract': aggregator, 'treasury': treasury, 'treasury_note': 'uninitialised soroswap_factory.wasm instance; '
                           'only receives fees', 'aqua_router_placeholder': root, 'config': n.invoke(aggregator, 'config')}
    print('aggregator', aggregator, flush=True)

    stack['checks'] = check_core(n, stack)
    return stack


def summary(r):
    return {k: r[k] for k in ('hash', 'status', 'ledger', 'envelope_bytes', 'fee_charged', 'declared', 'core_metrics', 'calls')}


def check_core(n, stack):
    """Step 5: a plain identity posts USDC collateral, borrows XLM, repays, withdraws (one submit each).
    Step 7: a plain identity swaps 1,000 USDC for XLM through the aggregator over the Soroswap pair.
    Returns the full receipts (Node.receipt)."""
    tokens, pool = stack['tokens'], stack['blend']['pool']
    borrower = n.new_identity('borrower')
    swapper = n.new_identity('swapper')
    stack['identities'].update(borrower=borrower, swapper=swapper)
    collateral, borrow = 1_000 * S, 4_000 * S  # health = 950 / (500 / 0.75) = 1.425
    trust_and_fund(n, 'borrower', borrower, tokens, {'USDC': collateral})
    trust_and_fund(n, 'swapper', swapper, tokens, {'USDC': 1_000 * S})
    refresh_prices(n, stack)
    out = {'borrow': {}, 'swap': {}}
    out['borrow']['supply_collateral'] = submitted(n, pool, 'borrower', borrower, [(SUPPLY_COLLATERAL, tokens['USDC'], collateral)])
    out['borrow']['borrow'] = submitted(n, pool, 'borrower', borrower, [(BORROW, tokens['XLM'], borrow)])
    out['borrow']['positions_open'] = n.invoke(pool, 'get_positions', address=borrower)
    out['borrow']['repay'] = submitted(n, pool, 'borrower', borrower, [(REPAY, tokens['XLM'], borrow + 10 * S)])  # excess is refunded
    out['borrow']['withdraw_collateral'] = submitted(n, pool, 'borrower', borrower, [(WITHDRAW_COLLATERAL, tokens['USDC'], collateral + S)])  # capped
    out['borrow']['positions_closed'] = n.invoke(pool, 'get_positions', address=borrower)
    assert not any(out['borrow']['positions_closed'].values()), out['borrow']['positions_closed']

    pair = stack['soroswap']['pairs']['XLM/USDC']['pair']
    amount = 1_000 * S
    net = amount - amount * PROTOCOL_BPS // 10_000
    r_in, r_out = (int(n.invoke(tokens[s], 'balance', id=pair)) for s in ('USDC', 'XLM'))
    expected = r_out * net * 997 // (r_in * 1000 + net * 997)
    before = int(n.invoke(tokens['XLM'], 'balance', id=swapper))
    sent = n.send(stack['aggregator']['contract'], 'swap_exact_in', _source='swapper', user=swapper, token_in=tokens['USDC'], amount_in=amount,
                  token_out=tokens['XLM'], min_out=expected * 99 // 100,
                  routes=[{'amount_in': str(net), 'hops': [{'Soroswap': {'pair': pair, 'token_in': tokens['USDC'], 'token_out': tokens['XLM']}}]}])
    assert sent['returncode'] == 0 and sent['hash'], sent['stderr'][-3000:]
    out['swap']['swap_exact_in'] = n.receipt(sent['hash'])
    assert out['swap']['swap_exact_in']['status'] == 'SUCCESS'
    out['swap']['amount_in'], out['swap']['route_amount_in'], out['swap']['expected_out'] = amount, net, expected
    out['swap']['returned'] = sent['stdout']
    out['swap']['xlm_balance_change_net_of_tx_fee'] = int(n.invoke(tokens['XLM'], 'balance', id=swapper)) - before
    # Impact of this 1,000 USDC trade against the pair's mid price, bps (fee excluded).
    out['swap']['impact_bps_ex_fee'] = round((1 - expected / (net * 997 / 1000 * r_out / r_in)) * 10_000, 3)
    return out


if __name__ == '__main__':
    n = Node(sys.argv[1])
    stack = deploy_core(n)
    checks = stack.pop('checks')
    stack['checks'] = {'borrow': {k: summary(v) if isinstance(v, dict) and 'hash' in v else v for k, v in checks['borrow'].items()},
                       'swap': {k: summary(v) if isinstance(v, dict) and 'hash' in v else v for k, v in checks['swap'].items()}}
    (n.data / 'stack.json').write_text(json.dumps(stack, indent=1) + '\n')
    EVIDENCE.mkdir(parents=True, exist_ok=True)
    (EVIDENCE / 'stack-core-check.json').write_text(json.dumps({
        'label': n.info['label'], 'node': n.info['name'], 'versions': n.info['versions'], 'settings': n.info['settings'],
        'script_sha256': hashlib.sha256(Path(__file__).read_bytes()).hexdigest(), 'wasm_sha256': stack['wasm_sha256'],
        'addresses': {'tokens': stack['tokens'], 'pool': stack['blend']['pool'], 'aggregator': stack['aggregator']['contract'],
                      'soroswap_router': stack['soroswap']['router'], 'identities': stack['identities']},
        'pool_status': stack['blend']['config']['status'], 'receipts': checks}, indent=1) + '\n')
    print('wrote', n.data / 'stack.json', 'and', EVIDENCE / 'stack-core-check.json', flush=True)
