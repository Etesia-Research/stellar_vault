#!/usr/bin/env python3
"""D7-01 harness: the swap venues on a node that has the core stack (stack.py), against the stack's own USDC, XLM and
AQUA: Aquarius (XLM/USDC 10 bps, AQUA/USDC 30 bps), SushiSwap V3 (XLM/USDC) and Comet (XLM/USDC 80:20), from
venues.py; then the aggregator's Aquarius router is set (stack.set_aqua_router). Writes <node data>/venues.json.

usage: stack_venues.py <node name>       # after: node.py start <name> --offset N; wait 60 s; stack.py <name>
"""
import hashlib
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from common import Node  # noqa: E402
import stack as core  # noqa: E402
import venues  # noqa: E402

PRICES = {'XLM': '0.125', 'AQUA': '0.0002'}  # stack.PRICES_A, in USDC


def deploy_venues(n, stack):
    tokens = {s: stack['tokens'][s] for s in ('USDC', 'XLM', 'AQUA')}
    # venues.sac on an asset contract that already exists returns it: the stack's own contracts.
    assert {s: venues.sac(n, 'native' if s == 'XLM' else s) for s in tokens} == tokens
    info = {'Aqua': venues.deploy_aquarius(n, tokens, PRICES), 'Sushi': venues.deploy_sushi(n, tokens, PRICES),
            'Comet': venues.deploy_comet(n, tokens, PRICES)}
    core.set_aqua_router(n, stack, info['Aqua']['router'])
    pinned = {line.split()[1]: line.split()[0] for line in (venues.PINNED / 'SHA256SUMS').read_text().splitlines() if line.strip()}
    fetched = {p.name: pinned[p.name] for p in venues.CODE.values()}
    for name, digest in fetched.items():
        assert hashlib.sha256((venues.PINNED / name).read_bytes()).hexdigest() == digest, name
    out = {'prices_usdc': PRICES, 'depth_usdc_per_side': venues.DEPTH_USDC, 'venues': info,
           'allow': {k: venues.allow(k, v) for k, v in info.items()}, 'aggregator_config': stack['aggregator']['config'],
           'wasm_venues_sha256': fetched}
    (n.data / 'venues.json').write_text(json.dumps(out, indent=1) + '\n')
    return out


if __name__ == '__main__':
    n = Node(sys.argv[1])
    deploy_venues(n, json.loads((n.data / 'stack.json').read_text()))
    print('wrote', n.data / 'venues.json', flush=True)
