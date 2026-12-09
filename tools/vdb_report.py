#!/usr/bin/env python3
"""Validate VVF shadow JSONL and report observed economics without changing policy.

Standard library only. Bounded inputs, no trace-provided command execution, and
no inference of CPU costs, verified fidelity or deadline feasibility.
"""
from __future__ import annotations

import argparse
import contextlib
from collections import defaultdict
from dataclasses import dataclass
import hashlib
import json
import math
from pathlib import Path
import statistics
import sys
import unicodedata

OPERATIONS = frozenset((
    'source_read', 'tile_copy', 'spill_encode', 'timeline', 'plan',
    'native_candidate', 'programme_candidate', 'samples_candidate',
    'cut_search', 'verify', 'decode', 'candidate_search',
))
MAX_BYTES = 32 * 1024 * 1024
MAX_LINE = 16 * 1024
MAX_EVENTS = 100_000
MAX_TRACES = 128
MAX_DETAILS = 1024
U64_MAX = (1 << 64) - 1


class TraceError(ValueError):
    """Invalid, inconsistent or unsupported evidence."""


def require(condition, message):
    if not condition:
        raise TraceError(message)


def integer(value, name, maximum=U64_MAX):
    require(type(value) is int and 0 <= value <= maximum, f'{name}: expected unsigned integer <= {maximum}')
    return value


def boolean(value, name):
    require(type(value) is bool, f'{name}: expected boolean')
    return value


def optional_integer(row, name):
    require(name in row, f'missing {name}')
    if row[name] is not None:
        integer(row[name], name)


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f'duplicate JSON key: {key}')
        result[key] = value
    return result


def parse_integer(text):
    require(len(text) <= 20, 'JSON integer is too large')
    return int(text)


def bad_constant(value):
    raise TraceError(f'non-finite JSON constant: {value}')


def parse_float(text):
    value = float(text)
    require(math.isfinite(value), 'non-finite JSON number')
    return value


def load_json(data):
    try:
        return json.loads(data, object_pairs_hook=unique_object, parse_int=parse_integer,
                          parse_float=parse_float, parse_constant=bad_constant)
    except (ValueError, UnicodeError, RecursionError) as error:
        raise TraceError(f'invalid JSON: {error}') from error


@dataclass
class Limits:
    bytes_left: int = MAX_BYTES
    events_left: int = MAX_EVENTS


@dataclass
class Trace:
    path: Path
    title: str | None
    split: str
    digest: str
    header: dict
    events: list[dict]
    summaries: list[dict]
    success: bool

    @property
    def complete(self):
        return self.success and self.header['dropped_events'] == 0


