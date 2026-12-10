#!/usr/bin/env python3
"""Markdown table of measure.py runs: per row, each resource in simulation and applied, as a percentage of the
mainnet per-transaction limit; the row's binding resource (the highest percentage, either side) in bold.

usage: table.py <run.json> [<run.json> ...] [--raw]     (--raw: also the figures themselves)
       table.py --diff <base run.json> <other run.json>   (per row: other minus base)
       table.py --compare <base run.json> [<fix run.json>] [--c1 <C1 run.json>] [--c1-all]
                (per row of either run: the two side by side, named by their run labels, second minus first, and C1's
                row of the same shape; binding resource and headroom of each; contract calls from the row files)
       table.py --brief <run.json> [<other run.json> ...] [--c1 <C1 run.json>] [--c1-all] [--skip-setup]
                (per row of the first run: instructions, memory, event bytes, footprint, writes, write bytes, tx size,
                simulation / applied with their shares, the simulation's shadow memory, contract calls and the result;
                under it the row of the same name in each other run and in C1)
--c1-all: C1's row of the same name for every row, not only C1_SAME (a revision run repeats the C1 scenario)
"""
import base64
import json
from pathlib import Path
import sys

# C1 rows (run r2, default build) whose shape a release1 row repeats: the same call over the same venue.
# Stage 2 (--exits, --dfx): the exit rows, the refill deposit and the DeFindex rows, each under the same name in C1.
C1_SAME = ('setup-buy-ustry-1', 'setup-buy-ustry-2', 'setup-supply', 'open-next-soroswap', 'close-part-soroswap',
           'withdraw-spot', 'withdraw-release', 'setup-refill', 'max-withdraw', 'max-withdraw-exact',
           'dfx-deposit-first', 'dfx-invest', 'dfx-deposit', 'dfx-withdraw-spot', 'dfx-unwind', 'dfx-rescue', 'setup-dfx-unpause',
           'setup-dfx-reinvest', 'setup-drain', 'dfx-withdraw-release', 'dfx-rescue-bound')
LIMITS = {'instructions': 400_000_000, 'memory': 41_943_040, 'disk-read entries': 200, 'footprint entries': 400, 'write entries': 200,
          'disk-read bytes': 200_000, 'write bytes': 132_096, 'event bytes': 16_384, 'tx size': 132_096}
# The simulation's shadow budget under the mainnet limits (soroban-simulation 30.0.0: 10 x instructions, 2 x memory).
# Simulation only; kept apart from LIMITS so that the binding resource stays a mainnet limit.
SHADOW_LIMITS = {'sim shadow instructions': 10 * 400_000_000, 'sim shadow memory': 2 * 41_943_040}


def pairs(row):
    """{resource: (simulation, applied)}; None where a side has no figure."""
    s, a = row['simulation'], row['applied'] or {}
    fp = None if s.get('footprint_read_only') is None else s['footprint_read_only'] + s['footprint_read_write']
    memory = s.get('lift_memory_bytes') if s.get('from_lift') else s.get('memory_bytes')  # a budget failure: --lift's figure
    return {'instructions': (s.get('instructions'), a.get('cpu_insn')), 'memory': (memory, a.get('mem_byte')),
            'disk-read entries': (s.get('disk_read_entries'), None), 'footprint entries': (fp, a.get('read_entry')),
            'write entries': (s.get('footprint_read_write'), a.get('write_entry')),
            'disk-read bytes': (s.get('disk_read_bytes'), a.get('ledger_read_byte')),
            'write bytes': (s.get('write_bytes'), a.get('ledger_write_byte')), 'event bytes': (s.get('event_bytes'), a.get('emit_event_byte')),
            'tx size': (s.get('envelope_bytes'), a.get('envelope_bytes'))}


def shadow(row):
    """{resource: simulation figure} of the shadow budget; None where the run did not record it (before simmem had it).
    A row whose default simulation failed carries --lift's figures (shadow_from 'lift')."""
    s = (row or {}).get('simulation') or {}
    return {'sim shadow instructions': s.get('shadow_instructions'), 'sim shadow memory': s.get('shadow_memory_bytes')}


