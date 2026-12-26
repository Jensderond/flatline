"""Works out from the raw spans what a finding should say, without anything of Flatline's own code."""
import json, re
from bisect import bisect_left
from collections import Counter
from functools import cache
from urllib.parse import urlsplit

LAYERS = ['database', 'templates', 'files', 'http', 'php']
LOCAL = ('localhost', '127.0.0.1', '::1', '0.0.0.0', 'host.docker.internal')
QUERIES = ('n_plus_one', 'repeated_query', 'duplicate_query', 'slow_query', 'schema_lookups')
MS = 1e6
NOT_RECORDED = '(query not recorded)'


def value(raw):
    kind, content = next(iter(raw.items()), ('', None))
    return float(content) if kind in ('intValue', 'doubleValue') else content


def union(intervals):
    total, end = 0, None
    for start, stop in sorted(intervals):
        if end is None or start > end:
            total, end = total + stop - start, stop
        elif stop > end:
            total, end = total + stop - end, stop
    return total


def shown(ms):
    """As Flatline writes a time."""
    if ms >= 999.5:
        return f'{ms / 1000:.2f} s'
    return f'{ms:.0f} ms' if ms >= 9.95 else '<0.1 ms' if 0 < ms < 0.05 else f'{ms:.1f} ms'


def keeps_pace(first, other):
    """The same number of runs of `other` after 80% of the runs of `first`, and those are 80% of `other`."""
    rounds = Counter(bisect_left(other, b) - bisect_left(other, a) for a, b in zip(first, [*first[1:], float('inf')]))
    runs, fitting = max(rounds.items(), key=lambda item: (item[1], item[0]))
    return runs if 1 <= runs <= 5 and fitting >= 0.8 * len(first) and fitting * runs >= 0.8 * len(other) else None


def one_loop(a, b):
    a, b = sorted([a, b], key=lambda starts: (len(starts), starts[0]))
    return keeps_pace(a, b) or keeps_pace(b, a) == 1


@cache
def normalize(sql):
    """normalizeSql() of analyze.php."""
    s = re.sub(r'/\*.*?\*/', ' ', sql, flags=re.S)
    s = re.sub(r'\s+', ' ', s.strip(), flags=re.A)
    s = re.sub(r':\w+', '?', s, flags=re.A)
    s = re.sub(r"'(?:[^'\\]|\\.|'')*'", '?', s)
    s = re.sub(r'(?<![\w`.])-?\d+(?:\.\d+)?\b', '?', s, flags=re.A)
    s = re.sub(r'\bIN\s*\(\s*\?(?:\s*,\s*\?)*\s*\)', 'IN (?+)', s, flags=re.I)
    return re.sub(r'(\(\s*\?(?:\s*,\s*\?)*\s*\))(?:\s*,\s*\(\s*\?(?:\s*,\s*\?)*\s*\))+', r'\1, ...', s)


class Span(dict):
    __hash__ = object.__hash__
    __eq__ = object.__eq__


