"""Evidence validation and counterfactual economics, including leakage guards."""
import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest

import vdb_report as v


def event(ident, operation, *, parent=None, elapsed=100, output=None, saved=None, estimate=None, success=True):
    return dict(type='operation', id=ident, parent_id=parent, phase=2, frame_start=0,
                frames=64, tile=0, operation=operation, start_ns=0, elapsed_ns=elapsed,
                estimated_ns=estimate, estimate_samples=int(estimate is not None),
                input_bytes=None, output_bytes=output, saved_bytes=saved, success=success,
                cpu_ns=None, peak_memory_bytes=None, fidelity_error=None)


def records(*, selected=700, programme=700, samples=800, sample_cost=40, job_success=True):
    # Cut search is a nested subset of the samples candidate, not added cost.
    events = [event(1, 'native_candidate', parent=0, elapsed=10),
              event(2, 'programme_candidate', parent=0, elapsed=20, output=programme),
              event(4, 'cut_search', parent=3, elapsed=30),
              event(3, 'samples_candidate', parent=0, elapsed=sample_cost, output=samples, estimate=20),
              event(0, 'candidate_search', elapsed=100, output=selected, saved=1000-selected)]
    summaries = []
    for op in sorted({e['operation'] for e in events}):
        group = [e for e in events if e['operation'] == op]
        summaries.append(dict(type='summary', phase=2, operation=op, count=len(group),
                              successes=sum(e['success'] for e in group), inclusive_elapsed_ns=sum(e['elapsed_ns'] for e in group)))
    header = dict(schema='vvf.expenditure/v1', mode='shadow', timing='inclusive_elapsed_ns',
                  capacity=64, retained_events=len(events), dropped_events=0, collector_payload_bytes=1024)
    return [header, *events, *summaries, dict(type='job', success=job_success, policy_changed=False)]


class ReportTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='vdb-report-test-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def trace(self, rows=None, name='trace.jsonl', **kwargs):
        path = self.root/name
        data = records() if rows is None else rows
        path.write_text(''.join(json.dumps(r)+'\n' for r in data))
        return v.read_trace(path, v.Limits(), **kwargs)

    def report(self, rows=None):
        return v.build_report([self.trace(rows)])

    def test_marginal_benefit_uses_other_candidate_and_does_not_double_count_nested_work(self):
        report = self.report()
        search = report['searches'][0]
        self.assertEqual(search['saved_from_native_bytes'], 300)
        programme, samples = search['families']
        self.assertEqual(programme['benefit_vs_other_recorded_families_bytes'], 100)
        self.assertEqual(samples['benefit_vs_other_recorded_families_bytes'], 0)
        self.assertEqual(samples['observed_entropy_elapsed_ns'], 40)
        self.assertFalse(report['active_control_qualified'])
        self.assertEqual(report['holdout']['status'], 'not_configured_or_no_complete_splits')

    def test_tied_candidates_have_zero_marginal_benefit(self):
        report = self.report(records(samples=700))
        self.assertTrue(all(f['marginal_saved_bytes'] == 0 for f in report['family_review_ranking']))

    def test_failed_job_cannot_claim_economics_but_keeps_costs(self):
        report = self.report(records(job_success=False))
        self.assertEqual(report['eligible_searches'], 0)
        self.assertTrue(report['operation_totals'])
        self.assertEqual(report['recorded_running_mean_error'], [])

    def test_capped_trace_keeps_summaries_and_missing_parent_but_excludes_economics(self):
        rows = records()
        rows[0].update(capacity=1, retained_events=1, dropped_events=4)
        rows = [rows[0], rows[1], *[r for r in rows if r.get('type') in ('summary', 'job')]]
        report = self.report(rows)
        self.assertEqual(report['eligible_searches'], 0)
        self.assertEqual(report['excluded_economics']['capped_trace'], 1)
        self.assertEqual(sum(s['count'] for s in report['operation_totals']), 5)

    def test_summary_mismatch_is_rejected(self):
        rows = records(); next(r for r in rows if r.get('type') == 'summary')['inclusive_elapsed_ns'] += 1
        with self.assertRaisesRegex(v.TraceError, 'summary totals'):
            self.trace(rows)

    def test_missing_or_later_parent_is_rejected(self):
        for parent in (99, 1):
            with self.subTest(parent=parent):
                rows = records(); rows[1]['parent_id'] = parent
                with self.assertRaises(v.TraceError): self.trace(rows)

    def test_missing_earlier_parent_is_rejected_without_drops(self):
        rows = records(); rows[1].update(id=100, parent_id=99)
        with self.assertRaisesRegex(v.TraceError, 'missing parent'):
            self.trace(rows)

    def test_duplicate_ids_and_records_after_job_are_rejected(self):
        rows = records(); rows[2]['id'] = rows[1]['id']
        with self.assertRaisesRegex(v.TraceError, 'duplicate operation'): self.trace(rows)
        rows = records(); rows.append(rows[-1])
        with self.assertRaisesRegex(v.TraceError, 'after final job'): self.trace(rows)

    def test_incomplete_trace_is_rejected(self):
        with self.assertRaisesRegex(v.TraceError, 'incomplete trace'): self.trace(records()[:-1])

    def test_boolean_is_not_an_integer_and_bad_operation_type_is_rejected(self):
        for field, value in [('elapsed_ns', True), ('operation', []), ('elapsed_ns', -1), ('elapsed_ns', 1.5)]:
            rows = records(); rows[1][field] = value
            with self.subTest(field=field, value=value), self.assertRaises(v.TraceError): self.trace(rows)

    def test_duplicate_json_keys_and_non_finite_constants_are_rejected(self):
        for text in ('{"x":1,"x":2}', '{"x":NaN}', '{"x":1e999}', '{"x":'+'1'*100+'}'):
            with self.assertRaises(v.TraceError): v.load_json(text)

    def test_schema_timing_and_policy_changes_are_rejected(self):
        for index, field, value in [(0, 'schema', 'vvf.expenditure/v999'), (0, 'timing', 'cpu_ns'), (-1, 'policy_changed', True)]:
            rows = records(); rows[index][field] = value
            with self.subTest(field=field), self.assertRaises(v.TraceError): self.trace(rows)

    def test_reader_resource_limits_are_enforced(self):
        trace = self.trace()
        with self.assertRaisesRegex(v.TraceError, 'total operation'): v.read_trace(trace.path, v.Limits(events_left=1))
        with self.assertRaisesRegex(v.TraceError, 'total trace bytes'): v.read_trace(trace.path, v.Limits(bytes_left=10))
        path = self.root/'long.jsonl'; path.write_text('x'*(v.MAX_LINE+1))
        with self.assertRaisesRegex(v.TraceError, 'line exceeds'): v.read_trace(path, v.Limits())

    def test_zero_actual_and_zero_cost_are_explicit_unknown_rates(self):
        result = v.errors([(10, 0)])
        self.assertEqual(result['zero_actual_count'], 1)
        self.assertIsNone(result['median_absolute_percentage_error'])
        rows = records(sample_cost=0)
        report = self.report(rows)
        self.assertIsNone(report['searches'][0]['families'][1]['bytes_per_summed_elapsed_second'])
        json.dumps(report, allow_nan=False)

    def test_partial_candidate_coverage_and_unexplained_selection_are_not_ranked(self):
        rows = records(); sample = next(r for r in rows if r.get('operation') == 'samples_candidate' and r.get('type') == 'operation')
        sample.update(output_bytes=None)
        report = self.report(rows)
        self.assertEqual(report['excluded_economics']['partial_candidate_coverage'], 1)
        report = self.report(records(selected=900))
        self.assertEqual(report['excluded_economics']['selection_not_explained_by_recorded_alternatives'], 1)

    def test_running_mean_errors_are_derived_from_recorded_prior_estimate(self):
        report = self.report()
        estimate = next(e for e in report['recorded_running_mean_error'] if e['operation'] == 'samples_candidate')
        self.assertEqual(estimate['median_absolute_error_ns'], 20)
        self.assertEqual(estimate['median_absolute_percentage_error'], 50)

    def test_training_predictions_do_not_use_holdout_cost_or_benefit(self):
        train = self.trace(name='train.jsonl', title='first title', split='train')
        held = self.trace(records(selected=600, programme=600, sample_cost=400), 'held.jsonl', title='second title', split='holdout')
        report = v.build_report([train, held])
        calibration = report['holdout']
        sample = next(p for p in calibration['retained_economics_predictions'] if p['family'] == 'samples')
        self.assertEqual(sample['expected_entropy_elapsed_ns'], 40)
        self.assertEqual(sample['expected_marginal_bytes'], 0)
        programme = next(p for p in calibration['retained_economics_predictions'] if p['family'] == 'programme')
        self.assertEqual(programme['expected_marginal_bytes'], 100)
        self.assertEqual(programme['observed_marginal_bytes'], 200)
        self.assertEqual(calibration['cost_error']['predictions'], 5)
        self.assertFalse(calibration['active_control_qualified'])

    def test_title_leakage_is_rejected_across_case_and_whitespace(self):
        train = self.trace(name='train.jsonl', title='Same Title', split='train')
        held = self.trace(records(sample_cost=41), 'held.jsonl', title=' same title ', split='holdout')
        with self.assertRaisesRegex(v.TraceError, 'title leakage'): v.build_report([train, held])

    def test_duplicate_trace_contents_and_path_are_rejected(self):
        a = self.trace(); b = self.trace(name='other.jsonl')
        with self.assertRaisesRegex(v.TraceError, 'contents'): v.build_report([a, b])
        with self.assertRaisesRegex(v.TraceError, 'path'): v.build_report([a, a])

    def test_holdout_unseen_features_remain_uncovered(self):
        train = self.trace(name='train.jsonl', title='one', split='train')
        rows = records(sample_cost=41)
        for row in rows:
            if row.get('type') == 'operation': row['frames'] = 17
        held = self.trace(rows, 'held.jsonl', title='two', split='holdout')
        report = v.build_report([train, held])
        self.assertEqual(report['holdout']['uncovered_operations'], 5)
        self.assertEqual(report['holdout']['cost_error']['predictions'], 0)

    def test_manifest_resolves_relative_paths_and_requires_both_splits(self):
        self.trace(name='train.jsonl'); self.trace(records(sample_cost=41), 'held.jsonl')
        manifest = self.root/'corpus.json'
        doc = {'schema': 'vvf.vdb-corpus/v1', 'traces': [dict(path='train.jsonl', title='one', split='train'), dict(path='held.jsonl', title='two', split='holdout')]}
        manifest.write_text(json.dumps(doc))
        specs = v.input_specs([], manifest)
        self.assertEqual(specs[0][0], self.root/'train.jsonl')
        with self.assertRaises(v.TraceError): v.input_specs(['unexpected'], manifest)
        doc['traces'].pop(); manifest.write_text(json.dumps(doc))
        with self.assertRaisesRegex(v.TraceError, 'both training'): v.input_specs([], manifest)

    def test_cli_writes_valid_reports_and_protects_existing_inputs(self):
        trace = self.trace(); out = self.root/'out.json'; md = self.root/'out.md'
        self.assertEqual(v.main([str(trace.path), '--output', str(out), '--markdown', str(md)]), 0)
        report = json.loads(out.read_text()); self.assertEqual(report['schema'], 'vvf.vdb-report/v1')
        self.assertIn('CPU efficiency', md.read_text())
        original = trace.path.read_bytes()
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(v.main([str(trace.path), '--output', str(trace.path)]), 2)
        self.assertEqual(trace.path.read_bytes(), original)


if __name__ == '__main__':
    unittest.main()