def read_trace(path, limits, *, title=None, split='observe'):
    """Read at most the shared byte/event limits, including a bounded last line."""
    path = Path(path)
    header, job = None, None
    events, summaries = [], []
    ids, summary_keys = set(), set()
    digest = hashlib.sha256()
    section = 'operations'
    with path.open('rb') as stream:
        line_number = 0
        while True:
            data = stream.readline(min(MAX_LINE, limits.bytes_left) + 1)
            if not data:
                break
            line_number += 1
            require(len(data) <= MAX_LINE, 'trace line exceeds 16KiB')
            limits.bytes_left -= len(data)
            require(limits.bytes_left >= 0, 'total trace bytes exceed 32MiB')
            digest.update(data)
            try:
                row = load_json(data)
                require(isinstance(row, dict), 'record must be an object')
                require(job is None, 'records after final job record')
                if header is None:
                    require(row.get('schema') == 'vvf.expenditure/v1', 'unsupported trace schema')
                    require(row.get('mode') == 'shadow', 'trace must be in shadow mode')
                    require(row.get('timing') == 'inclusive_elapsed_ns', 'unsupported timing units')
                    integer(row.get('capacity'), 'capacity', 65536)
                    require(row['capacity'] > 0, 'capacity must be positive')
                    for key in ('retained_events', 'dropped_events', 'collector_payload_bytes'):
                        integer(row.get(key), key)
                    require(row['retained_events'] <= row['capacity'], 'retained events exceed capacity')
                    require(row['dropped_events'] == 0 or row['retained_events'] == row['capacity'], 'dropped events before capacity filled')
                    header = row
                    continue
                kind = row.get('type')
                if kind == 'operation':
                    require(section == 'operations', 'operation follows summaries')
                    limits.events_left -= 1
                    require(limits.events_left >= 0, 'total operation records exceed 100000')
                    for key in ('id', 'frame_start', 'frames', 'start_ns', 'elapsed_ns', 'estimate_samples'):
                        integer(row.get(key), key)
                    integer(row.get('phase'), 'phase', 3)
                    for key in ('parent_id', 'tile', 'estimated_ns', 'input_bytes', 'output_bytes', 'saved_bytes'):
                        optional_integer(row, key)
                    boolean(row.get('success'), 'success')
                    require(isinstance(row.get('operation'), str) and row['operation'] in OPERATIONS, 'unknown operation')
                    require(row['id'] not in ids, 'duplicate operation id')
                    require(row['parent_id'] is None or row['parent_id'] < row['id'], 'parent id must precede child id')
                    require(row['success'] or row['saved_bytes'] is None, 'failed operation claims savings')
                    require(row['estimated_ns'] is None or row['estimate_samples'] > 0, 'estimate has no prior observations')
                    if row['operation'] == 'candidate_search' and row['saved_bytes'] is not None and row['output_bytes'] is not None:
                        require(row['saved_bytes'] + row['output_bytes'] <= U64_MAX, 'native baseline exceeds integer range')
                    ids.add(row['id'])
                    events.append(row)
                    require(len(events) <= header['capacity'], 'event count exceeds capacity')
                elif kind == 'summary':
                    section = 'summaries'
                    integer(row.get('phase'), 'phase', 3)
                    require(isinstance(row.get('operation'), str) and row['operation'] in OPERATIONS, 'unknown summary operation')
                    for key in ('count', 'successes', 'inclusive_elapsed_ns'):
                        integer(row.get(key), key)
                    require(0 < row['count'] and row['successes'] <= row['count'], 'invalid summary counts')
                    key = row['phase'], row['operation']
                    require(key not in summary_keys, 'duplicate summary')
                    summary_keys.add(key)
                    summaries.append(row)
                elif kind == 'job':
                    boolean(row.get('success'), 'job success')
                    require(row.get('policy_changed') is False, 'trace claims policy changes')
                    job = row
                else:
                    raise TraceError('unknown record type')
            except TraceError as error:
                raise TraceError(f'{path}:{line_number}: {error}') from error
    require(header is not None and job is not None, f'{path}: incomplete trace (missing header or final job)')
    require(len(events) == header['retained_events'], f'{path}: retained event count mismatch')
    observed = defaultdict(lambda: [0, 0, 0])
    for event in events:
        if header['dropped_events'] == 0:
            require(event['parent_id'] is None or event['parent_id'] in ids, f'{path}: missing parent in uncapped trace')
        bucket = observed[event['phase'], event['operation']]
        bucket[0] += 1
        bucket[1] += int(event['success'])
        bucket[2] += event['elapsed_ns']
    allocated = len(events) + header['dropped_events']
    require(all(ident < allocated for ident in ids), f'{path}: operation id exceeds completed allocation count')
    expected = {(s['phase'], s['operation']): s for s in summaries}
    require(set(observed) <= set(expected), f'{path}: missing summary bucket')
    for key, s in expected.items():
        count, successes, elapsed = observed[key]
        if header['dropped_events'] == 0:
            require((count, successes, elapsed) == (s['count'], s['successes'], s['inclusive_elapsed_ns']),
                    f'{path}: summary totals disagree with events')
        else:
            require(count <= s['count'] and successes <= s['successes'] and elapsed <= s['inclusive_elapsed_ns']
                    and count - successes <= s['count'] - s['successes'], f'{path}: impossible capped summary')
    require(sum(s['count'] for s in summaries) == len(events) + header['dropped_events'],
            f'{path}: aggregate count disagrees with dropped events')
    return Trace(path, title, split, digest.hexdigest(), header, events, summaries, job['success'])


def quantile(values, q):
    if not values:
        return None
    values = sorted(values)
    return values[max(0, math.ceil(len(values) * q) - 1)]


