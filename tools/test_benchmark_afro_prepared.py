#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Control-path tests; codec correctness is tested by Rust and real footage."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

HARNESS = Path(__file__).with_name("benchmark_afro_prepared.py").resolve()


class HarnessTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(prefix="vvf-prepared-harness-test-")
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.input = self.root / "input.vvf"
        self.input.write_bytes(b"test")
        self.probe = self.root / "probe"
        self.output = self.root / "report.json"

    def run_probe(self, body):
        self.probe.write_text("#!/usr/bin/env python3\nimport sys,time,struct\n" + body)
        self.probe.chmod(0o700)
        return subprocess.run(
            ["python3", str(HARNESS), str(self.input), "--probe", str(self.probe),
             "--modes", "prepared", "progressive", "--rounds", "1", "--end", "1",
             "--timeout", "1", "--output", str(self.output)],
            capture_output=True, text=True, timeout=10,
            cwd=HARNESS.parent.parent,
        )

    def test_equal_outputs_publish_complete_json_atomically(self):
        result = self.run_probe("sys.stdout.buffer.write(b'RGBV'+struct.pack('<5I',1,1,1,24,1)+b'RGB')\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(self.output.read_text())
        self.assertTrue(report["all_outputs_equal_per_input"])
        self.assertEqual(len(report["runs"]), 2)
        self.assertEqual(list(self.root.glob(".report.json.*")), [])

    def test_mismatches_do_not_publish(self):
        result = self.run_probe("sys.stdout.buffer.write(b'RGBV'+struct.pack('<5I',1,1,1,24,1)+(b'AAA' if sys.argv[2]=='prepared' else b'BBB'))\n")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("output mismatch", result.stderr)
        self.assertFalse(self.output.exists())

    def test_successful_but_truncated_output_is_rejected(self):
        result = self.run_probe("sys.stdout.buffer.write(b'RGBV'+struct.pack('<5I',1,1,1,24,1))\n")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("truncated or oversized", result.stderr)
        self.assertFalse(self.output.exists())

    def test_timeout_does_not_publish(self):
        result = self.run_probe("time.sleep(5)\n")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("exited 124", result.stderr)
        self.assertFalse(self.output.exists())

    def test_existing_report_is_preserved(self):
        self.output.write_text("keep me\n")
        result = self.run_probe("raise RuntimeError('must not run')\n")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("output exists", result.stderr)
        self.assertEqual(self.output.read_text(), "keep me\n")


if __name__ == "__main__":
    unittest.main()