def shadow_headroom(row):
    v = max((x for x in (pct(shadow(row)[k], SHADOW_LIMITS[k]) for k in SHADOW_LIMITS) if x is not None), default=None)
    exceeded = ((row or {}).get('simulation') or {}).get('shadow_exceeded')
    return '–' if v is None and not exceeded else (f'exceeded ({exceeded}) by default' + (f'; --lift {fmt(v)}' if v is not None else '')
                                                    if exceeded else f'{fmt(v)}, {fmt(100 - v)} free')


FN_CALL = bytes.fromhex('0000000f00000007') + b'fn_call\0'


def fn_calls(events):
    """Contract calls in a simulation: the `fn_call` diagnostic events among the node's simulateTransaction events
    (base64 DiagnosticEvent: success flag, ext, optional contract id, type, body v0, topic count, first topic)."""
    count = 0
    for event in events:
        b = base64.b64decode(event)
        o = 12 + (32 if int.from_bytes(b[8:12], 'big') else 0) + 12
        count += b[o:o + 16] == FN_CALL
    return count


def load(path):
    """A run.json, each row with its contract calls (simulation, applied) read from its row file; None where a side has none."""
    path = Path(path)
    run = json.loads(path.read_text())
    for row in run['rows']:
        rec = json.loads((path.parent / row['file']).read_text())
        node = rec['simulation']['node_simulateTransaction']
        events = None if 'error' in node else node.get('events')
        calls = (((rec.get('applied') or {}).get('receipt') or {}).get('calls'))
        row['contract_calls'] = (fn_calls(events) if events else None, sum(calls.values()) if calls else None)
    return run


def pct(v, limit):
    return None if v is None else 100 * v / limit


def fmt(p):
    return '–' if p is None else (f'{p:.2f}%' if p < 10 else f'{p:.1f}%')


def table(run, raw=False):
    lines = [f"### {run.get('profile', run.get('variant'))} (run `{run['run_label']}`, node {run['node']})", '',
             '| # | row | sim | applied | ' + ' | '.join(LIMITS) + ' | binding | ' + ' | '.join(SHADOW_LIMITS) + ' | sim shadow headroom |',
             '|---|---|---|---|' + '---|' * len(LIMITS) + '---|' + '---|' * len(SHADOW_LIMITS) + '---|']
    notes = []
    for row in run['rows']:
        p = pairs(row)
        shares = {k: (pct(s, LIMITS[k]), pct(a, LIMITS[k])) for k, (s, a) in p.items()}
        best = max(((v, k) for k, sa in shares.items() for v in sa if v is not None), default=(None, None))
        cells = []
        for k, (s, a) in shares.items():
            text = f'{fmt(s)} / {fmt(a)}'
            cells.append(f'**{text}**' if k == best[1] else text)
        sim = 'ok' if row['simulation']['node_ok'] else ', '.join(row['simulation']['node_error_codes']) or 'error'
        if row['simulation'].get('budget_failure'):
            sim += ' (budget; figures from simmem --lift)'
        applied = row['applied'] or {}
        status = applied.get('status') or ('not sent' if not applied else 'refused')
        if applied.get('sent_from') == 'lifted':
            status += ' (lifted)'
        name = row['row']
        if row.get('declared_limit_exceeded'):
            name += ' †'
            notes.append(f"† `{row['row']}`: first send failed on its own declared resources {json.dumps(row['declared_limit_exceeded']['short'])}; "
                         f"the applied figures are the resend with {row['declared_limit_exceeded']['leeway']['instruction_leeway']:,} instructions of leeway.")
        for f in row.get('footprint_failure') or []:
            if not name.endswith(' ‡'):
                name += ' ‡'
            notes.append(f"‡ `{row['row']}` attempt {f['attempt']}: applied {f['status']} outside its footprint (simulated at ledger "
                         f"{f['simulation_ledger']}, close time {f['simulation_close_time']}; applied at ledger {f['apply_ledger']}, close time "
                         f"{f['apply_close_time']}; {f['core_metrics'].get('cpu_insn', 0):,} instructions); simulated and sent again, the figures "
                         'are those of the attempt that applied.')
        if row.get('rule'):
            name += f" ({'passes' if row['rule']['passes_in_simulation'] else 'error ' + str(row['rule']['error_code']) + ' ' + str(row['rule']['vault_error'])})"
        if 'value' in row:
            name += f" (value {row['value']:,})"
        lines.append(f"| {row['n']} | {name} | {sim} | {status} | " + ' | '.join(cells) + f' | {best[1] or "–"} | '
                     + ' | '.join(fmt(pct(v, SHADOW_LIMITS[k])) for k, v in shadow(row).items()) + f' | {shadow_headroom(row)} |')
    lines += ['', 'Each cell: simulation / applied, % of the mainnet limit. Simulation: the declared (adjusted) figures of the '
              "node's simulateTransaction; memory is simmem's recording-mode figure; disk-read entries are the footprint's classic "
              'keys (no applied counterpart); applied: core_metrics (footprint entries = read_entry), envelope size. Limits: ' +
              ', '.join(f'{k} {v:,}' for k, v in LIMITS.items()) + '. Sim shadow: the simulation\'s shadow budget (simmem), % of ' +
              ', '.join(f'{k} {v:,}' for k, v in SHADOW_LIMITS.items()) + '; a row whose default simulation failed shows --lift\'s figures.']
    if notes:
        lines += [''] + notes
    if raw:
        lines += ['', '| # | row | ' + ' | '.join(LIMITS) + ' |', '|---|---|' + '---|' * len(LIMITS)]
        for row in run['rows']:
            p = pairs(row)
            lines.append(f"| {row['n']} | {row['row']} | " + ' | '.join(
                f"{'–' if s is None else f'{s:,}'} / {'–' if a is None else f'{a:,}'}" for s, a in p.values()) + ' |')
    return '\n'.join(lines)