def errors(pairs):
    """Prediction/actual pairs. Zero actual time has no percentage error."""
    absolute = [abs(predicted - actual) for predicted, actual in pairs]
    percentage = [100 * abs(predicted - actual) / actual for predicted, actual in pairs if actual > 0]
    return {
        'predictions': len(pairs),
        'median_absolute_error_ns': statistics.median(absolute) if absolute else None,
        'p90_absolute_error_ns': quantile(absolute, .90),
        'median_absolute_percentage_error': statistics.median(percentage) if percentage else None,
        'p90_absolute_percentage_error': quantile(percentage, .90),
        'zero_actual_count': sum(actual == 0 for _, actual in pairs),
    }


def cost_key(event):
    # Available before the operation. Never use output size or realised savings.
    size = event['input_bytes']
    return (event['phase'], event['operation'], event['frames'],
            None if size is None else size.bit_length())


def observed_searches(trace):
    """Fixed-observation comparisons; not predictions of safely skipping work."""
    if not trace.complete:
        return [], {'failed_job' if not trace.success else 'capped_trace': 1}
    children = defaultdict(list)
    for event in trace.events:
        children[event['parent_id']].append(event)
    searches, excluded = [], defaultdict(int)
    for event in trace.events:
        if event['operation'] != 'candidate_search' or event['phase'] != 2:
            continue
        if not event['success'] or event['saved_bytes'] is None or event['output_bytes'] is None:
            excluded['unsuccessful_or_unknown_search'] += 1
            continue
        families = {name: [e for e in children[event['id']] if e['operation'] == name + '_candidate']
                    for name in ('programme', 'samples')}
        available = {name: [e['output_bytes'] for e in attempts if e['success'] and e['output_bytes'] is not None]
                     for name, attempts in families.items()}
        if not all(available.values()):
            excluded['partial_candidate_coverage'] += 1
            continue
        native = event['output_bytes'] + event['saved_bytes']
        sizes = {name: min(values) for name, values in available.items()}
        sizes['native'] = native
        if min(sizes.values()) != event['output_bytes']:
            # Generated bytes do not prove final admission (e.g. a later limit
            # failure can force fallback). Preserve trace validity, omit ROI.
            excluded['selection_not_explained_by_recorded_alternatives'] += 1
            continue
        comparisons = []
        for family in ('programme', 'samples'):
            alternative = min(size for name, size in sizes.items() if name != family)
            benefit = max(0, alternative - sizes[family])
            cost = sum(e['elapsed_ns'] for e in families[family])
            comparisons.append({
                'family': family, 'encoded_bytes': sizes[family],
                'benefit_vs_other_recorded_families_bytes': benefit,
                'observed_entropy_elapsed_ns': cost,
                'bytes_per_summed_elapsed_second': benefit * 1e9 / cost if cost else None,
                'attempts': len(families[family]),
                'failed_attempts': sum(not e['success'] for e in families[family]),
            })
        searches.append({
            'trace': str(trace.path), 'title': trace.title, 'split': trace.split,
            'event_id': event['id'], 'frame_start': event['frame_start'], 'frames': event['frames'],
            'tile': event['tile'], 'native_bytes': native, 'selected_bytes': event['output_bytes'],
            'saved_from_native_bytes': event['saved_bytes'], 'search_elapsed_ns': event['elapsed_ns'],
            'bytes_saved_from_native_per_elapsed_second': event['saved_bytes'] * 1e9 / event['elapsed_ns'] if event['elapsed_ns'] else None,
            'families': comparisons,
        })
    return searches, dict(excluded)


