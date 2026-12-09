"""Regression tests for strict corpus/WAV validation and coverage accounting."""
import hashlib
import json
import contextlib
import io
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

import audio_qualify as q


PCM_GUID = q.GUID_PCM
FLOAT_GUID = q.GUID_FLOAT


def wav_bytes(samples: bytes, *, bits: int = 16, channels: int = 1, rate: int = 48000,
              code: int = 1, extensible: bool = False, valid_bits: int | None = None,
              subtype: bytes | None = None, data_tag: bytes = b"data") -> bytes:
    width = bits // 8
    align = channels * width
    if extensible:
        fmt = (0xFFFE).to_bytes(2, "little") + channels.to_bytes(2, "little")
        fmt += rate.to_bytes(4, "little") + (rate * align).to_bytes(4, "little")
        fmt += align.to_bytes(2, "little") + bits.to_bytes(2, "little")
        fmt += (22).to_bytes(2, "little") + (valid_bits or bits).to_bytes(2, "little")
        fmt += (0).to_bytes(4, "little") + (subtype or PCM_GUID)
    else:
        fmt = code.to_bytes(2, "little") + channels.to_bytes(2, "little")
        fmt += rate.to_bytes(4, "little") + (rate * align).to_bytes(4, "little")
        fmt += align.to_bytes(2, "little") + bits.to_bytes(2, "little")
    chunks = b"fmt " + len(fmt).to_bytes(4, "little") + fmt
    chunks += data_tag + len(samples).to_bytes(4, "little") + samples
    if len(samples) & 1:
        chunks += b"\0"
    return b"RIFF" + (len(chunks) + 4).to_bytes(4, "little") + b"WAVE" + chunks


def entry(path: str, data: bytes, *, sid: str = "src-a", fmt: str = "pcm_s16le",
          bits: int = 16, rate: int = 48000, channels: int = 1,
          content: list[str] | None = None, classification: str = "original_lossless",
          origin: str = "origin-a", frames: int = 1) -> dict:
    return {"id": sid, "path": path, "provenance": "documented source record",
            "license": "permission recorded for local qualification",
            "sha256": hashlib.sha256(data).hexdigest(), "sample_format": fmt,
            "sample_rate": rate, "channels": channels,
            "frames": frames,
            "content_classes": content or ["music"],
            "classification": classification, "origin": origin}


class CanonicalWavTests(unittest.TestCase):
    def test_integer_pcm_sign_extension_for_all_supported_depths(self):
        cases = [
            (8, b"\x00\xff", [-128, 127], "pcm_u8"),
            (16, b"\x00\x80\xff\x7f", [-32768, 32767], "pcm_s16le"),
            (24, b"\x00\x00\x80\xff\xff\x7f", [-8388608, 8388607], "pcm_s24le"),
            (32, b"\x00\x00\x00\x80\xff\xff\xff\x7f", [-2147483648, 2147483647], "pcm_s32le"),
        ]
        for bits, samples, expected, name in cases:
            with self.subTest(bits=bits), tempfile.TemporaryDirectory() as td:
                p = Path(td) / "x.wav"
                p.write_bytes(wav_bytes(samples, bits=bits))
                actual = q.canonicalize_wav(p)
                self.assertEqual(actual["sample_format"], name)
                self.assertEqual([int.from_bytes(actual["canonical_pcm"][i:i + 4], "little", signed=True)
                                  for i in range(0, len(actual["canonical_pcm"]), 4)], expected)

    def test_float32_preserves_raw_ieee_words_and_extensible_pcm_is_checked(self):
        with tempfile.TemporaryDirectory() as td:
            p = Path(td) / "float.wav"
            bits = bytes.fromhex("0000c07f00000080")  # NaN payload, negative zero
            p.write_bytes(wav_bytes(bits, bits=32, code=3))
            self.assertEqual(q.canonicalize_wav(p)["canonical_pcm"], bits)
            p.write_bytes(wav_bytes(b"\x34\x12", bits=16, extensible=True))
            self.assertEqual(q.canonicalize_wav(p)["sample_format"], "pcm_s16le")
            p.write_bytes(wav_bytes(b"\x34\x12", bits=16, extensible=True, valid_bits=12))
            with self.assertRaisesRegex(q.QualificationError, "reduced valid precision"):
                q.canonicalize_wav(p)

    def test_malformed_extent_duplicate_chunks_and_unknown_guid_fail(self):
        with tempfile.TemporaryDirectory() as td:
            p = Path(td) / "bad.wav"
            valid = wav_bytes(b"\0\0")
            p.write_bytes(valid[:-1])
            with self.assertRaises(q.QualificationError):
                q.canonicalize_wav(p)
            chunks = valid[12:]
            fmt_chunk = chunks[:24]
            data_chunk = chunks[24:]
            duplicate = fmt_chunk + fmt_chunk + data_chunk
            p.write_bytes(b"RIFF" + (len(duplicate) + 4).to_bytes(4, "little") + b"WAVE" + duplicate)
            with self.assertRaisesRegex(q.QualificationError, "duplicate fmt"):
                q.canonicalize_wav(p)
            p.write_bytes(wav_bytes(b"\0\0", bits=16, extensible=True, subtype=b"x" * 16))
            with self.assertRaisesRegex(q.QualificationError, "subtype GUID"):
                q.canonicalize_wav(p)