def diff(base, other):
    """Per row present in both runs (same row name): other minus base."""
    rows = {r['row']: r for r in base['rows']}
    keys = (('instructions (sim)', 'simulation', 'instructions'), ('memory (sim)', 'simulation', 'memory_bytes'),
            ('cpu_insn (applied)', 'applied', 'cpu_insn'), ('mem_byte (applied)', 'applied', 'mem_byte'),
            ('event bytes (sim)', 'simulation', 'event_bytes'), ('read_entry (applied)', 'applied', 'read_entry'),
            ('write_entry (applied)', 'applied', 'write_entry'))
    lines = [f"### {other.get('profile', other.get('variant'))} minus {base.get('profile', base.get('variant'))}", '', '| row | ' + ' | '.join(k for k, _, _ in keys) + ' |',
             '|---|' + '---|' * len(keys)]
    for r in other['rows']:
        b = rows.get(r['row'])
        if not b:
            continue
        cells = []
        for _, side, k in keys:
            x, y = (b[side] or {}).get(k), (r[side] or {}).get(k)
            cells.append('–' if x is None or y is None else f'{y - x:+,}' + (f' ({100 * (y - x) / x:+.1f}%)' if x else ''))
        lines.append(f"| {r['row']} | " + ' | '.join(cells) + ' |')
    return '\n'.join(lines)


def binding(row):
    """(highest share of a limit on either side, its resource) over every limit; (None, None) without figures."""
    return max(((pct(v, LIMITS[k]), k) for k, sa in pairs(row).items() for v in sa if v is not None), default=(None, None))


def side(row, k):
    if not row:
        return '–'
    s, a = pairs(row)[k]
    return f'{fmt(pct(s, LIMITS[k]))} / {fmt(pct(a, LIMITS[k]))}'


def status(row):
    if not row:
        return '–'
    sim = 'ok' if row['simulation']['node_ok'] else ', '.join(row['simulation']['node_error_codes']) or 'error'
    if row['simulation'].get('budget_failure'):
        sim += ' (simulation figures from simmem --lift)'
    return f"{sim} / {(row['applied'] or {}).get('status') or 'not sent'}"


def calls_cell(row):
    if not row or 'contract_calls' not in row:
        return '–'
    return ' / '.join('–' if v is None else str(v) for v in row['contract_calls'])