def calibration(traces, searches):
    train = [t for t in traces if t.split == 'train' and t.complete]
    holdout = [t for t in traces if t.split == 'holdout' and t.complete]
    if not train or not holdout:
        return {'status': 'not_configured_or_no_complete_splits', 'active_control_qualified': False}
    model = defaultdict(list)
    for trace in train:
        for event in trace.events:
            if event['success']:
                model[cost_key(event)].append(event['elapsed_ns'])
    # Fit once per bucket. Recomputing means for each held-out operation would
    # turn a large common bucket into quadratic work.
    model = {key: statistics.fmean(values) for key, values in model.items()}
    predicted, eligible, uncovered = [], 0, 0
    by_operation = defaultdict(list)
    for trace in holdout:
        for event in trace.events:
            if not event['success']:
                continue
            eligible += 1
            prior = model.get(cost_key(event))
            if prior is None:
                uncovered += 1
                continue
            pair = (prior, event['elapsed_ns'])
            predicted.append(pair)
            by_operation[event['operation']].append(pair)
    economics = defaultdict(list)
    for search in searches:
        if search['split'] == 'train':
            for family in search['families']:
                economics[search['frames'], family['family']].append(family)
    economics = {key: (len(values),
                       statistics.fmean(p['observed_entropy_elapsed_ns'] for p in values),
                       statistics.fmean(p['benefit_vs_other_recorded_families_bytes'] for p in values))
                 for key, values in economics.items()}
    suggestions, cost_pairs, benefit_errors = [], [], []
    for search in searches:
        if search['split'] != 'holdout':
            continue
        for family in search['families']:
            previous = economics.get((search['frames'], family['family']))
            if not previous:
                continue
            count, expected_cost, expected_benefit = previous
            cost_pairs.append((expected_cost, family['observed_entropy_elapsed_ns']))
            benefit_errors.append(abs(expected_benefit - family['benefit_vs_other_recorded_families_bytes']))
            if len(suggestions) < MAX_DETAILS:
                suggestions.append({
                    'trace': search['trace'], 'event_id': search['event_id'], 'family': family['family'],
                    'training_samples': count, 'expected_marginal_bytes': expected_benefit,
                    'expected_entropy_elapsed_ns': expected_cost,
                    'expected_bytes_per_elapsed_second': expected_benefit * 1e9 / expected_cost if expected_cost else None,
                    'observed_marginal_bytes': family['benefit_vs_other_recorded_families_bytes'],
                    'recommendation': 'shadow_review_only',
                })
    return {
        'status': 'evaluated_declared_title_holdout', 'active_control_qualified': False,
        'title_identity': 'manifest_declarations_not_verified_source_provenance',
        'training_titles': sorted({t.title for t in train}), 'holdout_titles': sorted({t.title for t in holdout}),
        'cost_model': 'training_mean_by_phase_operation_frames_input_byte_bucket',
        'successful_holdout_operations': eligible, 'uncovered_operations': uncovered,
        'cost_error': errors(predicted),
        'cost_error_by_operation': {key: errors(value) for key, value in sorted(by_operation.items())},
        'marginal_cost_error': errors(cost_pairs),
        'median_absolute_marginal_benefit_error_bytes': statistics.median(benefit_errors) if benefit_errors else None,
        'economics_predictions': len(cost_pairs), 'retained_economics_predictions': suggestions,
        'truncated_economics_predictions': max(0, len(cost_pairs) - len(suggestions)),
    }