class ManifestTests(unittest.TestCase):
    def test_balanced_profile_is_an_explicit_cli_profile(self):
        self.assertEqual(q.BUILTIN_PROFILES["balanced"], ["--profile", "balanced"])

    def test_release_comparison_uses_heldout_and_requires_complete_flac_runs(self):
        run_rows = lambda size: [{"exact": True, "encoded_bytes": size} for _ in range(3)]
        held = {"id": "held-a", "classification": "original_lossless", "split": "held_out",
                "sample_format": "pcm_s16le", "profiles": {"balanced": {
                    "encoded_bytes_median": 90,
                    "flac_references": {"flac-8": {"warmup": {"exact": True}, "runs": run_rows(100)},
                                         "flac-12": {"warmup": {"exact": True}, "runs": run_rows(95)}}}}}
        tuning = {"id": "tune", "classification": "original_lossless", "split": "tuning",
                  "sample_format": "pcm_s16le", "profiles": {"balanced": {
                      "encoded_bytes_median": 1, "flac_references": {}}}}
        result = q.summarize_release_comparison([held, tuning], "balanced")
        self.assertEqual([x["id"] for x in result["rows"]], ["held-a"])
        self.assertTrue(result["required_flac_references_pass"])
        self.assertTrue(result["compression_pass"])
        held["profiles"]["balanced"]["flac_references"]["flac-8"] = {
            "status": "not_applicable", "reason": "unsupported reference"}
        result = q.summarize_release_comparison([held], "balanced")
        self.assertEqual(result["rows"], [])
        self.assertFalse(result["required_flac_references_pass"])
        self.assertFalse(result["compression_pass"])

    def test_serial_repeat_comparison_detects_different_bytes_and_reports_hashes(self):
        with tempfile.TemporaryDirectory() as td:
            a, b, c = (Path(td) / name for name in ("a", "b", "c"))
            a.write_bytes(b"same bytes")
            b.write_bytes(b"same bytes")
            c.write_bytes(b"different")
            same = q.compare_encoded_files(a, b)
            different = q.compare_encoded_files(a, c)
            self.assertTrue(same["matches"])
            self.assertEqual(same["reference_sha256"], same["candidate_sha256"])
            self.assertFalse(different["matches"])
            self.assertNotEqual(different["reference_sha256"], different["candidate_sha256"])

    def test_jsonl_keeps_prior_success_and_timeout_observation(self):
        class FakeProcess:
            pid = 987654
            returncode = 0
            def __init__(self, times_out=False):
                self.times_out = times_out
                self.calls = 0
            def communicate(self, timeout=None):
                self.calls += 1
                if self.times_out and self.calls == 1:
                    raise subprocess.TimeoutExpired("fake", timeout, output=b"partial out", stderr=b"partial err")
                if self.times_out:
                    self.returncode = -9
                    return b"partial out", b"partial err"
                return b"ok", b"VVF_PEAK_RSS_KIB=17\n"

        with tempfile.TemporaryDirectory() as td:
            log = Path(td) / "commands.jsonl"
            log.write_text("", encoding="utf-8")
            with mock.patch.object(q.subprocess, "Popen", side_effect=[FakeProcess(), FakeProcess(True)]), \
                 mock.patch.object(q, "_kill_process_tree"):
                elapsed, rss = q.run_timed(["fake-success"], 2, "fake-time", log)
                self.assertEqual(rss, 17)
                q._append_event(log, {"event": "observation", "kind": "serial",
                                      "source_id": "src-a", "profile": "balanced",
                                      "repeat": 1, "samples_exact": True,
                                      "encoded_bytes": 123, "encoded_sha256": "a" * 64})
                with self.assertRaisesRegex(q.QualificationError, "timed out"):
                    q.run_timed(["fake-timeout"], 0.1, "fake-time", log)
            events = [json.loads(row) for row in log.read_text(encoding="utf-8").splitlines()]
            self.assertEqual([e["event"] for e in events],
                             ["start", "complete", "observation", "start", "complete"])
            self.assertEqual(events[1]["status"], "ok")
            self.assertEqual(events[2]["kind"], "serial")
            self.assertTrue(events[2]["samples_exact"])
            self.assertEqual(events[4]["status"], "timeout")
            self.assertEqual(events[4]["stderr_tail"], "partial err")
            self.assertIn("argv", events[0])

    @unittest.skipUnless(os.name == "posix" and Path("/usr/bin/time").exists(),
                         "POSIX process-group timeout semantics required")
    def test_timeout_kills_wrapper_and_spawned_child_and_logs_timeout(self):
        with tempfile.TemporaryDirectory() as td:
            log = Path(td) / "commands.jsonl"
            log.write_text("", encoding="utf-8")
            script = ("import subprocess,sys,time; "
                      "p=subprocess.Popen([sys.executable,'-c','import time; time.sleep(30)']); "
                      "print(p.pid,flush=True); time.sleep(30)")
            with self.assertRaisesRegex(q.QualificationError, "timed out"):
                q.run_timed([sys.executable, "-c", script], 0.25, "/usr/bin/time", log)
            events = [json.loads(row) for row in log.read_text(encoding="utf-8").splitlines()]
            self.assertEqual(events[-1]["status"], "timeout")
            child_pid = int(events[-1]["stdout_tail"].strip().splitlines()[-1])
            proc_stat = Path(f"/proc/{child_pid}/stat")
            for _ in range(50):
                if not proc_stat.exists():
                    break
                try:
                    state = proc_stat.read_text().split()[2]
                except (OSError, IndexError):
                    break
                if state == "Z":
                    break
                time.sleep(0.02)
            else:
                self.fail("timeout left spawned child running")

    def _run_manifest(self, td: str, sources: list[dict]) -> list[dict]:
        root = Path(td)
        obj = {"schema": q.SCHEMA, "version": 1, "sources": sources}
        manifest = root / "manifest.json"
        manifest.write_text(json.dumps(obj), encoding="utf-8")
        return q.load_manifest(manifest)[0]

    def test_manifest_validates_whole_file_sha_and_metadata(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            wav = wav_bytes(b"\x01\x00\xff\xff")
            (root / "a.wav").write_bytes(wav)
            parsed = self._run_manifest(td, [entry("a.wav", wav, frames=2)])
            self.assertEqual(parsed[0]["_canonical_pcm"], b"\x01\0\0\0\xff\xff\xff\xff")
            wrong_digest = entry("a.wav", wav, frames=2)
            wrong_digest["sha256"] = "0" * 64
            with self.assertRaisesRegex(q.QualificationError, "digest changed"):
                self._run_manifest(td, [wrong_digest])
            wrong_metadata = entry("a.wav", wav, frames=2)
            wrong_metadata["frames"] = 10
            with self.assertRaisesRegex(q.QualificationError, "metadata mismatch"):
                self._run_manifest(td, [wrong_metadata])

    def test_duplicate_ids_digests_missing_and_escaping_paths_fail(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            wav = wav_bytes(b"\x01\0")
            (root / "a.wav").write_bytes(wav)
            a = entry("a.wav", wav)
            with self.assertRaisesRegex(q.QualificationError, "duplicate source id"):
                self._run_manifest(td, [a, dict(a)])
            other = dict(a, id="src-b")
            with self.assertRaisesRegex(q.QualificationError, "duplicate source digest"):
                self._run_manifest(td, [a, other])
            missing = dict(a, id="src-c", path="missing.wav")
            with self.assertRaisesRegex(q.QualificationError, "missing source"):
                self._run_manifest(td, [missing])
            escaping = dict(a, id="src-d", path="../a.wav")
            with self.assertRaisesRegex(q.QualificationError, "relative"):
                self._run_manifest(td, [escaping])

    def test_coverage_never_counts_synthetic_or_decoded_lossy_items(self):
        def source(sid, classification, classes, origin):
            return {"id": sid, "classification": classification,
                    "content_classes": classes, "origin": origin,
                    "_wav": {"duration_s": 500, "sample_rate": 48000,
                             "sample_bits": 16, "channels": 2}}
        synthetic = source("s", "synthetic", ["speech", "music"], "synthetic")
        lossy = source("l", "decoded_lossy", ["speech", "music"], "video")
        result = q.corpus_coverage([synthetic, lossy])
        self.assertEqual(result["original_count"], 0)
        self.assertEqual(result["duration_s"], 0)
        self.assertFalse(result["passed"])

    def test_aggregate_pcm_budget_is_checked_before_loading_next_source(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            one = wav_bytes(b"\x01\x00")
            two = wav_bytes(b"\x02\x00")
            (root / "a.wav").write_bytes(one)
            (root / "b.wav").write_bytes(two)
            a = entry("a.wav", one)
            b = entry("b.wav", two, sid="src-b")
            obj = {"schema": q.SCHEMA, "sources": [a, b]}
            manifest = root / "manifest.json"
            manifest.write_text(json.dumps(obj), encoding="utf-8")
            with self.assertRaisesRegex(q.QualificationError, "max-corpus-pcm-bytes"):
                q.load_manifest(manifest, max_corpus_pcm_bytes=4)

    @unittest.skipUnless(shutil.which("ffmpeg") and Path("/usr/bin/time").exists(),
                         "local FFmpeg and /usr/bin/time are required")
    def test_ffmpeg_flac_reference_roundtrips_real_pcm_depth_canonically(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            cases = [(8, b"\x00\xff\x40\xc0"),
                     (16, b"\x00\x80\xff\x7f\x34\x12\xcc\xed"),
                     (24, b"\x00\x00\x80\xff\xff\x7f\x34\x12\x00\xcc\xed\xff")]
            for bits, samples in cases:
                with self.subTest(bits=bits):
                    path = root / f"small-{bits}.wav"
                    path.write_bytes(wav_bytes(samples, bits=bits, channels=2))
                    wav = q.canonicalize_wav(path)
                    source = {"id": f"ffmpeg-fixture-{bits}", "_wav": wav,
                              "_canonical_pcm": wav["canonical_pcm"],
                              "source_path": path, "sample_rate": wav["sample_rate"],
                              "channels": wav["channels"]}
                    result = q._ffmpeg_reference(source, 8, root / f"ref-{bits}", 20,
                                                 "/usr/bin/time", shutil.which("ffmpeg"))
                    self.assertTrue(result["exact"], result)
                    self.assertGreater(result["encoded_bytes"], 0)

    def test_runner_failure_is_persisted_and_report_is_never_overwritten(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            manifest = root / "bad.json"
            manifest.write_text('{"schema":"wrong","sources":[]}', encoding="utf-8")
            report, scratch = root / "report.json", root / "scratch"
            argv = ["--manifest", str(manifest), "--vvf-audio", str(root / "missing-bin"),
                    "--report", str(report), "--scratch", str(scratch)]
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(q.main(argv), 1)
            raw = report.read_bytes()
            data = json.loads(raw)
            self.assertEqual(data["status"], "runner_error")
            self.assertFalse(data["corpus_qualified"])
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(q.main(argv), 2)
            self.assertEqual(report.read_bytes(), raw)


if __name__ == "__main__":
    unittest.main()
