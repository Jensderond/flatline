#!/usr/bin/env python3
"""Checks `flatline inspect` against real traces.

1. Every route of flatline-lab gives the findings that its README names.
2. For the same trace, Flatline and `ddev apm analyze --json` agree on duration, database time, queries, loops,
   templates and file lookups: on every lab route and, with --site, on the homepage of another DDEV project.
3. A recount from the raw spans (recount.py) gives the same layers, costs, counts, places and order.
4. A page loaded without a trace ID of our own, as a browser does, is found as the newest request.

It also tests itself: with deliberate faults, the analyses of these pages must not pass.

Usage: scripts/compare-with-analyzer.py [--site <ddev project>] [--min-bytes <n>] [--min-loops <n>] [/route ...]
FLATLINE=<path> uses that binary and builds nothing.
Needs the projects running, with `ddev apm on` and `ddev apm insights on`. Takes about half a minute.
Prints no SQL, URLs or template names of the other project. Changes nothing in the projects.
"""
import argparse, copy, json, os, ssl, subprocess, sys, time, urllib.error, urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.dont_write_bytecode = True  # no __pycache__ in the repository
from recount import Recount

ROOT = Path(__file__).resolve().parent.parent
FLATLINE = Path(os.environ.get('FLATLINE', ROOT / 'target/release/flatline'))
LAB = ('flatline-lab', Path.home() / 'Sites/flatline-lab', 'https://flatline-lab.ddev.site')
TLS = ssl._create_unverified_context()  # DDEV's own certificate, on this machine

LOOKUPS, OFTEN = 'many_file_lookups', 'template_rendered_often'
EXPECTED = {
    '/': [],
    '/n-plus-one': ['n_plus_one', OFTEN, LOOKUPS],
    '/n-plus-one-fixed': [OFTEN, LOOKUPS],
    '/duplicate-query': ['duplicate_query'],
    '/repeated-query': ['repeated_query'],
    '/slow-query': ['slow_query'],
    '/slow-view': ['slow_template', OFTEN, LOOKUPS],
    '/many-renders': [OFTEN, LOOKUPS],
    '/files': [LOOKUPS],
    '/one-path': [LOOKUPS],
    '/slow-http': ['slow_http_call'],
    '/failed-http': ['failed_http_call'],
    '/error': ['error', OFTEN, LOOKUPS],
    '/php-time': ['unexplained_php_time'],
    '/dev-only': ['schema_lookups dev', 'failed_http_call dev'],
    '/everything': ['n_plus_one', 'slow_template', OFTEN, LOOKUPS],
    # Not in the list of the README, but with thousands of spans.
    '/heavy?sections=40&queries=4&files=8': None,
}


def load(url, headers={}, seconds=90):
    """The status and size of the page. Tries again while the project restarts, which gives a 502, 503 or 404 of the router."""
    deadline = time.time() + seconds
    while True:
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=headers), context=TLS, timeout=60) as answer:
                return answer.status, len(answer.read())
        except urllib.error.HTTPError as error:
            body = error.read()
            if error.code not in (404, 502, 503, 504):
                return error.code, len(body)
        except OSError:
            pass
        if time.time() > deadline:
            sys.exit('The project does not answer. Is it running?')
        time.sleep(2)


class Gone(RuntimeError):
    """Jaeger keeps the last 100 traces, so others who load pages can push one out."""


def run(command, folder, tries=4):
    for n in range(tries):
        done = subprocess.run(command, cwd=folder, capture_output=True, text=True, stdin=subprocess.DEVNULL)
        if done.returncode == 0:
            return json.loads(done.stdout)
        if 'not found in Jaeger' in done.stderr or 'isn’t in Jaeger' in done.stderr:
            raise Gone(command[1])
        time.sleep(3 * (n + 1))
    raise RuntimeError(f'{Path(command[0]).name} failed: {done.stderr.strip()[:300]}')


def request(project, route):
    _, _, base = project
    load(base + route)  # warm: compiled templates, caches
    trace_id = os.urandom(16).hex()
    status, size = load(base + route, {'traceparent': f'00-{trace_id}-00f067aa0ba902b7-01'})
    return project, route, trace_id, status, size