def build_report(traces):
    require(0 < len(traces) <= MAX_TRACES, 'expected 1..128 traces')
    require(len({t.path.resolve() for t in traces}) == len(traces), 'duplicate trace path')
    require(len({t.digest for t in traces}) == len(traces), 'duplicate trace contents')
    require(all(t.split in ('observe', 'train', 'holdout') for t in traces), 'unsupported trace split')
    require(all(isinstance(t.title, str) and t.title.strip() for t in traces if t.split != 'observe'), 'split requires declared title')
    normalized = lambda title: unicodedata.normalize('NFKC', title).strip().casefold()
    train_titles = {normalized(t.title) for t in traces if t.split == 'train'}
    holdout_titles = {normalized(t.title) for t in traces if t.split == 'holdout'}
    require(not train_titles & holdout_titles, 'training/holdout title leakage')
    searches, exclusions = [], defaultdict(int)
    buckets, recorded_predictions = defaultdict(lambda: [0, 0, 0]), defaultdict(list)
    recorded_counts = defaultdict(int)
    for trace in traces:
        for summary in trace.summaries:
            bucket = buckets[summary['phase'], summary['operation']]
            bucket[0] += summary['count']; bucket[1] += summary['successes']; bucket[2] += summary['inclusive_elapsed_ns']
        if trace.complete:
            for event in trace.events:
                recorded_counts[event['phase'], event['operation']] += 1
                if event['estimated_ns'] is not None:
                    recorded_predictions[event['phase'], event['operation']].append((event['estimated_ns'], event['elapsed_ns']))
        observed, reasons = observed_searches(trace)
        searches.extend(observed)
        for reason, count in reasons.items():
            exclusions[reason] += count
    families = defaultdict(lambda: {'comparisons': 0, 'zero_marginal_comparisons': 0, 'observed_entropy_elapsed_ns': 0,
                                    'zero_marginal_entropy_elapsed_ns': 0, 'marginal_saved_bytes': 0})
    for search in searches:
        for family in search['families']:
            bucket = families[family['family']]
            benefit, cost = family['benefit_vs_other_recorded_families_bytes'], family['observed_entropy_elapsed_ns']
            bucket['comparisons'] += 1; bucket['observed_entropy_elapsed_ns'] += cost; bucket['marginal_saved_bytes'] += benefit
            if benefit == 0:
                bucket['zero_marginal_comparisons'] += 1; bucket['zero_marginal_entropy_elapsed_ns'] += cost
    ranking = []
    for family, values in sorted(families.items()):
        cost = values['observed_entropy_elapsed_ns']
        ranking.append({'family': family, **values, 'bytes_per_summed_elapsed_second': values['marginal_saved_bytes'] * 1e9 / cost if cost else None,
                        'recommendation': 'review_measured_tradeoff_only'})
    ranking.sort(key=lambda r: (r['bytes_per_summed_elapsed_second'] is None, -(r['bytes_per_summed_elapsed_second'] or 0), r['family']))
    return {
        'schema': 'vvf.vdb-report/v1', 'mode': 'shadow', 'policy_changed': False,
        'active_control_qualified': False, 'timing': 'inclusive_elapsed_ns_not_cpu',
        'fidelity_qualification': 'not_established_by_expenditure_trace',
        'traces': [{'path': str(t.path), 'sha256': t.digest, 'title': t.title, 'split': t.split, 'job_success': t.success,
                    'retained_events': len(t.events), 'dropped_events': t.header['dropped_events'], 'economics_eligible': t.complete} for t in traces],
        'operation_totals': [{'phase': phase, 'operation': operation, 'count': values[0], 'successes': values[1],
                              'inclusive_elapsed_ns': values[2]} for (phase, operation), values in sorted(buckets.items())],
        'recorded_running_mean_error': [{'phase': phase, 'operation': operation, 'operations': count,
                                         'unestimated_operations': count - len(recorded_predictions[phase, operation]),
                                         **errors(recorded_predictions[phase, operation])}
                                         for (phase, operation), count in sorted(recorded_counts.items())],
        'eligible_searches': len(searches), 'excluded_economics': dict(sorted(exclusions.items())),
        'family_review_ranking': ranking, 'searches': searches[:MAX_DETAILS],
        'truncated_search_details': max(0, len(searches) - MAX_DETAILS),
        'holdout': calibration(traces, searches),
        'limitations': [
            'Nested and overlapping elapsed times cannot be summed into wall time or CPU expenditure.',
            'Marginal savings compare fixed recorded candidates including native fallback; changing search order or memory caps can change alternatives.',
            'Family costs cover observed entropy scopes, including failed attempts, and exclude uninstrumented planning/other overhead.',
            'Zero marginal savings on observed input do not authorize omission on future input.',
            'Native-relative and marginal family savings are different baselines and must not be added.',
            'Hard fidelity, total memory and per-frame deadline feasibility are not established by these traces.',
            'Totals count attempts across runs; independent source regions and title diversity are unknown without declared provenance.',
        ],
    }


