"""D7-01 harness: DeFindex module (prototype-design.md sections 2.7, 3 and the `dfx-*` rows of section 5).

The pinned mainnet DeFindex factory and vault code, a DeFindex vault created through the factory with one asset
(USDC) and one strategy (the prototype adapter over an Etesia vault), and the five measured calls.

    import sys; sys.path.insert(0, '/home/dev/workspace/.worktrees/vault-t3-03/tools/d7-01-harness')
    from common import Node
    import defindex
    d = defindex.deploy_defindex(n, usdc, etesia_vault, adapter_wasm, roles, soroswap_router)
    call = defindex.deposit(n, d, 100 * 10**7, True, 'user')
    xdr = n.build_only(call['contract'], call['method'], _source=call['source'], **call['args'])   # simulate it
    sent = n.send(call['contract'], call['method'], _source=call['source'], **call['args'])      # or send it

`roles` names local identities of the node (keys of ROLE_IDS, plus `defindex_receiver` for the factory's
protocol-fee receiver). Every call builder returns {'contract', 'method', 'args', 'source'}: `args` are the
keyword arguments of Node.invoke / build_only / send, `source` the identity that signs.
"""
import hashlib
import json
from pathlib import Path

from common import ROOT

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parents[1] / 'fixtures/wasm'
FACTORY_WASM = FIXTURES / 'defindex_factory_b0fe36b2.wasm'
VAULT_WASM = FIXTURES / 'defindex_vault_ae3409a4.wasm'
FACTS = Path('/home/dev/workspace/.worktrees/doc-t3-02/doc/evidence/d7-19-mainnet-fact-sheet-2026-12-09/05-defindex-and-assets.json')
# Role ids of the vault's `roles: Map<u32, Address>` (vault access.rs RolesDataKey order; DeFindex docs, factory methods).
ROLE_IDS = {'emergency_manager': 0, 'fee_receiver': 1, 'manager': 2, 'rebalance_manager': 3}
STRATEGY_NAME = 'Etesia'
VAULT_FEE_BPS = 2000  # the DeFindex vault's own fee on gains; not in the fact sheet (a per-vault choice)


def mainnet_factory():
    """The mainnet factory's configuration (fact sheet 05, ledger 65,910,343): fee, vault code hash, factory code hash."""
    d = json.loads(FACTS.read_text())['defindex']
    storage = {e['key'][0]: e['val'] for e in d['factory_instance']['storage']}
    return {'factory_wasm_hash': d['factory_instance']['wasm_hash'], 'defindex_fee': storage['FeeRate'],
            'vault_wasm_hash': storage['DeFindexWasmHash'], 'mainnet_receiver': storage['DeFindexReceiver']}


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def trust_usdc(n, usdc, identity):
    """A USDC trustline for `identity` if USDC is a classic asset's SAC (name `CODE:ISSUER`); nothing for the issuer."""
    name = n.invoke(usdc, 'name')
    if ':' in name and name.split(':')[1] != n.address(identity):
        n.command(['tx', 'new', 'change-trust', '--source', identity, '--line', name, '--network', 'local'])


def deploy_defindex(n, usdc, etesia_vault, adapter_wasm, roles, soroswap_router, etesia_admin=ROOT, bind=True,
                    vault_fee_bps=VAULT_FEE_BPS):
    """Upload the pinned DeFindex vault code, deploy the pinned factory configured as mainnet's (fee 5,000 bps, the
    receiver a local identity), deploy the adapter over `etesia_vault`, create the DeFindex vault through the factory
    (upgradable, USDC with the adapter as its only strategy, the four roles), bind the adapter to it (signed by
    `etesia_admin`, the Etesia vault's admin). The fee receivers get a USDC trustline. Returns every address, role
    (identity and address) and code hash. With `bind` false the adapter is left unbound (`bound` false): the caller
    sends `bind`. `vault_fee_bps`: the DeFindex vault's own fee on gains (`vault_fee` of create_defindex_vault)."""
    facts = mainnet_factory()
    assert sha256(FACTORY_WASM) == facts['factory_wasm_hash'] and sha256(VAULT_WASM) == facts['vault_wasm_hash']
    names = {k: roles[k] for k in (*ROLE_IDS, 'defindex_receiver')}
    addresses = {k: n.address(v) for k, v in names.items()}
    assert len(set(addresses[k] for k in ROLE_IDS)) == 4, 'the four roles are distinct identities'
    admin = n.invoke(etesia_vault, 'config')['admin']
    assert admin == n.address(etesia_admin), 'etesia_admin must be the Etesia vault admin (bind)'
    for k in ('fee_receiver', 'defindex_receiver'):
        trust_usdc(n, usdc, names[k])
    vault_hash = n.upload(VAULT_WASM)
    assert vault_hash == facts['vault_wasm_hash'], vault_hash
    factory = n.deploy(FACTORY_WASM, admin=n.root, defindex_receiver=addresses['defindex_receiver'],
                       defindex_fee=facts['defindex_fee'], vault_wasm_hash=vault_hash)
    adapter = n.deploy(adapter_wasm, asset=usdc, init_args=[{'address': etesia_vault}])
    assert n.invoke(adapter, 'asset') == usdc
    assets = [{'address': usdc, 'strategies': [{'address': adapter, 'name': STRATEGY_NAME, 'paused': False}]}]
    role_map = {str(i): addresses[k] for k, i in ROLE_IDS.items()}
    vault = n.invoke(factory, 'create_defindex_vault', roles=role_map, vault_fee=vault_fee_bps, assets=assets,
                     soroswap_router=soroswap_router, name_symbol={'name': 'Etesia', 'symbol': 'dfETS'}, upgradable='true')
    if bind:
        n.invoke(adapter, 'bind', _source=etesia_admin, parent=vault)
    assert n.invoke(vault, 'get_manager') == addresses['manager']
    return {'factory': factory, 'vault': vault, 'adapter': adapter, 'usdc': usdc, 'etesia_vault': etesia_vault,
            'soroswap_router': soroswap_router, 'roles': names, 'role_addresses': addresses, 'role_map': role_map,
            'vault_fee_bps': vault_fee_bps, 'defindex_fee_bps': facts['defindex_fee'], 'factory_admin': n.root,
            'etesia_admin': etesia_admin, 'bound': bind, 'create_args': {'assets': assets, 'upgradable': True},
            'code': {'factory': {'file': FACTORY_WASM.name, 'sha256': sha256(FACTORY_WASM)},
                     'vault': {'file': VAULT_WASM.name, 'sha256': vault_hash},
                     'adapter': {'file': str(adapter_wasm), 'sha256': sha256(adapter_wasm)}}}


