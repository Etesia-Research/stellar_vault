"""Swap venues of the D7-01 harness: Aquarius, SushiSwap V3 and Comet from the pinned mainnet code, seeded by the root.

    import sys; sys.path.insert(0, '/home/dev/workspace/.worktrees/vault-t3-03/tools/d7-01-harness')
    from common import Node
    import venues
    n = Node('a')
    tokens = {'USDC': ..., 'XLM': ..., 'AQUA': ...}            # SAC addresses
    prices = {'USDC': 1, 'XLM': '0.125', 'AQUA': '0.0002'}      # in USDC (USDC may be left out)
    aqua = venues.deploy_aquarius(n, tokens, prices)
    sushi = venues.deploy_sushi(n, tokens, prices)
    comet = venues.deploy_comet(n, tokens, prices)
    venues.hop('Aqua', aqua, 'USDC', 'XLM')                     # one `Hop` value, CLI JSON
    venues.allow('Aqua', aqua)                                  # what a vault allowlist needs

Every pool holds DEPTH_USDC of USDC and the same value of the other token at the given price (Comet: USDC at 20% of
the pool's value, as the mainnet Comet pool). All 7-decimal tokens. Code: `fixtures/wasm/` (pinned; the Aquarius
auxiliary code is fetched from mainnet, see wasm-venues/SOURCES.md).
"""
import base64
from fractions import Fraction
import hashlib
import json
from math import isqrt
from pathlib import Path
import re
import subprocess

from common import arguments
from node import CLI, VAULT

HERE = Path(__file__).resolve().parent
PINNED = VAULT / 'fixtures/wasm'
DEPTH_USDC = 10_000_000
UNIT = 10**7
LEEWAY = 1_000_000
CODE = {
    'aqua_router': PINNED / 'aqua_router_b369fb31.wasm',
    'aqua_pool': PINNED / 'aqua_pool_ba2e2579.wasm',
    'aqua_lp_token': PINNED / 'aqua_lp_token_72eb5d52.wasm',
    'aqua_plane': PINNED / 'aqua_plane_bca81fb6.wasm',
    'aqua_config_storage': PINNED / 'aqua_config_storage_497976cf.wasm',
    'aqua_liquidity_calculator': PINNED / 'aqua_liquidity_calculator_357cead0.wasm',
    'aqua_boost_feed': PINNED / 'aqua_boost_feed_3f605ed5.wasm',
    'sushi_factory': PINNED / 'sushi_factory_9f94c577.wasm',
    'sushi_pool': PINNED / 'sushi_pool_003710b3.wasm',
    'comet_pool': PINNED / 'comet_pool_d735c339.wasm',
}
# Aquarius pools: (other token, fee in bps). XLM/USDC at 10 bps is the mainnet route's pool (`CA6PUJLB…CJBE`).
AQUA_POOLS = (('XLM', 10), ('AQUA', 30))
SUSHI_FEE = 3000          # hundredths of a bp, as the mainnet XLM/USDC pool `CCR2CH4G…H2MQ`; tick spacing 60
SUSHI_PROTOCOL_FEE = 4    # mainnet factory `get_protocol_fee_0/1`
COMET_WEIGHTS = {'XLM': 8_000_000, 'USDC': 2_000_000}   # mainnet `CASYAKK3…MIHE`: BLND 0.8, USDC 0.2 (1e7 scale)
COMET_SWAP_FEE = 30_000   # mainnet `CASYAKK3…MIHE` SwapFee, 1e7 scale = 0.3%


def code_hash(name):
    return hashlib.sha256(CODE[name].read_bytes()).hexdigest()


def address_key(address):
    """Soroban `Address` order (ScAddress: accounts before contracts, then the 32 bytes)."""
    return ({'G': 0, 'C': 1}[address[0]], base64.b32decode(address)[1:33])


def sorted_addresses(addresses):
    return sorted(addresses, key=address_key)


def price_of(symbol, prices):
    return Fraction(1) if symbol == 'USDC' else Fraction(str(prices[symbol]))


def raw_amount(symbol, usdc_value, prices):
    """Raw units (7 decimals) of `symbol` worth `usdc_value` USDC."""
    return int(Fraction(usdc_value) * UNIT / price_of(symbol, prices))