def compare(base, fix=None, c1=None, c1_all=False):
    """Per row of `base`, then per row of `fix` that `base` lacks: each resource of LIMITS for base, fix and C1 (C1
    only on the rows of C1_SAME), and fix minus base in units, the shadow figures and the contract calls; then the
    binding resource (over every limit) and its headroom for each. The columns are named by the runs' labels."""
    fixed = {r['row']: r for r in fix['rows']} if fix else {}
    based = {r['row']: r for r in base['rows']}
    old = {r['row']: r for r in c1['rows'] if c1_all or r['row'] in C1_SAME} if c1 else {}
    b_name, f_name = base['run_label'], fix['run_label'] if fix else 'fix'
    name = lambda run: f"`{run['run_label']}` ({run.get('profile', run.get('variant'))}, node {run['node']})" if run else 'none'
    names = [r['row'] for r in base['rows']] + [r['row'] for r in (fix or {}).get('rows', []) if r['row'] not in based]
    number = lambda r, f: (str(r['n']) if not f or f['n'] == r['n'] else f"{r['n']} / {f['n']}") if r else f"– / {f['n']}"
    lines = [f"### {b_name} {name(base)}, {f_name} {name(fix)}, C1 {name(c1)}", '',
             f'| # | row | resource | {b_name} | {f_name} | {f_name} − {b_name} | C1 |', '|---|---|---|---|---|---|---|']
    for row_name in names:
        row, f, c = based.get(row_name), fixed.get(row_name), old.get(row_name)
        num = number(row, f)
        for k in LIMITS:
            delta = '–'
            if f and row:
                (bs, ba), (fs, fa) = pairs(row)[k], pairs(f)[k]
                delta = ' / '.join('–' if x is None or y is None else f'{y - x:+,}' for x, y in ((bs, fs), (ba, fa)))
            lines.append(f"| {num} | {row_name} | {k} | {side(row, k)} | {side(f, k)} | {delta} | {side(c, k)} |")
        for k in SHADOW_LIMITS:
            sh = lambda x: '–' if not x or shadow(x)[k] is None else f'{fmt(pct(shadow(x)[k], SHADOW_LIMITS[k]))} / –'
            bs, fs = shadow(row)[k], shadow(f)[k] if f else None
            delta = '–' if bs is None or fs is None else f'{fs - bs:+,} / –'
            lines.append(f"| {num} | {row_name} | {k} | {sh(row)} | {sh(f)} | {delta} | {sh(c)} |")
        delta = '–'
        if row and f and 'contract_calls' in row and 'contract_calls' in f:
            delta = ' / '.join('–' if x is None or y is None else f'{y - x:+,}' for x, y in zip(row['contract_calls'], f['contract_calls']))
        lines.append(f"| {num} | {row_name} | contract calls | {calls_cell(row)} | {calls_cell(f)} | {delta} | {calls_cell(c)} |")
    lines += ['', f'| # | row | {b_name}: sim / applied | {b_name}: binding, headroom | {b_name}: sim shadow | {f_name}: sim / applied | '
              f'{f_name}: binding, headroom | {f_name}: sim shadow | C1: binding, headroom |', '|---|---|---|---|---|---|---|---|---|']
    for row_name in names:
        row, f, c = based.get(row_name), fixed.get(row_name), old.get(row_name)
        cells = []
        for x in (row, f, c):
            v, k = binding(x) if x else (None, None)
            cells.append('–' if v is None else f'{k} {fmt(v)}, {fmt(100 - v)} free')
        lines.append(f"| {number(row, f)} | {row_name} | {status(row)} | {cells[0]} | {shadow_headroom(row)} | {status(f)} | {cells[1]} | "
                     f"{shadow_headroom(f)} | {cells[2]} |")
    lines += ['', f'Cells: simulation / applied, % of the mainnet limit; {f_name} − {b_name} in units (simulation / applied); #: the '
              f'row number in {b_name} / {f_name} where they differ. Contract calls: `fn_call` diagnostic events of the node\'s '
              'simulation / contract calls of the applied transaction (receipt); – where the side has none (a simulation that '
              'failed, a row not sent). Binding: the '
              'resource with the highest share of its limit on either side, over every limit (' + ', '.join(f'{k} {v:,}' for k, v in LIMITS.items()) +
              '); headroom: the share of that limit left free. Event bytes in simulation are the events alone; applied, the events '
              'and the return value. C1: the row of the same name in C1 run r2 (default build: the D7-01 prototypes, target v2, '
              'a different vault state), only where the shape is the same: ' + ', '.join(f'`{r}`' for r in (old if c1_all else C1_SAME) if r in names) + '. Sim shadow: '
              'the simulation\'s shadow budget (simmem), simulation only, % of ' + ', '.join(f'{k} {v:,}' for k, v in SHADOW_LIMITS.items()) +
              ' (the mainnet limits x 10 and x 2); a row whose default simulation failed shows --lift\'s figures; it is not part of the '
              'binding resource.']
    return '\n'.join(lines)