def differences(ours, theirs):
    """Fields in which the two differ. The analyzer rounds to 0.1 ms."""
    totals, summary = ours['totals'], theirs['summary']
    templates, files = totals['templates'] or {}, totals['files'] or {}
    pairs = {
        'duration': (totals['duration_ms'], summary['duration_ms']),
        'without HTTP': (totals['without_http_ms'], summary['without_http_ms']),
        'database time': (totals['database_ms'], summary['db_ms']),
        'queries': (totals['queries'], summary['queries']),
        'spans': (totals['spans'], summary['spans']),
        'templates': (templates.get('renders'), summary['templates']),
        'template time': (templates.get('total_ms'), summary['template_ms']),
        'file lookups': (files.get('lookups'), summary['file_lookups']),
        'file time': (files.get('ms'), summary['file_ms']),
    }
    times = ('duration', 'without HTTP', 'database time', 'template time', 'file time')
    same = lambda name, a, b: a == b or name in times and None not in (a, b) and abs(a - b) <= 0.0501
    wrong = [f'{name}: {a} and {b}' for name, (a, b) in pairs.items() if not same(name, a, b)]
    loops = [f for f in ours['findings'] if f['kind'] in ('n_plus_one', 'repeated_query')]
    schema = [f for f in ours['findings'] if f['kind'] == 'schema_lookups']
    our_loops = [(s['normalized'], s['count']) for f in loops for s in f['evidence']['statements']]
    our_loops += [(s['normalized'], s['count']) for f in schema for s in f['evidence']['statements'] if s['count'] >= 10]
    our_loops.sort()
    their_loops = sorted((c['statement'], c['count']) for c in theirs['n_plus_one_candidates'])
    if our_loops != their_loops:
        wrong.append(f'loops: {len(our_loops)} and {len(their_loops)}, {len(set(our_loops) ^ set(their_loops))} differ')
    return wrong, len(their_loops)


def raw_trace(jaeger, trace_id):
    url = f'http://127.0.0.1:{jaeger["http_port"]}/api/v3/traces/{trace_id}'
    asked = urllib.request.Request(url, headers={'Host': f'{jaeger["host"]}:{jaeger["http_port"]}'})
    for _ in range(5):
        try:
            with urllib.request.urlopen(asked, timeout=20) as answer:
                return json.loads(answer.read())
        except urllib.error.HTTPError:  # Jaeger can answer 500 while spans come in
            time.sleep(0.5)
    raise Gone('Jaeger does not give the trace')


def compare(loaded):
    """The analysis, what is wrong with it, and the number of loops."""
    (name, folder, _), _, trace_id, _, _ = loaded
    # In this order: flatline waits until the trace is complete.
    answer = run([str(FLATLINE), 'inspect', name, trace_id, '--json'], ROOT)
    theirs = run(['ddev', 'apm', 'analyze', trace_id, '--json', '--full', '--min-repeat=10'], folder)
    ours, recount = answer['analysis'], Recount(raw_trace(answer['project']['jaeger'], trace_id))
    wrong, loops = differences(ours, theirs)
    return ours, wrong + recount.check(ours), loops, (theirs, recount)


def check(project, route, loaded, options, compared):
    name = project[0]
    try:
        for tries_left in (2, 1, 0):
            try:
                found = compare(loaded)
                break
            except Gone:
                if not tries_left:
                    raise
                loaded = request(project, route)
        _, _, _, status, size = loaded
    except RuntimeError as error:
        return False, f'WRONG {route}: {error}'
    ours, wrong, loops, _ = found
    compared.append(found)
    expected_status = 500 if name == LAB[0] and route == '/error' else 200
    if not status == ours['request']['status'] == expected_status:
        wrong.append(f'status {status}, in the trace {ours["request"]["status"]}, expected {expected_status}')
    found = sorted(f['kind'] + (' dev' if f['dev'] else '') for f in ours['findings'])
    want = EXPECTED.get(route) if name == LAB[0] else None
    if want is not None and sorted(set(found)) != sorted(want):
        wrong.append(f'findings: {", ".join(found) or "none"}; expected: {", ".join(want) or "none"}')
    if name != LAB[0]:
        if size < options.min_bytes:
            wrong.append(f'the page has only {size:,} bytes')
        if loops < options.min_loops:
            wrong.append(f'{loops} loops, expected at least {options.min_loops}')
        largest = max([f['count'] for f in ours['findings'] if f['kind'] == 'n_plus_one'], default=0)
        found = [f'{len(found)} findings', f'largest loop {largest:,} queries', f'{size:,} bytes']
    totals = ours['totals']
    line = f'{"WRONG" if wrong else "ok   "} {route:38} {totals["duration_ms"]:7.1f} ms {totals["queries"]:5} queries {loops:2} loops  {", ".join(found) or "no findings"}'
    return not wrong, '\n        '.join([line, *wrong])


def times_ten(analysis, key, factor=10):
    for finding in analysis['findings']:
        finding[key] *= factor


def drop(analysis, kind):
    analysis['findings'] = [f for f in analysis['findings'] if f['kind'] != kind]
    analysis['groups'] = []


def split_loops(analysis):
    for finding in list(analysis['findings']):
        statements = finding['evidence'].get('statements', [])
        if finding['kind'] == 'n_plus_one' and len(statements) > 1:
            other = copy.deepcopy(finding)
            finding['evidence']['statements'], other['evidence']['statements'] = statements[:1], statements[1:]
            for half in (finding, other):
                half['count'] = sum(row['count'] for row in half['evidence']['statements'])
                half['why'] = f'{half["count"]:,}'
            other['id'] += 'b'
            analysis['findings'].append(other)


def swap_layers(analysis):
    times = [row['time'] for row in analysis['layers']]
    for row, time in zip(analysis['layers'], reversed(times)):
        row['time'] = time


def change_all(analysis, **values):
    for finding in analysis['findings']:
        finding.update(values)