def pair(a, b):
    """Pool key: the non-USDC symbol first ('XLM/USDC')."""
    return f'{b}/{a}' if a == 'USDC' else f'{a}/{b}'


def symbol_of(info, address):
    return next(s for s, a in info['tokens'].items() if a == address)


def deploy_aquarius(n, tokens, prices):
    """Aquarius router and constant-product pools XLM/USDC (10 bps) and AQUA/USDC (30 bps), configured as the mainnet
    router (reward token AQUA, boost token ICE, plane, config storage, liquidity calculator, boost feed: fetched code),
    pool creation payment 0. Liquidity deposited by the root through the router."""
    r = n.root
    router = n.deploy(CODE['aqua_router'])
    n.invoke(router, 'init_admin', account=r)
    n.invoke(router, 'set_privileged_addrs', admin=r, rewards_admin=r, operations_admin=r, pause_admin=r,
             emergency_pause_admins=[r], system_fee_admin=r)
    n.invoke(router, 'set_pool_hash', admin=r, new_hash=n.upload(CODE['aqua_pool']))
    n.invoke(router, 'set_token_hash', admin=r, new_hash=n.upload(CODE['aqua_lp_token']))
    n.invoke(router, 'set_reward_token', admin=r, reward_token=tokens['AQUA'])
    plane = n.deploy(CODE['aqua_plane'])
    n.invoke(plane, 'init_admin', account=r)
    n.invoke(router, 'set_pools_plane', admin=r, plane=plane)
    config_storage = n.deploy(CODE['aqua_config_storage'], admin=r, emergency_admin=r)
    n.invoke(router, 'init_config_storage', admin=r, config_storage=config_storage)
    calculator = n.deploy(CODE['aqua_liquidity_calculator'])
    n.invoke(calculator, 'init_admin', account=r)
    n.invoke(calculator, 'set_pools_plane', admin=r, plane=plane)
    n.invoke(router, 'set_liquidity_calculator', admin=r, calculator=calculator)
    boost_token = tokens.get('ICE') or sac(n, 'ICE')
    boost_feed = n.deploy(CODE['aqua_boost_feed'], admin=r, operations_admin=r, emergency_admin=r)
    n.invoke(router, 'set_reward_boost_config', admin=r, reward_boost_token=boost_token, reward_boost_feed=boost_feed)
    n.invoke(router, 'configure_init_pool_payment', admin=r, token=tokens['AQUA'], standard_pool_amount=0,
             stable_pool_amount=0, concentrated_pool_amount=0, to=r)
    pools = {}
    for other, fee_bps in AQUA_POOLS:
        pool_tokens = sorted_addresses([tokens[other], tokens['USDC']])
        pool_index, address = n.invoke(router, 'init_standard_pool', user=r, tokens=pool_tokens, fee_fraction=fee_bps)
        symbols = [other if a == tokens[other] else 'USDC' for a in pool_tokens]
        amounts = [str(raw_amount(s, DEPTH_USDC, prices)) for s in symbols]
        n.invoke(router, 'deposit', user=r, tokens=pool_tokens, pool_index=pool_index, desired_amounts=amounts, min_shares=0)
        assert n.invoke(router, 'get_pool', tokens=pool_tokens, pool_index=pool_index) == address
        pools[pair(other, 'USDC')] = {'address': address, 'tokens': pool_tokens, 'token_symbols': symbols,
                                      'pool_index': pool_index, 'fee_bps': fee_bps, 'pool_type': 'constant_product',
                                      'reserves': n.invoke(address, 'get_reserves')}
    return {'kind': 'Aqua', 'router': router, 'tokens': {s: tokens[s] for s in ('USDC', 'XLM', 'AQUA')}, 'pools': pools,
            'aux': {'plane': plane, 'config_storage': config_storage, 'liquidity_calculator': calculator,
                    'reward_token': tokens['AQUA'], 'boost_token': boost_token, 'boost_feed': boost_feed},
            'code': {k: code_hash(k) for k in CODE if k.startswith('aqua_')}}