def _call(contract, method, source, **args):
    return {'contract': contract, 'method': method, 'args': args, 'source': source}


# ---- the five measured calls ----

def deposit(n, d, amount, invest, user):
    """`deposit(amounts_desired, amounts_min, from, invest)`, one asset. With `invest` true the vault splits the deposit
    in the proportion already invested: on a vault with nothing invested it stays idle."""
    return _call(d['vault'], 'deposit', user, amounts_desired=[str(amount)], amounts_min=[str(amount)],
                 from_=n.address(user), invest='true' if invest else 'false')


def withdraw(n, d, user, shares=None, amount=None, min_out=0):
    """`withdraw(withdraw_shares, min_amounts_out, from)`. Give `shares`, or `amount` (USDC) to burn
    floor(amount x total_supply / total_amount) shares. Idle USDC pays first, then the strategy (adapter `withdraw`,
    paid straight to the user)."""
    if shares is None:
        total = managed(n, d)['total']
        shares = amount * int(n.invoke(d['vault'], 'total_supply')) // total
    return _call(d['vault'], 'withdraw', user, withdraw_shares=str(shares), min_amounts_out=[str(min_out)], from_=n.address(user))


def rebalance(d, instructions):
    return _call(d['vault'], 'rebalance', d['roles']['rebalance_manager'], caller=d['role_addresses']['rebalance_manager'],
                 instructions=instructions)


def rebalance_invest(d, amount):
    """`rebalance(caller, [Invest(strategy, amount)])` from the rebalance manager: idle USDC into the adapter."""
    return rebalance(d, [{'Invest': [d['adapter'], str(amount)]}])


def rebalance_unwind(d, amount):
    """`rebalance(caller, [Unwind(strategy, amount)])`: the adapter pays `amount` back to the vault as idle USDC.
    Refused (UnwindMoreThanAvailable, 128) above the strategy's balance net of locked fees."""
    return rebalance(d, [{'Unwind': [d['adapter'], str(amount)]}])


def rescue(d):
    """`rescue(strategy_address, caller)` from the emergency manager: the adapter's whole balance back to the vault,
    then the strategy is paused."""
    return _call(d['vault'], 'rescue', d['roles']['emergency_manager'], strategy_address=d['adapter'],
                 caller=d['role_addresses']['emergency_manager'])


# ---- reads that size the calls ----

def shares(n, d, user):
    """The user's DeFindex vault shares (dfTokens)."""
    return int(n.invoke(d['vault'], 'balance', id=n.address(user)))


def managed(n, d):
    """`fetch_total_managed_funds` (no report update) for the one asset: idle, invested, total, and the raw entry."""
    entry = n.invoke(d['vault'], 'fetch_total_managed_funds')[0]
    return {'idle': int(entry['idle_amount']), 'invested': int(entry['invested_amount']),
            'total': int(entry['total_amount']), 'raw': entry}


def adapter_balance(n, d):
    """The adapter's `balance(parent)`: the Etesia shares it holds, in USDC (`convert_to_assets`)."""
    return int(n.invoke(d['adapter'], 'balance', from_=d['vault']))


def etesia_max_withdraw(n, d):
    """The Etesia vault's `max_withdraw(adapter)`: the most the adapter's `withdraw` will pay."""
    return int(n.invoke(d['etesia_vault'], 'max_withdraw', owner=d['adapter']))


def state(n, d, user):
    """Every read above, plus the DeFindex total supply and the strategy's paused flag."""
    strategy = n.invoke(d['vault'], 'get_assets')[0]['strategies'][0]
    return {'user_shares': shares(n, d, user), 'total_supply': int(n.invoke(d['vault'], 'total_supply')),
            'managed': managed(n, d), 'adapter_balance': adapter_balance(n, d),
            'etesia_max_withdraw_adapter': etesia_max_withdraw(n, d), 'strategy_paused': strategy['paused']}