def rename(analysis, old, new):
    for finding in analysis['findings']:
        if finding['kind'] == old:
            finding['kind'] = new


FAULTS = {
    'costs x 10': lambda a: times_ten(a, 'cost_ms'),
    'savings x 10': lambda a: times_ten(a, 'max_gain_ms'),
    'counts x 10': lambda a: times_ten(a, 'count'),
    'order reversed': lambda a: a['findings'].reverse(),
    'layers swapped': swap_layers,
    'N+1 called repeated': lambda a: rename(a, 'n_plus_one', 'repeated_query'),
    'another explanation': lambda a: change_all(a, why='Nonsense.'),
    'alarm for all': lambda a: change_all(a, alarm=True),
    'one id for all': lambda a: change_all(a, id=a['findings'][0]['id']) if a['findings'] else None,
    'another place': lambda a: change_all(a, place={'at': 'outside_templates'}),
    **{f'no {kind}': lambda a, kind=kind: drop(a, kind) for kind in (
        'error', 'n_plus_one', 'repeated_query', 'duplicate_query', 'slow_query', 'schema_lookups', 'slow_template', 'template_rendered_often',
        'many_file_lookups', 'slow_http_call', 'failed_http_call', 'unexplained_php_time')},
    'savings halved': lambda a: times_ten(a, 'max_gain_ms', 0.5),
    'savings are the cost': lambda a: [f.update(max_gain_ms=f['cost_ms']) for f in a['findings'] if not f['dev']],
    'nonsense about the saving': lambda a: change_all(a, gain='Saves everything.'),
    'nonsense as the fix': lambda a: change_all(a, fixes=['Buy a bigger server.']),
    'another subject': lambda a: change_all(a, subject='wrong_table'),
    'no marked time': lambda a: change_all(a, ranges=[]),
    'no marked spans': lambda a: change_all(a, spans=[]),
    'more places': lambda a: [f['place'].update(others=f['place']['others'] + 5) for f in a['findings'] if f['place'].get('others')],
    'no heartbeat': lambda a: a['heartbeat'].update(starts=[0] * 1000),
    'no groups': lambda a: a.update(groups=[]),
    'loops split up': split_loops,
    'a prompt without its block': lambda a: [f.update(prompt=f['why']) for f in a['findings']],
    'not measured': lambda a: a['layers'][1].update(time=None),
}


def check_itself(compared):
    """A comparison that lets faults pass proves nothing. Not every page has something of each fault."""
    unnoticed, tried = [], set()
    for ours, _, _, (theirs, recount) in compared:
        for name, make in FAULTS.items():
            faulty = copy.deepcopy(ours)
            make(faulty)
            if faulty == ours:
                continue
            tried.add(name)
            if not differences(faulty, theirs)[0] + recount.check(faulty):
                unnoticed.append(name)
    if unnoticed:
        return False, 'WRONG faults that go unnoticed: ' + ', '.join(unnoticed)
    untried = ', '.join(FAULTS.keys() - tried)
    return True, f'ok    {len(tried)} deliberate faults are all noticed' + (f'. Not tried: {untried}' if untried else '')


def check_newest():
    """Another agent or tab can load a page of the lab at the same time, so this gets a few tries."""
    route = '/n-plus-one-fixed'
    for _ in range(4):
        load(LAB[2] + route)
        start = time.time()
        while time.time() - start < 3:
            request = run([str(FLATLINE), 'inspect', LAB[0], '--json'], ROOT)['analysis']['request']
            if request['path'] == route and not request['partial'] and time.time() * 1000 - request['started_at_ms'] < 5000:
                return True, f'ok    newest request found after {time.time() - start:.1f} s'
    return False, 'WRONG the newest request was not found within 3 seconds'


def project(name):
    about = run(['ddev', 'describe', name, '--json-output'], ROOT)['raw']
    return name, Path(about['approot']), about['primary_url']


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--site')
    parser.add_argument('--min-bytes', type=int, default=10_000, help='a broken site can answer 200 with an empty page')
    parser.add_argument('--min-loops', type=int, default=1, help='of the other project')
    parser.add_argument('routes', nargs='*')
    options = parser.parse_args()
    if 'FLATLINE' not in os.environ:
        subprocess.run(['cargo', 'build', '--release', '--quiet', '-p', 'flatline'], cwd=ROOT, check=True)
    pages = [(LAB, route) for route in options.routes or EXPECTED]
    if options.site:
        pages.append((project(options.site), '/'))
    compared, results = [], []
    # One page at a time, because the findings depend on time. Meanwhile the traces before it are read.
    with ThreadPoolExecutor(3) as pool:
        waiting = [pool.submit(check, *page, request(*page), options, compared) for page in pages]
        results += [each.result() for each in waiting]
    results.append(check_itself(compared))
    results.append(check_newest())
    for _, line in results:
        print(line)
    wrong = sum(not ok for ok, _ in results)
    print(f'{len(results) - wrong} of {len(results)} right')
    return wrong > 0


if __name__ == '__main__':
    sys.exit(main())