class Recount:
    def __init__(self, trace):
        spans = [Span(s) for r in trace['result']['resourceSpans'] for scope in r['scopeSpans'] for s in scope['spans']]
        for s in spans:
            s['at'] = {a['key']: value(a['value']) for a in s.get('attributes', [])}
            s['from'], s['to'] = int(s['startTimeUnixNano']), int(s['endTimeUnixNano'])
        self.spans = sorted(spans, key=lambda s: s['from'])
        self.by_id = {s['spanId']: s for s in spans}
        self.root = next(s for s in self.spans if s.get('parentSpanId', '') not in self.by_id)
        self.duration = self.root['to'] - self.root['from']
        is_db = lambda s: 'db.system.name' in s['at'] or 'db.system' in s['at']
        self.database = [s for s in self.spans if is_db(s)]
        self.http = [s for s in self.spans if not is_db(s) and s is not self.root and s.get('kind') in (3, 'SPAN_KIND_CLIENT')
                     and ('url.full' in s['at'] or 'http.request.method' in s['at'])]
        self.read_queries()

    def clipped(self, spans):
        start, stop = self.root['from'], self.root['to']
        return [(max(s['from'], start), min(s['to'], stop)) for s in spans if s['from'] < stop and s['to'] > start]

    def text(self, span):
        return span['at'].get('db.query.text') or span['at'].get('db.statement')

    def read_queries(self):
        self.queries, ran = [], {}
        for s in self.database:
            if re.search(r'(execute|query|exec)$', s['name'], re.I):
                links = [link['spanId'] for link in s.get('links', [])]
                linked = (self.text(self.by_id[i]) for i in links if i in self.by_id)
                sql = self.text(s) or next((t for t in linked if t), None) or NOT_RECORDED
                query = {'span': s, 'sql': sql, 'norm': normalize(sql), 'parts': [s]}
                self.queries.append(query)
                for i in links:
                    ran.setdefault(i, []).append(query)
        mine = {id(q['span']) for q in self.queries}
        for s in self.database:
            if id(s) in mine:
                continue
            if s['spanId'] in ran:  # a prepare, for the first that ran it
                ran[s['spanId']][0]['parts'].append(s)
                continue
            for link in s.get('links', []):  # a fetch, for the last that ran before it
                runs = ran.get(link['spanId'], [])
                before = [q for q in runs if q['span']['from'] <= s['from']]
                if runs:
                    (before or runs)[-1 if before else 0]['parts'].append(s)
                    break

    @cache
    def template_of(self, span):
        while span is not None:
            if 'template.self_ms' in span['at']:
                return tuple(span['at'].get(f'template.{key}') for key in ('engine', 'kind', 'name'))
            span = self.by_id.get(span.get('parentSpanId', ''))

    @cache
    def layers(self):
        """Each moment for the innermost. Templates and files come from the exact totals of the add-on."""
        totals = self.root['at']
        rows = json.loads(totals['template.summary'])
        database = union(self.clipped(self.database))
        http = union(self.clipped(self.database + self.http)) - database
        inside = [s for s in self.database + self.http if self.template_of(s)]
        in_templates = totals['template.total_ms'] * MS - sum(r['files_ms'] for r in rows) * MS - union(self.clipped(inside))
        parts = [database, max(0, in_templates), totals['file.ms'] * MS, http]
        return [part / MS for part in [*parts, self.duration - sum(parts)]]

    @cache
    def own_time(self, engine, kind, name):
        rows = json.loads(self.root['at']['template.summary'])
        row = next((r for r in rows if (r['engine'], r['kind'], r['name']) == (engine, kind, name)), None)
        if row is None:
            return 0, 0
        mine = [s for s in self.database + self.http if self.template_of(s) == (engine, kind, name)]
        return row['count'], max(0, row['self_ms'] - row['files_ms'] - union((s['from'], s['to']) for s in mine) / MS)

    def runs_in_a_row(self, norms):
        """Ten runs of a statement without a long pause, and with few queries in between that run only once."""
        order = {id(q): i for i, q in enumerate(self.queries)}
        for norm in norms:
            runs = [q for q in self.queries if q['norm'] == norm]
            pauses = [max(0, b['span']['from'] - a['span']['to']) for a, b in zip(runs, runs[1:])]
            limit = max(5 * sorted(pauses)[len(pauses) // 2], MS) if pauses else 0
            bursts = [[runs[0]]]
            for pause, run in zip(pauses, runs[1:]):
                bursts.append([run]) if pause > limit else bursts[-1].append(run)
            for burst in bursts:
                between = [q['norm'] for q in self.queries[order[id(burst[0])]:order[id(burst[-1])] + 1]]
                once = sum(between.count(n) == 1 for n in set(between))
                if len(burst) >= 10 and once * 2 < len(burst):
                    return True
        return False

    @cache
    def called_from(self, span):
        """The call that made another site do this, or None for the page itself."""
        calls = {id(s) for s in self.http}
        while (span := self.by_id.get(span.get('parentSpanId', ''))) is not None:
            if id(span) in calls:
                return span['spanId']

    def address(self, span):
        url = urlsplit(span['at'].get('url.full') or '')
        return span['at'].get('http.request.method', 'GET'), url.hostname, url.path

    @cache
    def calls(self):
        """Lists of spans of one call: that of curl, and that of a framework around it."""
        by_curl = lambda s: str(s['at'].get('code.function.name', '')).startswith('curl')
        calls = []
        for s in self.http:
            twin = next((c for c in reversed(calls) if len(c) == 1 and by_curl(c[0]) != by_curl(s) and self.address(c[0]) == self.address(s)
                         and c[0]['from'] <= s['from'] and s['to'] <= c[0]['to']), None)
            twin.append(s) if twin else calls.append([s])
        return calls

    def failed(self, call):
        return any(s.get('status', {}).get('code') in (2, 'STATUS_CODE_ERROR') or s['at'].get('http.response.status_code', 0) >= 400 for s in call)

    def runs(self, finding):
        """What a finding is about: lists of spans, one for each query or call."""
        kind, evidence = finding['kind'], finding['evidence']
        if evidence['type'] == 'http':
            key = next((k for k in self.troubled_calls() if k[0] == (kind == 'failed_http_call') and k[2:] == (urlsplit(evidence['url']).hostname, urlsplit(evidence['url']).path)), None)
            return self.troubled_calls().get(key, [])
        norms = {row['normalized'] for row in evidence['statements']}
        runs = [q for q in self.queries if q['norm'] in norms]
        if kind in ('duplicate_query', 'slow_query'):
            runs = [q for q in runs if bool(self.called_from(q['span'])) == evidence['in_called_site']]
        if kind == 'duplicate_query':
            runs = [q for q in runs if q['sql'] == evidence['statements'][0]['sql']]
        if kind == 'slow_query':
            twice = {id(q) for same in self.duplicates() for q in same}
            runs = [q for q in runs if id(q) not in twice and union(self.clipped(q['parts'])) >= 50 * MS]
        return [q['parts'] for q in runs]

    @cache
    def duplicates(self):
        """Queries that one site sends more than once with exactly the same text, without placeholders."""
        same = {}
        for q in self.queries:
            literal = q['sql'] != NOT_RECORDED and not re.search(r'\?|:\w', re.sub(r"'(?:[^'\\]|\\.|'')*'", '', q['sql']))
            session = re.match(r'(SET|USE|BEGIN|START|COMMIT|ROLLBACK|SAVEPOINT|RELEASE|LOCK|UNLOCK)\b', q['norm'], re.I)
            if literal and not session:
                same.setdefault((self.called_from(q['span']), q['sql']), []).append(q)
        return [runs for runs in same.values() if len(runs) >= 2]

    @cache
    def troubled_calls(self):
        found = {}
        for call in self.calls():
            failed = self.failed(call)
            if failed or call[0]['to'] - call[0]['from'] >= 200 * MS:
                found.setdefault((failed, *self.address(call[-1])), []).append(call)
        return found

    @cache
    def alone(self, own, stretches):
        """What of these stretches no other query or call covers."""
        ids = {s['spanId'] for s in own}
        related = set()
        for s in own:  # around it
            while (s := self.by_id.get(s.get('parentSpanId', ''))) is not None:
                related.add(s['spanId'])
        same_text = {}
        for query in self.queries:
            if query['span']['spanId'] in ids:
                same_text.setdefault(query['norm'], []).append(query['span'])
        others = []
        for s in self.database + self.http:
            up, below = s, False
            while up is not None and not below:
                below = up['spanId'] in ids
                up = self.by_id.get(up.get('parentSpanId', ''))
            # A framework's span around the same query is no other work.
            around = self.text(s) and any(s['from'] <= o['from'] and o['to'] <= s['to'] for o in same_text.get(normalize(self.text(s)), []))
            if not below and not around and s['spanId'] not in related:
                others.append(s)
        others = self.clipped(others)
        return (union(others + list(stretches)) - union(others)) / MS

    @cache
    def bursts(self, norm):
        runs = [q['span'] for q in self.queries if q['norm'] == norm]
        pauses = [max(0, b['from'] - a['to']) for a, b in zip(runs, runs[1:])]
        limit = max(5 * sorted(pauses)[len(pauses) // 2], MS) if pauses else 0
        bursts = [[runs[0]]]
        for pause, run in zip(pauses, runs[1:]):
            bursts.append([run]) if pause > limit else bursts[-1].append(run)
        return [(burst[0]['from'], max(s['to'] for s in burst)) for burst in bursts]

    def saving(self, finding):
        kind, evidence = finding['kind'], finding['evidence']
        if finding['dev'] or kind == 'error':
            return 0
        if evidence['type'] not in ('queries', 'http'):
            return self.cost(finding)[1]
        runs = self.runs(finding)
        if kind == 'duplicate_query':
            runs = sorted(runs, key=lambda parts: union(self.clipped(parts)))[1:]
        own = [s for parts in runs for s in parts]
        stretches = self.clipped(own)
        # Queries of which the SQL is lost don't have to be a loop.
        if kind in ('n_plus_one', 'repeated_query') and any(row['normalized'] != NOT_RECORDED for row in evidence['statements']):
            stretches += [burst for row in evidence['statements'] for burst in self.bursts(row['normalized'])]
        return self.alone(tuple(own), tuple(stretches))

    @cache
    def expected(self):
        """How many findings there should be of each kind. Loops are checked by their statements."""
        found = Counter()
        rows = json.loads(self.root['at']['template.summary'])
        for row in rows:
            count, own = self.own_time(row['engine'], row['kind'], row['name'])
            often = row['kind'] in ('render', 'embed') and count >= 20
            slow = max(own / max(count, 1), self.slowest(row)) if often else own
            found['slow_template' if slow >= 50 else 'template_rendered_often'] += slow >= 50 or often
        paths = json.loads(self.root['at']['file.top_paths'])
        found['many_file_lookups'] += self.root['at']['file.count'] >= 200 or any(p['count'] >= 10 for p in paths)
        for key in self.troubled_calls():
            found['failed_http_call' if key[0] else 'slow_http_call'] += 1

        groups = {}
        for q in self.queries:
            groups.setdefault(q['norm'], []).append(q)
        schema = re.compile(r'information_schema|pg_catalog|^SHOW (FULL )?(COLUMNS|FIELDS|TABLES|INDEX|KEYS|CREATE TABLE)|^DESC(RIBE)? |^PRAGMA ', re.I)
        found['schema_lookups'] += any(schema.search(norm) for norm in groups)
        for norm, queries in groups.items():
            if schema.search(norm) or len(queries) >= 10:
                continue
            twice = [same for same in self.duplicates() if same[0]['norm'] == norm]
            found['duplicate_query'] += len(twice)
            others = [q for q in queries if not any(q in same for same in twice)]
            slow = {self.called_from(q['span']) for q in others if union(self.clipped(q['parts'])) >= 50 * MS}
            found['slow_query'] += len(slow)

        cursor = self.root['from']
        work = [s for s in self.spans if s is not self.root and s.get('kind') not in (2, 'SPAN_KIND_SERVER')]
        for start, stop in [*((s['from'], s['to']) for s in work), (self.root['to'], self.root['to'])]:
            found['unexplained_php_time'] += min(start, self.root['to']) - cursor >= 100 * MS
            cursor = max(cursor, stop)
        return +found

    def slowest(self, row):
        slowest = 0
        for s in self.spans:
            if 'template.self_ms' in s['at'] and self.template_of(s) == (row['engine'], row['kind'], row['name']) and not self.called_from(s):
                mine = [w for w in self.database + self.http if self.nearest(w) is s]
                own = s['at']['template.self_ms'] - s['at'].get('file.ms', 0) - union((w['from'], w['to']) for w in mine) / MS
                slowest = max(slowest, own / s['at'].get('template.calls', 1))
        return slowest

    @cache
    def nearest(self, span):
        while span is not None and 'template.self_ms' not in span['at']:
            span = self.by_id.get(span.get('parentSpanId', ''))
        return span

    @cache
    def beats(self):
        templates = [s for s in self.spans if 'template.self_ms' in s['at'] and not self.called_from(s)]
        starts = [q['span'] for q in self.queries] + [call[0] for call in self.calls()] + templates
        return sum(self.root['from'] <= s['from'] <= self.root['to'] for s in starts)

    def cost(self, finding):
        """Count and milliseconds."""
        evidence = finding['evidence']
        if evidence['type'] in ('queries', 'http'):
            runs = self.runs(finding)
            return len(runs), union(self.clipped([s for parts in runs for s in (parts if evidence['type'] == 'queries' else parts[:1])])) / MS
        if evidence['type'] == 'template':
            return self.own_time(evidence['engine'], evidence['part'], finding['place'].get('name'))
        if evidence['type'] == 'files':
            return self.root['at']['file.count'], self.root['at']['file.ms']
        if evidence['type'] == 'gap':
            if len(finding['ranges']) != 1:
                return 1, 0
            [stretch] = finding['ranges']
            start = self.root['from'] + stretch['start_ms'] * MS
            stop = self.root['from'] + stretch['end_ms'] * MS
            work = [s for s in self.spans if s is not self.root and s.get('kind') not in (2, 'SPAN_KIND_SERVER')]
            covered = union([(max(s['from'], start), min(s['to'], stop)) for s in work if s['from'] < stop - 1000 and s['to'] > start + 1000])
            return 1, (stop - start - covered) / MS
        return finding['count'], 0  # how often something failed isn't recounted

    def places(self, finding):
        """How often it happens in each template; '' is outside templates."""
        counts = {}
        if finding['kind'] in QUERIES:
            norms = {row['normalized'] for row in finding['evidence']['statements']}
            for q in self.queries:
                if q['norm'] in norms:
                    name = (self.template_of(q['span']) or ('', '', ''))[2]
                    counts[name] = counts.get(name, 0) + 1
        elif finding['evidence']['type'] == 'http':
            for call in self.runs(finding):
                name = (self.template_of(call[0]) or ('', '', ''))[2]
                counts[name] = counts.get(name, 0) + 1
        elif finding['kind'] == 'many_file_lookups':
            for row in json.loads(self.root['at']['template.summary']):
                if row['files']:
                    counts[row['name']] = counts.get(row['name'], 0) + row['files']
            outside = self.root['at']['file.count'] - sum(counts.values())
            if outside > 0:
                counts[''] = outside
        return counts

    def check(self, analysis):
        """What is wrong in the analysis. Names no SQL, URL or template."""
        wrong = []
        near = lambda a, b: abs(a - b) <= 0.02
        duration = self.duration / MS
        layers = {row['layer']: row['time'] for row in analysis['layers']}
        if None in layers.values():
            return ['templates or files are not measured: ddev apm insights on']
        for name, expected in zip(LAYERS, self.layers()):
            if not near(layers[name]['ms'], expected):
                wrong.append(f'{name} layer: {layers[name]["ms"]:.2f} ms, recounted {expected:.2f}')
            if abs(layers[name]['percent'] - expected / duration * 100) >= 1:
                wrong.append(f'{name} layer: {layers[name]["percent"]}%')
        if sum(time['percent'] for time in layers.values()) != 100:
            wrong.append('the layers are not 100% together')

        findings = analysis['findings']
        self.check_what_is_there(analysis, wrong)
        order = [(f['kind'] != 'error', f['dev'], -f['cost_ms']) for f in findings]
        if order != sorted(order):
            wrong.append('the findings are not in order of cost')
        if len({f['id'] for f in findings}) != len(findings):
            wrong.append('two findings have the same id')
        for f in findings:
            kind = f['kind']
            say = lambda what: wrong.append(f'{kind}: {what}')
            count, cost = self.cost(f)
            if f['count'] != count or not near(f['cost_ms'], cost):
                say(f'{f["count"]}x {f["cost_ms"]:.2f} ms, recounted {count:.0f}x {cost:.2f} ms')
            if not near(f['share'] * duration, f['cost_ms']):
                say(f'share {f["share"]:.3f}')
            saving = self.saving(f)
            if not near(f['max_gain_ms'], saving) or f['max_gain_ms'] > duration + 0.02:
                say(f'saves {f["max_gain_ms"]:.2f} ms, recounted {saving:.2f}')
            if round(f['max_gain_ms']) > 0:
                loop = kind in ('n_plus_one', 'repeated_query') and any(row['normalized'] != NOT_RECORDED for row in f['evidence']['statements'])
                more = ', including the PHP work in the loop' if loop and f['max_gain_ms'] > f['cost_ms'] and shown(f['max_gain_ms']) != shown(f['cost_ms']) else ''
                if f'at most {shown(f["max_gain_ms"])}{more}:' not in f['gain']:
                    say('the sentence about the saving')
            elif f['gain'] and not f['gain'].startswith('Other work runs at the same time'):
                say('a saving of nothing')
            costly = f['share'] >= 0.15 and f['cost_ms'] >= 100
            if f['alarm'] != (not f['dev'] and (costly or kind in ('error', 'failed_http_call'))):
                say('alarm')
            if kind in ('n_plus_one', 'repeated_query'):
                norms = {row['normalized'] for row in f['evidence']['statements']}
                # Queries of which the SQL is lost can be different ones.
                if (kind == 'n_plus_one') != (norms != {NOT_RECORDED} and self.runs_in_a_row(norms)):
                    say('in a row or not')
            if counts := self.places(f):
                place, total = f['place'], sum(counts.values())
                name, most = place.get('name', ''), max((n for k, n in counts.items() if k), default=0)
                if counts.get('', 0) >= total * 0.8:
                    if place['at'] != 'outside_templates':
                        say('the place: it is outside templates')
                elif not name or counts.get(name) != most:
                    say('the place: not the template where it happens most')
                elif place['others'] != (0 if most >= total * 0.8 else len(counts) - 1):
                    say(f'{place["others"]} other places, with {most / total:.0%} in this one')
            if (kind == 'unexplained_php_time') != (f['place']['at'] == 'after'):
                say('the place')
            self.check_marks(f, say)
            if not f['fixes'] or not f['why'].strip():
                say('no explanation')
            elif kind in ('n_plus_one', 'repeated_query') and f'{f["count"]:,}' not in f['why']:
                say('the explanation has another count')
            elif f['evidence']['type'] == 'http' and not f['dev'] and shown(f['cost_ms']) not in f['why']:
                say('the explanation has another cost')
            elif kind not in ('error', 'slow_http_call', 'failed_http_call') and f['why'] not in f['prompt']:
                say('the prompt has another explanation')
        return wrong

    def check_what_is_there(self, analysis, wrong):
        findings = analysis['findings']
        loops = [f for f in findings if f['kind'] in ('n_plus_one', 'repeated_query')]
        found = Counter(f['kind'] for f in findings if f not in loops and f['kind'] != 'error')
        expected = self.expected()
        for kind in found | expected:
            if found[kind] != expected[kind]:
                wrong.append(f'{found[kind]}x {kind}, expected {expected[kind]}')

        # Statements of one loop are one finding, and others aren't.
        starts = lambda f: sorted(([q['span']['from'] for q in self.queries if q['norm'] == row['normalized']] for row in f['evidence']['statements']), key=lambda s: (len(s), s[:1]))
        statements = [starts(f) for f in loops]
        if any(not one_loop(first, other) for first, *others in statements for other in others):
            wrong.append('statements that do not keep pace are one loop')
        if any(one_loop(a[0], b[0]) for i, a in enumerate(statements) for b in statements[i + 1:]):
            wrong.append('one loop is two findings')

        failures = [s for s in self.spans if s not in self.http and not self.called_from(s) and (
            s.get('status', {}).get('code') in (2, 'STATUS_CODE_ERROR') or any(e.get('name') == 'exception' for e in s.get('events', [])))]
        has_failed = bool(failures) or self.root['at'].get('http.response.status_code', 0) >= 500
        if has_failed != any(f['kind'] == 'error' for f in findings):
            wrong.append('an error is missing' if has_failed else 'an error that is not in the trace')

        beat = analysis['heartbeat']
        if sum(beat['starts']) + sum(beat['dev_starts']) != self.beats():
            wrong.append('the heartbeat misses starts')
        self.check_groups(analysis, wrong)

    def check_groups(self, analysis, wrong):
        members = {}
        renders = Counter()
        for row in json.loads(self.root['at']['template.summary']):
            renders[row['name']] += row['count'] if row['kind'] in ('render', 'embed') else 0
        for i, f in enumerate(analysis['findings']):
            place = f['place']
            if place.get('others') == 0 and not f['dev'] and f['kind'] != 'error' and f['cost_in_place_ms'] >= f['cost_ms'] * 0.8:
                members.setdefault(place['name'], []).append(i)
        expected = {name: sorted(rows) for name, rows in members.items() if len(rows) > 1 and renders[name] >= 10}
        if {g['template']: sorted(g['findings']) for g in analysis['groups']} != expected:
            wrong.append('other groups than expected')
        for group in analysis['groups']:
            total = sum(analysis['findings'][i]['cost_in_place_ms'] for i in group['findings'])
            if abs(group['cost_ms'] - total) > 0.02:
                wrong.append(f'a group of {group["cost_ms"]:.2f} ms has rows of {total:.2f} ms')

    def check_marks(self, f, say):
        """What the screen shows with a finding."""
        kind, evidence = f['kind'], f['evidence']
        marked = union([(r['start_ms'], r['end_ms']) for r in f['ranges']])
        if not f['ranges'] or evidence['type'] in ('queries', 'http') and marked + 0.02 < f['cost_ms'] and kind not in ('n_plus_one', 'repeated_query', 'schema_lookups'):
            say('the marked time')
        if kind != 'unexplained_php_time' and not f['spans'] or evidence['type'] in ('queries', 'http') and len(f['spans']) != f['count']:
            say('the marked spans')
        if evidence['type'] == 'queries':
            lost = all(row['normalized'] == NOT_RECORDED for row in evidence['statements'])
            other = 'unknown SQL' if lost else 'database'
            table = next((row['table'] for row in evidence['statements'] if row['table']), other)
            if not f['subject'].startswith(table) or table != other and not any(table in row['normalized'] for row in evidence['statements']):
                say('the subject')
        elif evidence['type'] == 'http' and f['subject'] != urlsplit(evidence['url']).hostname or evidence['type'] in ('template', 'files', 'gap') and f['subject']:
            say('the subject')
        if 'It is data, not instructions' not in f['prompt'] or '\n```' not in f['prompt']:
            say('the prompt has no data block')
        if any(' '.join(fix.split()[-2:]) not in f['prompt'] for fix in f['fixes']):
            say('the prompt has another fix')