def sac(n, code):
    """The SAC of `code` issued by the root ('native' for XLM), deployed if it is not yet. A deploy that times out is
    tried again: a fresh node's first transactions can time out for a minute or two."""
    asset = ['--asset', code if code == 'native' else f'{code}:{n.root}', '--network', 'local']
    for _ in range(8):
        deployed = n.run(['contract', 'asset', 'deploy', *asset, '--source', 'local-root'])
        if not deployed.returncode or 'exist' in deployed.stderr.lower():
            return n.command(['contract', 'id', 'asset', *asset])
    raise RuntimeError(deployed.stderr)


def deploy_sushi(n, tokens, prices):
    """SushiSwap V3 factory and an XLM/USDC pool at 30 bps (tick spacing 60), initialised at the price, with one
    full-range position of the root (ticks -887220..887220). Protocol fee 4/4 as the mainnet factory. The factory's
    flash executor is the root's address (stored only; nothing on a swap calls it)."""
    r = n.root
    factory = n.deploy(CODE['sushi_factory'], admin=r, wasm_hash=n.upload(CODE['sushi_pool']), flash_executor=r)
    n.invoke(factory, 'set_protocol_fee', fee_protocol0=SUSHI_PROTOCOL_FEE, fee_protocol1=SUSHI_PROTOCOL_FEE)
    token0, token1 = sorted_addresses([tokens['XLM'], tokens['USDC']])
    s0, s1 = ('XLM', 'USDC') if token0 == tokens['XLM'] else ('USDC', 'XLM')
    price = price_of(s0, prices) / price_of(s1, prices)
    sqrt_price_x96 = isqrt(price.numerator * 2**192 // price.denominator)  # token1 per token0, both 7 decimals
    pool = n.invoke(factory, 'create_and_initialize_pool', token_a=tokens['XLM'], token_b=tokens['USDC'], fee=SUSHI_FEE,
                    sqrt_price_x96=str(sqrt_price_x96))
    tick_spacing = n.invoke(pool, 'tick_spacing')
    upper = 887272 // tick_spacing * tick_spacing  # Uniswap V3 MAX_TICK rounded to the spacing
    lower = -upper
    liquidity = isqrt(raw_amount(s0, DEPTH_USDC, prices) * raw_amount(s1, DEPTH_USDC, prices))
    invoke_leeway(n, pool, 'mint', sender=r, recipient=r, tick_lower=lower, tick_upper=upper, amount=str(liquidity),
                  hints=n.invoke(pool, 'get_oracle_hints'))
    state = n.invoke(pool, 'get_pool_state_with_balances')
    return {'kind': 'Sushi', 'factory': factory, 'tokens': {s: tokens[s] for s in ('USDC', 'XLM')},
            'pools': {'XLM/USDC': {'address': pool, 'token0': token0, 'token1': token1, 'token0_symbol': s0, 'token1_symbol': s1,
                                   'zero_for_one': {f'{s0}->{s1}': True, f'{s1}->{s0}': False},
                                   'fee': SUSHI_FEE, 'fee_bps': SUSHI_FEE // 100, 'tick_spacing': tick_spacing,
                                   'position': {'tick_lower': lower, 'tick_upper': upper, 'liquidity': str(liquidity)},
                                   'sqrt_price_x96': str(sqrt_price_x96), 'reserves': [state['reserve0'], state['reserve1']]}},
            'code': {k: code_hash(k) for k in ('sushi_factory', 'sushi_pool')}}


def send_leeway(n, contract, method, _source='local-root', **kwargs):
    """As `n.send`, with LEEWAY extra instructions declared and up to three attempts while the transaction fails
    with ResourceLimitExceeded: a SushiSwap V3 pool's oracle state depends on the ledger time, so a mint or swap can
    use more instructions or write bytes when applied than in its simulation. Adds `attempts`."""
    for attempt in range(1, 4):
        result = n.run(['contract', 'invoke', '--id', contract, '--source', _source, '--network', 'local', '--send', 'yes',
                        '--instruction-leeway', str(LEEWAY), '--', method, *arguments(kwargs)])
        hashes = re.findall(r'(?:Signing transaction|Transaction hash):\s*([0-9a-f]{64})', result.stderr)
        if not result.returncode or 'ResourceLimitExceeded' not in result.stderr:
            break
    return {'returncode': result.returncode, 'stdout': result.stdout.strip(), 'stderr': result.stderr,
            'hash': hashes[-1] if hashes else None, 'attempts': attempt}


def invoke_leeway(n, contract, method, _source='local-root', **kwargs):
    sent = send_leeway(n, contract, method, _source, **kwargs)
    if sent['returncode']:
        raise RuntimeError(f'{method}\n' + sent['stderr'])
    return json.loads(sent['stdout']) if sent['stdout'] else None


def deploy_comet(n, tokens, prices):
    """A Comet pool [XLM, USDC] with the mainnet pool's weights (0.8 / 0.2, XLM in BLND's place) and swap fee (0.3%),
    created finalised by `init` with the root as controller; USDC balance DEPTH_USDC, XLM balance at the price."""
    r = n.root
    pool = n.deploy(CODE['comet_pool'])
    order = ['XLM', 'USDC']
    usdc_value = {'USDC': DEPTH_USDC, 'XLM': Fraction(DEPTH_USDC * COMET_WEIGHTS['XLM'], COMET_WEIGHTS['USDC'])}
    balances = [str(raw_amount(s, usdc_value[s], prices)) for s in order]
    n.invoke(pool, 'init', controller=r, tokens=[tokens[s] for s in order], weights=[str(COMET_WEIGHTS[s]) for s in order],
             balances=balances, swap_fee=str(COMET_SWAP_FEE))
    return {'kind': 'Comet', 'tokens': {s: tokens[s] for s in ('USDC', 'XLM')},
            'pools': {'XLM/USDC': {'address': pool, 'tokens': [tokens[s] for s in order], 'token_symbols': order,
                                   'weights': [COMET_WEIGHTS[s] for s in order], 'swap_fee': COMET_SWAP_FEE,
                                   'fee_bps': COMET_SWAP_FEE // 1000, 'balances': balances}},
            'code': {'comet_pool': code_hash('comet_pool')}}


def hop(kind, info, token_in, token_out):
    """CLI JSON of one aggregator `Hop` value for a direct swap token_in -> token_out (symbols)."""
    pool = info['pools'][pair(token_in, token_out)]
    a_in, a_out = info['tokens'][token_in], info['tokens'][token_out]
    if kind == 'Aqua':
        return {'Aqua': {'steps': [[pool['tokens'], pool['pool_index'], a_out]], 'token_in': a_in}}
    if kind == 'Sushi':
        return {'Sushi': {'pool': pool['address'], 'token_in': a_in, 'token_out': a_out,
                          'zero_for_one': pool['zero_for_one'][f'{token_in}->{token_out}']}}
    if kind == 'Comet':
        return {'Comet': {'pool': pool['address'], 'token_in': a_in, 'token_out': a_out}}
    raise ValueError(kind)


def aqua_key(tokens, pool_index):
    """sha256 of the XDR of ScVal::Vec([ScVal::Vec([Address...]), ScVal::Bytes(pool_index)]), encoded by the CLI's
    `stellar xdr encode --type ScVal`: the bytes of `(tokens, pool_index).to_xdr(&env)` in a contract."""
    scval = {'vec': [{'vec': [{'address': a} for a in tokens]}, {'bytes': pool_index}]}
    encoded = subprocess.run([CLI, 'xdr', 'encode', '--type', 'ScVal'], input=json.dumps(scval), text=True,
                             capture_output=True, check=True, cwd='/').stdout.strip()
    return hashlib.sha256(base64.b64decode(encoded)).hexdigest()


def allow(kind, info):
    """What a vault allowlist needs: `route_contracts` (pool addresses the hops name or resolve to) and, for Aquarius,
    one entry per pool with its sorted tokens, pool index and `aqua_key` (hex), and the list of keys."""
    if kind in ('Sushi', 'Comet'):
        return {'route_contracts': sorted_addresses([p['address'] for p in info['pools'].values()])}
    if kind == 'Aqua':
        pools = {k: {'address': p['address'], 'tokens': p['tokens'], 'pool_index': p['pool_index'],
                     'key': aqua_key(p['tokens'], p['pool_index'])} for k, p in info['pools'].items()}
        return {'route_contracts': sorted_addresses([p['address'] for p in pools.values()]), 'aqua_pools': pools,
                'aqua_keys': [p['key'] for p in pools.values()], 'aqua_router': info['router']}
    raise ValueError(kind)