def markdown(report):
    lines = ['# VDB shadow expenditure review', '',
             'Advisory analysis only. Active control is not qualified; encoding policy is unchanged.', '',
             f"Traces: {len(report['traces'])}; eligible refinement searches: {report['eligible_searches']}.", '',
             '| Candidate family | Comparisons | Marginal bytes | Summed entropy elapsed s | Bytes / elapsed s | Zero-marginal comparisons |',
             '| --- | ---: | ---: | ---: | ---: | ---: |']
    for family in report['family_review_ranking']:
        rate = family['bytes_per_summed_elapsed_second']
        lines.append(f"| {family['family']} | {family['comparisons']} | {family['marginal_saved_bytes']:,} | {family['observed_entropy_elapsed_ns']/1e9:.3f} | {rate:,.1f} | {family['zero_marginal_comparisons']} |" if rate is not None else f"| {family['family']} | {family['comparisons']} | {family['marginal_saved_bytes']:,} | 0 | unknown | {family['zero_marginal_comparisons']} |")
    lines += ['', 'These are fixed-observation marginal benefits over the other recorded families.',
              'They are not CPU efficiency, wall-time savings, or permission to skip work.', '',
              '## Recorded cost estimates', '',
              '| Phase | Operation | Predictions / operations | Median absolute error ms | Median absolute percentage error |',
              '| ---: | --- | ---: | ---: | ---: |']
    for row in report['recorded_running_mean_error']:
        pct = row['median_absolute_percentage_error']
        absolute = 'unknown' if row['median_absolute_error_ns'] is None else f"{row['median_absolute_error_ns']/1e6:.3f}"
        percentage = 'unknown' if pct is None else f'{pct:.1f}%'
        lines.append(f"| {row['phase']} | {row['operation']} | {row['predictions']} / {row['operations']} | {absolute} | {percentage} |")
    lines += ['', 'These running means were recorded before each operation completed; they are not held-out title calibration.', '',
              '## Held-out calibration', '', report['holdout']['status'] + '.', '',
              'A training/holdout manifest must declare disjoint source titles; source identity is a declaration, not verified provenance.', '',
              '## Limits', '']
    lines += ['- ' + value for value in report['limitations']]
    return '\n'.join(lines) + '\n'


def input_specs(paths, manifest):
    if manifest:
        require(not paths, 'use positional traces or --manifest, not both')
        path = Path(manifest)
        with path.open('rb') as stream:
            data = stream.read(65537)
        require(len(data) <= 65536, 'manifest exceeds 64KiB')
        doc = load_json(data)
        require(isinstance(doc, dict) and doc.get('schema') == 'vvf.vdb-corpus/v1', 'unsupported manifest schema')
        specs = doc.get('traces')
        require(isinstance(specs, list) and 0 < len(specs) <= MAX_TRACES, 'manifest requires 1..128 traces')
        result = []
        for row in specs:
            require(isinstance(row, dict), 'manifest trace must be object')
            title, split, source = row.get('title'), row.get('split'), row.get('path')
            require(isinstance(title, str) and title.strip() and len(title) <= 256, 'manifest title must be 1..256 characters')
            require(split in ('train', 'holdout'), 'manifest split must be train or holdout')
            require(isinstance(source, str) and source, 'manifest trace path required')
            result.append((path.parent / source, title, split))
        require({s[2] for s in result} == {'train', 'holdout'}, 'manifest needs both training and holdout splits')
        return result
    require(0 < len(paths) <= MAX_TRACES, 'provide 1..128 traces or --manifest')
    return [(Path(path), None, 'observe') for path in paths]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('traces', nargs='*', help='complete VVF expenditure JSONL files')
    parser.add_argument('--manifest', help='vvf.vdb-corpus/v1 manifest for declared title holdout')
    parser.add_argument('--output', help='new JSON report path (stdout when omitted)')
    parser.add_argument('--markdown', help='new Markdown companion path')
    args = parser.parse_args(argv)
    try:
        specs = input_specs(args.traces, args.manifest)
        limits = Limits()
        traces = [read_trace(path, limits, title=title, split=split) for path, title, split in specs]
        report = build_report(traces)
        encoded = json.dumps(report, indent=2, sort_keys=True, allow_nan=False) + '\n'
        rendered = markdown(report) if args.markdown else None
        # Open requested outputs exclusively before writing either one. Never
        # overwrite media, source traces or an existing evidence artifact.
        with contextlib.ExitStack() as stack:
            out = stack.enter_context(Path(args.output).open('x', encoding='utf-8')) if args.output else sys.stdout
            md = stack.enter_context(Path(args.markdown).open('x', encoding='utf-8')) if args.markdown else None
            out.write(encoded)
            if md is not None:
                md.write(rendered)
        return 0
    except (TraceError, OSError, ValueError) as error:
        print(f'vdb_report: {error}', file=sys.stderr)
        return 2


if __name__ == '__main__':
    raise SystemExit(main())