BRIEF = ('instructions', 'memory', 'event bytes', 'footprint entries', 'write entries', 'write bytes', 'tx size')


def brief(run, others=(), c1=None, c1_all=False, skip_setup=False):
    """Per row of `run`: each resource of BRIEF as simulation / applied in units and as shares of the mainnet limit,
    the simulation's shadow memory and its share of the shadow limit, contract calls and the result; under it the row of
    the same name in each of `others` and in C1 (C1_SAME only, unless c1_all)."""
    old = {r['row']: r for r in c1['rows'] if c1_all or r['row'] in C1_SAME} if c1 else {}
    named = [(f"`{o['run_label']}` ({o.get('profile', o.get('variant'))})", {r['row']: r for r in o['rows']}) for o in others]
    label = f"`{run['run_label']}` ({run.get('profile', run.get('variant'))})"
    num = lambda v: '–' if v is None else f'{v:,}'

    def cells(row):
        out = []
        for k in BRIEF:
            s, a = pairs(row)[k]
            out.append(f'{num(s)} / {num(a)} ({fmt(pct(s, LIMITS[k]))} / {fmt(pct(a, LIMITS[k]))})')
        m = shadow(row)['sim shadow memory']
        out.append(f"{num(m)} ({fmt(pct(m, SHADOW_LIMITS['sim shadow memory']))})" +
                   (f" exceeded: {row['simulation']['shadow_exceeded']}" if row['simulation'].get('shadow_exceeded') else ''))
        out.append(calls_cell(row))
        result = status(row)
        if row.get('rule'):
            result += f" (error {row['rule']['error_code']} {row['rule']['vault_error']})"
        if 'value' in row:
            result += f" (value {row['value']:,})"
        out.append(result)
        return out
    lines = [f'### {label}' + ''.join(f', beside {n}' for n, _ in named) + (f", C1 `{c1['run_label']}`" if c1 else ''), '',
             '| row | run | ' + ' | '.join(BRIEF) + ' | sim shadow memory | calls | result |', '|---|---|' + '---|' * (len(BRIEF) + 3)]
    for row in run['rows']:
        if skip_setup and row['row'].startswith('setup-'):
            continue
        lines.append(f"| {row['row']} | {label} | " + ' | '.join(cells(row)) + ' |')
        for n, rows in named + ([('C1', old)] if c1 else []):
            if row['row'] in rows:
                lines.append(f"| {row['row']} | {n} | " + ' | '.join(cells(rows[row['row']])) + ' |')
    lines += ['', 'Cells: simulation / applied in units (share of the mainnet limit, simulation / applied). Limits: ' +
              ', '.join(f'{k} {LIMITS[k]:,}' for k in BRIEF) + f". Sim shadow memory: simulation only, share of {SHADOW_LIMITS['sim shadow memory']:,} B; "
              "a row whose default simulation failed shows --lift's figure. Calls: `fn_call` events of the node's simulation / contract "
              'calls of the applied transaction. Memory in simulation is simmem\'s recording-mode figure; footprint entries applied are '
              "core_metrics read_entry. Result: the node's simulation / the applied status."]
    return '\n'.join(lines)


if __name__ == '__main__':
    argv = sys.argv[1:]
    c1 = None
    if '--c1' in argv:
        i = argv.index('--c1')
        c1 = load(argv[i + 1])
        del argv[i:i + 2]
    args = [a for a in argv if not a.startswith('--')]
    runs = [load(f) for f in args]
    if '--brief' in argv:
        print(brief(runs[0], runs[1:], c1, '--c1-all' in argv, '--skip-setup' in argv))
    elif '--compare' in argv:
        print(compare(runs[0], runs[1] if len(runs) > 1 else None, c1, '--c1-all' in argv))
    elif '--diff' in sys.argv:  # table.py --diff <base run.json> <other run.json>
        print(diff(*runs))
    else:
        print('\n\n'.join(table(run, '--raw' in sys.argv) for run in runs))
