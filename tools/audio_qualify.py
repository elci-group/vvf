#!/usr/bin/env python3
"""Offline, manifest-driven VVF audio qualification runner.

The runner validates whole-file source digests and WAV geometry before using
local VVF/FFmpeg executables. Reports and scratch directories are create-only.
Smoke mode exercises selected inputs but always reports corpus qualification as
false; release mode enforces the AUD-002 corpus, compression, and speed gates.
"""
from __future__ import annotations

import argparse
import filecmp
import hashlib
import json
import os
import platform
import re
import signal
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

SCHEMA = "vvf.audio.corpus-manifest/v1"
REPORT_SCHEMA = "vvf.audio.qualification/v1"
CLASSES = {"speech", "music", "surround", "high_resolution", "noisy"}
FORMATS = {"pcm_u8": (1, 8), "pcm_s16le": (2, 16), "pcm_s24le": (3, 24),
           "pcm_s32le": (4, 32), "float32le": (4, 32)}
BUILTIN_PROFILES = {"default": ["--profile", "default"],
                    "archival": ["--profile", "archival"],
                    "balanced": ["--profile", "balanced"]}
REQUIRED_RELEASE_ORIGINALS = 12
GUID_PCM = bytes.fromhex("0100000000001000800000aa00389b71")
GUID_FLOAT = bytes.fromhex("0300000000001000800000aa00389b71")


class QualificationError(Exception):
    pass


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def _u16(b: bytes, at: int) -> int:
    return int.from_bytes(b[at:at + 2], "little")


def _u32(b: bytes, at: int) -> int:
    return int.from_bytes(b[at:at + 4], "little")


def canonicalize_wav(path: Path, max_source_bytes: int = 256 * 1024 * 1024) -> dict[str, Any]:
    """Parse supported RIFF/WAVE independently and return canonical i32 words.

    Integer words are sign-extended exactly as the VVF CLI does (8-bit PCM is
    re-centred); float words are copied as their original IEEE binary32 bits.
    Extensible valid-bit precision must equal container precision.
    """
    size = path.stat().st_size
    if size > max_source_bytes:
        raise QualificationError(f"{path.name}: source exceeds --max-source-bytes ({size} > {max_source_bytes})")
    raw = path.read_bytes()
    if len(raw) < 12 or raw[:4] != b"RIFF" or raw[8:12] != b"WAVE":
        raise QualificationError(f"{path.name}: expected RIFF/WAVE")
    if _u32(raw, 4) + 8 != len(raw):
        raise QualificationError(f"{path.name}: RIFF extent mismatch or trailing bytes")
    fmt = None
    audio_data = None
    at = 12
    while at < len(raw):
        if len(raw) - at < 8:
            raise QualificationError(f"{path.name}: truncated RIFF chunk header")
        tag, size = raw[at:at + 4], _u32(raw, at + 4)
        start, end = at + 8, at + 8 + size
        padded_end = end + (size & 1)
        if end > len(raw) or padded_end > len(raw):
            raise QualificationError(f"{path.name}: chunk exceeds RIFF extent")
        body = raw[start:end]
        if tag == b"fmt ":
            if fmt is not None:
                raise QualificationError(f"{path.name}: duplicate fmt chunk")
            if size < 16:
                raise QualificationError(f"{path.name}: short fmt chunk")
            code, channels, rate = _u16(body, 0), _u16(body, 2), _u32(body, 4)
            byte_rate, align, bits = _u32(body, 8), _u16(body, 12), _u16(body, 14)
            valid_bits = bits
            if code == 0xFFFE:
                extension_size = _u16(body, 16) if size >= 18 else 0
                if size != 40 or extension_size != 22:
                    raise QualificationError(f"{path.name}: malformed extensible fmt")
                valid_bits = _u16(body, 18)
                channel_mask = _u32(body, 20)
                if channel_mask and channel_mask.bit_count() != channels:
                    raise QualificationError(f"{path.name}: extensible channel mask/count mismatch")
                subtype = body[24:40]
                if subtype == GUID_PCM:
                    code = 1
                elif subtype == GUID_FLOAT:
                    code = 3
                else:
                    raise QualificationError(f"{path.name}: unsupported extensible subtype GUID")
            elif code not in (1, 3):
                raise QualificationError(f"{path.name}: unsupported WAV encoding {code}")
            elif size not in (16, 18) or (size == 18 and _u16(body, 16) != 0):
                raise QualificationError(f"{path.name}: malformed fmt extension")
            if channels < 1 or channels > 32 or rate < 1 or valid_bits != bits:
                raise QualificationError(f"{path.name}: invalid channels/rate or reduced valid precision")
            if code == 1 and bits not in (8, 16, 24, 32):
                raise QualificationError(f"{path.name}: unsupported PCM precision {bits}")
            if code == 3 and bits != 32:
                raise QualificationError(f"{path.name}: only float32 is supported")
            width = bits // 8
            if align != width * channels or byte_rate != rate * align:
                raise QualificationError(f"{path.name}: inconsistent WAV rate/alignment")
            fmt = (code, channels, rate, bits, align)
        elif tag == b"data":
            if fmt is None:
                raise QualificationError(f"{path.name}: data chunk before fmt chunk")
            if audio_data is not None:
                raise QualificationError(f"{path.name}: duplicate data chunk")
            audio_data = body
        at = padded_end
    if at != len(raw) or fmt is None or audio_data is None:
        raise QualificationError(f"{path.name}: missing fmt/data or malformed RIFF tail")
    code, channels, rate, bits, align = fmt
    if len(audio_data) % align:
        raise QualificationError(f"{path.name}: truncated sample frame")
    frames = len(audio_data) // align
    if frames == 0:
        raise QualificationError(f"{path.name}: empty source is not a qualification item")
    words = bytearray()
    width = bits // 8
    for p in range(0, len(audio_data), width):
        sample = audio_data[p:p + width]
        if code == 3:
            word = int.from_bytes(sample, "little")
        elif bits == 8:
            word = sample[0] - 128
        else:
            word = int.from_bytes(sample, "little", signed=True)
        words.extend(int(word).to_bytes(4, "little", signed=(code != 3)))
    return {"canonical_pcm": bytes(words), "sample_format":
            ("float32le" if code == 3 else f"pcm_u8" if bits == 8 else f"pcm_s{bits}le"),
            "sample_rate": rate, "channels": channels, "frames": frames,
            "duration_s": frames / rate, "sample_bits": bits, "format_code": code,
            "whole_file_sha256": hashlib.sha256(raw).hexdigest()}


def _required(obj: dict, key: str, typ: type) -> Any:
    value = obj.get(key)
    if not isinstance(value, typ) or (typ is str and not value.strip()):
        raise QualificationError(f"entry field {key!r} must be {typ.__name__}")
    return value


def load_manifest(path: Path, max_source_bytes: int = 256 * 1024 * 1024,
                  max_corpus_pcm_bytes: int = 1024 * 1024 * 1024) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    try:
        manifest = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise QualificationError(f"cannot read manifest: {exc}") from exc
    if not isinstance(manifest, dict) or manifest.get("schema") != SCHEMA:
        raise QualificationError(f"manifest schema must be {SCHEMA}")
    entries = manifest.get("sources")
    if not isinstance(entries, list) or not entries:
        raise QualificationError("manifest sources must be a nonempty array")
    seen_ids, seen_digests, parsed = set(), set(), []
    corpus_pcm_bytes = 0
    base = path.resolve().parent
    for item in entries:
        if not isinstance(item, dict):
            raise QualificationError("each source entry must be an object")
        sid = _required(item, "id", str)
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,79}", sid) or sid in seen_ids:
            raise QualificationError(f"invalid or duplicate source id: {sid}")
        seen_ids.add(sid)
        relpath = _required(item, "path", str)
        candidate = Path(relpath)
        if candidate.is_absolute() or ".." in candidate.parts:
            raise QualificationError(f"source path must be relative and private-path-safe: {sid}")
        source_path = (base / candidate).resolve()
        if not source_path.is_relative_to(base):
            raise QualificationError(f"source path escapes manifest directory: {sid}")
        if not source_path.is_file():
            raise QualificationError(f"missing source file: {sid}")
        declared_frames, declared_channels = item.get("frames"), item.get("channels")
        if (isinstance(declared_frames, bool) or not isinstance(declared_frames, int) or declared_frames < 1 or
                isinstance(declared_channels, bool) or not isinstance(declared_channels, int) or declared_channels < 1):
            raise QualificationError(f"invalid declared frame/channel geometry for {sid}")
        estimated_pcm_bytes = declared_frames * declared_channels * 4
        if corpus_pcm_bytes + estimated_pcm_bytes > max_corpus_pcm_bytes:
            raise QualificationError(f"canonical PCM retention exceeds --max-corpus-pcm-bytes at {sid}")
        provenance = _required(item, "provenance", str)
        permission = _required(item, "license", str)
        origin = _required(item, "origin", str)
        classification = _required(item, "classification", str)
        if classification not in ("original_lossless", "decoded_lossy", "synthetic"):
            raise QualificationError(f"invalid classification for {sid}")
        split = item.get("split")
        if split is not None and split not in ("tuning", "held_out"):
            raise QualificationError(f"invalid split for {sid}; expected tuning or held_out")
        digest = _required(item, "sha256", str).lower()
        if not re.fullmatch(r"[0-9a-f]{64}", digest):
            raise QualificationError(f"invalid SHA-256 for {sid}")
        if digest in seen_digests:
            raise QualificationError(f"duplicate source digest: {sid}")
        seen_digests.add(digest)
        wav = canonicalize_wav(source_path, max_source_bytes)
        if digest != wav["whole_file_sha256"]:
            raise QualificationError(f"source digest changed: {sid}")
        declared = (item.get("sample_format"), item.get("sample_rate"), item.get("channels"), item.get("frames"))
        actual = (wav["sample_format"], wav["sample_rate"], wav["channels"], wav["frames"])
        if declared != actual:
            raise QualificationError(f"declared WAV metadata mismatch for {sid}: {declared!r} != {actual!r}")
        corpus_pcm_bytes += len(wav["canonical_pcm"])
        content = item.get("content_classes")
        if not isinstance(content, list) or any(c not in CLASSES for c in content):
            raise QualificationError(f"invalid content_classes for {sid}")
        if "high_resolution" in content and (wav["sample_rate"] < 96000 or wav["sample_bits"] < 24):
            raise QualificationError(f"false high_resolution label for {sid}")
        if "surround" in content and wav["channels"] < 3:
            raise QualificationError(f"false surround label for {sid}")
        parsed.append({**item, "id": sid, "split": split, "source_path": source_path,
                       "relative_path": relpath, "sha256": digest,
                       "_wav": wav, "_canonical_pcm": wav["canonical_pcm"]})
    if corpus_pcm_bytes > max_corpus_pcm_bytes:
        raise QualificationError("canonical PCM retention exceeds --max-corpus-pcm-bytes")
    return parsed, manifest


def corpus_coverage(sources: list[dict[str, Any]]) -> dict[str, Any]:
    all_originals = [s for s in sources if s["classification"] == "original_lossless"]
    originals = [s for s in all_originals if s.get("split") == "held_out"]
    speech = [s for s in originals if "speech" in s["content_classes"]]
    music = [s for s in originals if "music" in s["content_classes"]]
    surround = [s for s in originals if "surround" in s["content_classes"]]
    highres = [s for s in originals if "high_resolution" in s["content_classes"]]
    noisy = [s for s in originals if "noisy" in s["content_classes"]]
    duration = sum(s["_wav"]["duration_s"] for s in originals)
    origins = lambda group: len({s["origin"] for s in group})
    gates = {
        "original_sources_ge_12": len(originals) >= 12,
        "speech_sources_ge_3": len(speech) >= 3,
        "music_sources_ge_4": len(music) >= 4,
        "surround_sources_ge_2": len(surround) >= 2,
        "high_resolution_sources_ge_2": len(highres) >= 2,
        "difficult_noisy_sources_ge_1": len(noisy) >= 1,
        "duration_ge_30_minutes": duration >= 1800,
        "two_speech_origins": origins(speech) >= 2,
        "two_music_origins": origins(music) >= 2,
        "all_originals_assigned_split": all(s.get("split") in ("tuning", "held_out") for s in all_originals),
    }
    return {"original_count": len(originals), "held_out_count": len(originals),
            "tuning_original_count": sum(s.get("split") == "tuning" for s in all_originals),
            "unassigned_original_count": sum(s.get("split") not in ("tuning", "held_out") for s in all_originals),
            "speech_count": len(speech),
            "music_count": len(music), "surround_count": len(surround),
            "high_resolution_count": len(highres), "noisy_count": len(noisy),
            "duration_s": duration, "speech_origins": origins(speech),
            "music_origins": origins(music), "gates": gates,
            "passed": all(gates.values())}


def codec_resource_limits(frames: int, channels: int) -> dict[str, int]:
    """Conservative V1 stream cap, including LPC records and eight adaptive leaves.

    This is a command admission ceiling, not an estimate of encoded size or
    process memory. The byte geometry follows specs/audio-v1.md and deliberately
    budgets worst-case 4096-frame blocks with all known record parameters.
    """
    max_samples = frames * channels
    source_blocks = (frames + 4095) // 4096
    max_blocks = source_blocks * 8
    max_payload = 1 + channels * (16 + 67 + (4096 * 35 + 7) // 8)
    max_bytes = 24 + max_blocks * (20 + max_payload)
    if max_samples > (1 << 64) - 1 or max_bytes > (1 << 64) - 1:
        raise QualificationError("source geometry exceeds audio-v1 u64 resource limits")
    return {"max_samples": max_samples, "max_bytes": max_bytes}


def summarize_release_comparison(reports: list[dict[str, Any]], selected: str) -> dict[str, Any]:
    """Score only held-out originals and fail closed on absent/unavailable FLAC rows."""
    rows, reference_gate = [], True
    held_out_integer = [s for s in reports if s.get("classification") == "original_lossless"
                        and s.get("split") == "held_out" and s.get("sample_format") != "float32le"]
    for source in reports:
        if source.get("classification") != "original_lossless" or source.get("split") != "held_out":
            continue
        if source.get("sample_format") == "float32le":
            continue
        profile = source.get("profiles", {}).get(selected, {})
        references = profile.get("flac_references")
        valid_levels = {}
        for level in (8, 12):
            level_data = references.get(f"flac-{level}", {}) if isinstance(references, dict) else {}
            warm = level_data.get("warmup", {}) if isinstance(level_data, dict) else {}
            runs = level_data.get("runs", []) if isinstance(level_data, dict) else []
            valid = (warm.get("exact") is True and isinstance(runs, list) and len(runs) >= 3 and
                     all(isinstance(r, dict) and r.get("exact") is True and
                         isinstance(r.get("encoded_bytes"), int) and r["encoded_bytes"] > 0 for r in runs))
            valid_levels[level] = (runs if valid else None)
        if not all(valid_levels.values()):
            reference_gate = False
        flac8_runs = valid_levels[8]
        encoded_bytes = profile.get("encoded_bytes_median")
        if flac8_runs is None or not isinstance(encoded_bytes, (int, float)):
            continue
        flac8_bytes = statistics.median(r["encoded_bytes"] for r in flac8_runs)
        rows.append({"id": source.get("id"), "vvf_bytes": encoded_bytes,
                     "flac8_bytes": flac8_bytes, "ratio": encoded_bytes / flac8_bytes})
    weighted = (sum(r["vvf_bytes"] for r in rows) / sum(r["flac8_bytes"] for r in rows)) if rows else None
    per_source = bool(rows) and all(r["ratio"] <= 1.25 for r in rows)
    compression_pass = weighted is not None and weighted <= 1.10 and per_source and len(rows) == len(held_out_integer)
    return {"rows": rows, "weighted_ratio": weighted,
            "max_source_ratio": max((r["ratio"] for r in rows), default=None),
            "compression_pass": compression_pass,
            "required_flac_references_pass": bool(held_out_integer) and reference_gate and len(rows) == len(held_out_integer),
            "held_out_integer_originals": len(held_out_integer)}


def compare_encoded_files(reference: Path, candidate: Path) -> dict[str, Any]:
    return {"matches": filecmp.cmp(reference, candidate, shallow=False),
            "reference_sha256": sha256_file(reference),
            "candidate_sha256": sha256_file(candidate)}


def _event_arg(arg: str) -> str:
    p = Path(arg)
    return f"<path>/{p.name}" if p.is_absolute() else arg


def _append_event(path: Path | None, event: dict[str, Any]) -> None:
    if path is None:
        return
    with path.open("a", encoding="utf-8") as f:
        f.write(json.dumps(event, sort_keys=True) + "\n")
        f.flush()
        os.fsync(f.fileno())


def _kill_process_tree(proc: subprocess.Popen[bytes]) -> None:
    if os.name == "posix":
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    elif os.name == "nt":
        # /usr/bin/time is not available on Windows; this also protects custom
        # wrappers by terminating descendants of the direct process.
        try:
            subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                           timeout=5, check=False)
        except (OSError, subprocess.TimeoutExpired):
            pass
        if proc.poll() is None:
            proc.kill()
    else:
        if proc.poll() is None:
            proc.kill()


def run_timed(command: list[str], timeout_s: float, time_exe: str,
              evidence_log: Path | None = None) -> tuple[float, int | None]:
    command_id = f"{time.time_ns()}-{os.getpid()}"
    actual_argv = [time_exe, "-f", "VVF_PEAK_RSS_KIB=%M", *command]
    logged_argv = [_event_arg(str(x)) for x in actual_argv]
    _append_event(evidence_log, {"event": "start", "id": command_id,
                    "utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "argv": logged_argv,
                    "timeout_s": timeout_s})
    start = time.perf_counter()
    popen_args = {}
    if os.name == "posix":
        popen_args["start_new_session"] = True
    elif os.name == "nt":
        popen_args["creationflags"] = subprocess.CREATE_NEW_PROCESS_GROUP
    try:
        proc = subprocess.Popen(actual_argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                **popen_args)
        try:
            stdout, stderr = proc.communicate(timeout=timeout_s)
        except subprocess.TimeoutExpired as exc:
            _kill_process_tree(proc)
            stdout, stderr = proc.communicate()
            elapsed = time.perf_counter() - start
            _append_event(evidence_log, {"event": "complete", "id": command_id, "status": "timeout",
                            "elapsed_s": elapsed, "timeout_s": timeout_s,
                            "stdout_tail": stdout.decode(errors="replace")[-4096:],
                            "stderr_tail": stderr.decode(errors="replace")[-4096:],
                            "error": f"timed out after {timeout_s}s"})
            raise QualificationError(f"command timed out after {timeout_s}s: {command[0]}") from exc
    except subprocess.TimeoutExpired as exc:
        raise
    except OSError as exc:
        elapsed = time.perf_counter() - start
        _append_event(evidence_log, {"event": "complete", "id": command_id, "status": "spawn_error",
                        "elapsed_s": elapsed, "error": str(exc)[:1200]})
        raise QualificationError(f"could not start command {command[0]}: {exc}") from exc
    elapsed = time.perf_counter() - start
    rss = None
    for line in stderr.decode(errors="replace").splitlines():
        if line.startswith("VVF_PEAK_RSS_KIB="):
            try:
                rss = int(line.partition("=")[2])
            except ValueError:
                pass
    status = "ok" if proc.returncode == 0 and rss is not None else "failed"
    _append_event(evidence_log, {"event": "complete", "id": command_id, "status": status,
                    "return_code": proc.returncode, "elapsed_s": elapsed, "peak_rss_kib": rss,
                    "stdout_tail": stdout.decode(errors="replace")[-4096:],
                    "stderr_tail": stderr.decode(errors="replace")[-4096:]})
    if proc.returncode:
        err_text = stderr.decode(errors="replace")[-1200:]
        raise QualificationError(f"command failed ({proc.returncode}): {command[0]}: {err_text}")
    if rss is None:
        raise QualificationError(f"could not measure peak RSS for {command[0]}")
    return elapsed, rss


def canonicalize_pcm_bytes(raw: bytes, bits: int) -> bytes:
    """Widen FFmpeg's depth-matched raw PCM output to VVF's i32 sample form."""
    width = bits // 8
    if bits not in (8, 16, 24, 32) or len(raw) % width:
        raise QualificationError("reference decoder returned malformed PCM")
    out = bytearray()
    for at in range(0, len(raw), width):
        word = raw[at:at + width]
        value = word[0] - 128 if bits == 8 else int.from_bytes(word, "little", signed=True)
        out.extend(value.to_bytes(4, "little", signed=True))
    return bytes(out)


def _safe_id(s: str) -> str:
    return re.sub(r"[^A-Za-z0-9._-]", "_", s)


def _exclusive_child(parent: Path, name: str) -> Path:
    p = parent / name
    p.mkdir(mode=0o700, exist_ok=False)
    return p


def _ffmpeg_reference(source: dict[str, Any], level: int, out: Path,
                      timeout: float, time_exe: str, ffmpeg: str,
                      warmup: bool = False,
                      evidence_log: Path | None = None) -> dict[str, Any]:
    if source["_wav"]["format_code"] != 1:
        reason = "FLAC references do not preserve float32 words"
        _append_event(evidence_log, {"event": "observation", "kind": "reference",
                        "source_id": source["id"], "codec": f"flac-{level}",
                        "warmup": warmup, "status": "not_applicable", "reason": reason})
        return {"status": "not_applicable", "reason": reason, "warmup": warmup}
    sample_bits = source["_wav"]["sample_bits"]
    if sample_bits > 24 or source["channels"] > 8:
        reason = ("FLAC reference limit: integer precision above 24 bits" if sample_bits > 24
                  else "FLAC reference limit: channel count above 8")
        _append_event(evidence_log, {"event": "observation", "kind": "reference",
                        "source_id": source["id"], "codec": f"flac-{level}",
                        "warmup": warmup, "status": "not_applicable", "reason": reason})
        return {"status": "not_applicable", "reason": reason, "warmup": warmup}
    encoded = Path(str(out) + ".flac")
    encode_cmd = [ffmpeg, "-v", "error", "-nostdin", "-i", str(source["source_path"]),
                  "-map_metadata", "-1", "-c:a", "flac",
                  "-compression_level", str(level), str(encoded)]
    enc_s, enc_rss = run_timed(encode_cmd, timeout, time_exe, evidence_log)
    output_formats = {8: ("u8", "pcm_u8"), 16: ("s16le", "pcm_s16le"),
                      24: ("s24le", "pcm_s24le")}
    raw_format, codec = output_formats[sample_bits]
    recovered = Path(str(out) + f".decoded{level}.{raw_format}")
    recovered_cmd = [ffmpeg, "-v", "error", "-nostdin", "-i", str(encoded),
                     "-f", raw_format, "-c:a", codec, str(recovered)]
    dec_s, dec_rss = run_timed(recovered_cmd, timeout, time_exe, evidence_log)
    exact = canonicalize_pcm_bytes(recovered.read_bytes(), sample_bits) == source["_canonical_pcm"]
    encoded_bytes = encoded.stat().st_size
    encoded_hash = sha256_file(encoded)
    _append_event(evidence_log, {"event": "observation", "kind": "reference",
                    "source_id": source["id"], "codec": f"flac-{level}",
                    "warmup": warmup, "status": "pass" if exact else "fail",
                    "samples_exact": exact, "encoded_bytes": encoded_bytes,
                    "encoded_sha256": encoded_hash, "encode_s": enc_s, "decode_s": dec_s,
                    "encode_peak_rss_kib": enc_rss, "decode_peak_rss_kib": dec_rss})
    if exact:
        recovered.unlink()
    return {"status": "pass" if exact else "fail", "exact": exact, "warmup": warmup,
            "encoded_bytes": encoded_bytes, "encoded_sha256": encoded_hash, "encode_s": enc_s,
            "decode_s": dec_s, "encode_peak_rss_kib": enc_rss,
            "decode_peak_rss_kib": dec_rss}


def qualify(args: argparse.Namespace) -> dict[str, Any]:
    manifest_path = Path(args.manifest)
    report_path = Path(args.report).absolute()
    scratch_path = Path(args.scratch).absolute()
    if report_path.exists():
        raise QualificationError(f"report path already exists: {report_path}")
    if scratch_path.exists():
        raise QualificationError(f"scratch path already exists: {scratch_path}")
    if args.max_source_bytes <= 0:
        raise QualificationError("--max-source-bytes must be positive")
    if args.warmup < 1:
        raise QualificationError("--warmup must be at least one")
    if args.max_corpus_pcm_bytes <= 0:
        raise QualificationError("--max-corpus-pcm-bytes must be positive")
    sources, manifest = load_manifest(manifest_path, args.max_source_bytes, args.max_corpus_pcm_bytes)
    if args.repeats < 3:
        raise QualificationError("at least three measured repetitions are required")
    if args.timeout <= 0:
        raise QualificationError("--timeout must be positive")
    profiles = list(dict.fromkeys(args.profile or ["default", "archival"]))
    specs = dict(BUILTIN_PROFILES)
    for spec in args.profile_args or []:
        name, sep, raw = spec.partition("=")
        if not sep or not re.fullmatch(r"[A-Za-z][A-Za-z0-9_-]{0,31}", name):
            raise QualificationError("--profile-args must be NAME=JSON_ARRAY")
        try:
            argv = json.loads(raw)
        except json.JSONDecodeError as exc:
            raise QualificationError(f"invalid profile JSON for {name}") from exc
        if not isinstance(argv, list) or not argv or any(not isinstance(x, str) for x in argv):
            raise QualificationError(f"profile arguments for {name} must be a nonempty string array")
        specs[name] = argv
    unknown = set(profiles) - specs.keys()
    if unknown:
        raise QualificationError("no arguments defined for profiles: " + ", ".join(sorted(unknown)))
    if args.compression_profile not in profiles:
        raise QualificationError("compression profile must be among selected --profile values")
    if not (1 <= args.workers <= 32) or args.workers == 1:
        raise QualificationError("--workers must be 2..32 for the determinism comparison")
    if args.mode not in ("smoke", "release"):
        raise QualificationError("mode must be smoke or release")
    vvf = str(Path(args.vvf_audio).resolve())
    ffmpeg = shutil.which(args.ffmpeg)
    time_exe = shutil.which(args.time_executable)
    if not Path(vvf).is_file() or not os.access(vvf, os.X_OK):
        raise QualificationError("--vvf-audio must name an executable file")
    if not ffmpeg:
        raise QualificationError("required FFmpeg reference executable unavailable")
    if not time_exe:
        raise QualificationError("required /usr/bin/time-compatible RSS tool unavailable")
    scratch_path.mkdir(parents=True, mode=0o700, exist_ok=False)
    evidence_log = scratch_path / "commands.jsonl"
    with evidence_log.open("x", encoding="utf-8"):
        pass
    try:
        reports = []
        failures = []
        for source in sources:
            source_row = {"id": source["id"], "path": source["relative_path"],
                          "sha256": source["sha256"], "classification": source["classification"],
                          "split": source.get("split"),
                          "provenance": source["provenance"], "license": source["license"],
                          "content_classes": source["content_classes"], "origin": source["origin"],
                          "sample_format": source["sample_format"], "sample_rate": source["sample_rate"],
                          "channels": source["channels"], "frames": source["frames"],
                          "duration_s": source["_wav"]["duration_s"],
                          "resource_limits": codec_resource_limits(source["frames"], source["channels"]),
                          "profiles": {}}
            limits = source_row["resource_limits"]
            srcdir = _exclusive_child(scratch_path, _safe_id(source["id"]))
            reference = None
            if source["_wav"]["format_code"] == 1:
                refs = {}
                for level in (8, 12):
                    warm = _ffmpeg_reference(source, level,
                              srcdir / f"flac-{level}-warmup", args.timeout,
                              time_exe, ffmpeg, warmup=True, evidence_log=evidence_log)
                    if warm.get("exact") is not True:
                        failures.append(f"{source['id']}/FLAC-{level}: warmup failed or reference unavailable")
                    elif warm.get("encoded_bytes") is not None:
                        Path(str(srcdir / f"flac-{level}-warmup") + ".flac").unlink(missing_ok=True)
                    observations = []
                    for repeat in range(args.repeats):
                        tag = srcdir / f"flac-{level}-r{repeat + 1}"
                        observation = _ffmpeg_reference(source, level, tag,
                                           args.timeout, time_exe, ffmpeg,
                                           evidence_log=evidence_log)
                        observations.append(observation)
                        if observation.get("exact") is not True:
                            failures.append(f"{source['id']}/FLAC-{level}: reference mismatch or unavailable")
                        elif repeat > 0:
                            Path(str(tag) + ".flac").unlink(missing_ok=True)
                    refs[f"flac-{level}"] = {"warmup": warm, "runs": observations}
                reference = refs
            else:
                reason = "FLAC references do not preserve float32 words"
                reference = {f"flac-{level}": {"status": "not_applicable", "reason": reason}
                             for level in (8, 12)}
            source_row["flac_references"] = reference
            for profile in profiles:
                pdir = _exclusive_child(srcdir, _safe_id(profile))
                base_args = specs[profile]
                # Warmups are not included in measured metric arrays.
                warmup_exact = []
                for warm_i in range(args.warmup):
                    warm_path = pdir / f"warmup-{warm_i + 1}.vvfa"
                    run_timed([vvf, "encode", str(source["source_path"]), "-o", str(warm_path),
                               *base_args, "--max-samples", str(limits["max_samples"]),
                               "--max-bytes", str(limits["max_bytes"])], args.timeout, time_exe, evidence_log)
                    decode_warm = pdir / f"warmup-{warm_i + 1}.pcm"
                    run_timed([vvf, "decode", str(warm_path), "-o", str(decode_warm),
                               "--max-samples", str(limits["max_samples"]),
                               "--max-bytes", str(limits["max_bytes"])], args.timeout, time_exe, evidence_log)
                    exact_warm = decode_warm.read_bytes() == source["_canonical_pcm"]
                    warmup_exact.append(exact_warm)
                    if not exact_warm:
                        failures.append(f"{source['id']}/{profile}: warmup decode mismatch")
                    else:
                        decode_warm.unlink()
                        warm_path.unlink()
                serial_sizes, enc_times, dec_times, enc_rss, dec_rss = [], [], [], [], []
                serial_exact, serial_hashes, serial_repeat_match = [], [], []
                for repeat in range(args.repeats):
                    encoded = pdir / f"serial-r{repeat + 1}.vvfa"
                    decoded = pdir / f"serial-r{repeat + 1}.pcm"
                    et, er = run_timed([vvf, "encode", str(source["source_path"]), "-o", str(encoded),
                                        *base_args, "--max-samples", str(limits["max_samples"]),
                                        "--max-bytes", str(limits["max_bytes"])], args.timeout, time_exe, evidence_log)
                    dt, dr = run_timed([vvf, "decode", str(encoded), "-o", str(decoded),
                                        "--max-samples", str(limits["max_samples"]),
                                        "--max-bytes", str(limits["max_bytes"])], args.timeout, time_exe, evidence_log)
                    exact = decoded.read_bytes() == source["_canonical_pcm"]
                    if repeat == 0:
                        digest = sha256_file(encoded)
                        same_repeat = True
                    else:
                        repeat_comparison = compare_encoded_files(pdir / "serial-r1.vvfa", encoded)
                        digest = repeat_comparison["candidate_sha256"]
                        same_repeat = repeat_comparison["matches"]
                    serial_sizes.append(encoded.stat().st_size)
                    enc_times.append(et); dec_times.append(dt); enc_rss.append(er); dec_rss.append(dr)
                    serial_exact.append(exact); serial_hashes.append(digest); serial_repeat_match.append(same_repeat)
                    _append_event(evidence_log, {"event": "observation", "kind": "serial",
                        "source_id": source["id"], "profile": profile, "repeat": repeat + 1,
                        "status": "pass" if exact and same_repeat else "fail",
                        "encoded_bytes": serial_sizes[-1], "encoded_sha256": digest,
                        "samples_exact": exact, "repeat_bytes_match": same_repeat,
                        "encode_s": et, "decode_s": dt,
                        "encode_peak_rss_kib": er, "decode_peak_rss_kib": dr})
                    if not exact:
                        failures.append(f"{source['id']}/{profile}/serial-r{repeat + 1}: PCM mismatch")
                    if not same_repeat:
                        failures.append(f"{source['id']}/{profile}/serial-r{repeat + 1}: encoded bytes differ from serial-r1")
                    else:
                        if exact:
                            decoded.unlink()
                            if repeat > 0:
                                encoded.unlink()
                worker_runs = {}
                for workers in sorted({1, 2, 4, args.workers}):
                    parallel = pdir / f"parallel-w{workers}.vvfa"
                    pet, per = run_timed([vvf, "encode", str(source["source_path"]), "-o", str(parallel),
                                          *base_args, "--workers", str(workers),
                                          "--max-samples", str(limits["max_samples"]),
                                          "--max-bytes", str(limits["max_bytes"])], args.timeout, time_exe, evidence_log)
                    worker_comparison = compare_encoded_files(pdir / "serial-r1.vvfa", parallel)
                    same = worker_comparison["matches"]
                    worker_size = parallel.stat().st_size
                    worker_runs[str(workers)] = {"matches_serial": same, "encode_s": pet,
                                                 "peak_rss_kib": per,
                                                 "sha256": worker_comparison["candidate_sha256"],
                                                 "serial_sha256": worker_comparison["reference_sha256"]}
                    _append_event(evidence_log, {"event": "observation", "kind": "worker",
                        "source_id": source["id"], "profile": profile, "workers": workers,
                        "status": "pass" if same and serial_exact[0] else "fail",
                        "encoded_bytes": worker_size, "encoded_sha256": worker_comparison["candidate_sha256"],
                        "matches_serial_bytes": same,
                        "source_pcm_exact_via_serial_match": bool(same and serial_exact[0]),
                        "encode_s": pet, "encode_peak_rss_kib": per})
                    if not same:
                        failures.append(f"{source['id']}/{profile}: serial/{workers}-worker bytes differ")
                    elif workers != args.workers:
                        parallel.unlink()
                parallel_match = all(x["matches_serial"] for x in worker_runs.values())
                profile_row = {"profile_args": base_args, "warmups": args.warmup,
                    "warmup_exact": all(warmup_exact),
                    "serial_parallel_bytes_match": parallel_match, "worker_runs": worker_runs,
                    "serial_encoded_bytes": serial_sizes, "serial_exact": serial_exact,
                    "serial_sha256": serial_hashes, "serial_repeat_bytes_match": serial_repeat_match,
                    "encoded_bytes_median": statistics.median(serial_sizes),
                    "bits_per_sample": 8 * statistics.median(serial_sizes) / (source["frames"] * source["channels"]),
                    "encode_s": enc_times, "encode_s_median": statistics.median(enc_times),
                    "encode_s_min": min(enc_times), "encode_s_max": max(enc_times),
                    "decode_s": dec_times, "decode_s_median": statistics.median(dec_times),
                    "decode_s_min": min(dec_times), "decode_s_max": max(dec_times),
                    "encode_peak_rss_kib": enc_rss, "decode_peak_rss_kib": dec_rss,
                    "encode_x_realtime": source["_wav"]["duration_s"] / statistics.median(enc_times),
                    "decode_x_realtime": source["_wav"]["duration_s"] / statistics.median(dec_times),
                    "flac_references": source_row["flac_references"]}
                source_row["profiles"][profile] = profile_row
            reports.append(source_row)
        coverage = corpus_coverage(sources)
        selected = args.compression_profile
        comparison = summarize_release_comparison(reports, selected)
        comparison_rows = comparison["rows"]
        weighted_ratio = comparison["weighted_ratio"]
        compression_pass = comparison["compression_pass"]
        speed_rows = [s["profiles"][selected] for s in reports
                      if s["classification"] == "original_lossless" and s.get("split") == "held_out"
                      and s["channels"] == 2 and s["sample_rate"] == 48000]
        speed_pass = bool(speed_rows) and all(p["encode_x_realtime"] >= 2 and p["decode_x_realtime"] >= 100 for p in speed_rows)
        integrity_pass = not failures and all(all(p["serial_parallel_bytes_match"] and p["warmup_exact"]
                              and all(p["serial_repeat_bytes_match"])
                              for p in s["profiles"].values()) for s in reports)
        frozen = (manifest.get("configuration_frozen") is True and
                  isinstance(manifest.get("configuration_id"), str) and bool(manifest["configuration_id"].strip()))
        gates = {"exactness_and_determinism": integrity_pass,
                 "required_flac_references": comparison["required_flac_references_pass"],
                 "release_corpus_coverage": coverage["passed"],
                 "held_out_configuration": frozen and coverage["held_out_count"] > 0,
                 "compression_vs_flac8": compression_pass,
                 "desktop_stereo_speed": speed_pass}
        if args.mode == "smoke":
            qualified = False
            status = "smoke_only_not_corpus_qualified"
        else:
            qualified = all(gates.values())
            status = "qualified" if qualified else "failed_required_gates"
        output = {"schema": REPORT_SCHEMA, "status": status, "mode": args.mode,
                  "corpus_qualified": qualified, "created_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                  "manifest": {"path": Path(args.manifest).name, "schema": manifest["schema"],
                               "declared_version": manifest.get("version"),
                               "configuration_frozen": manifest.get("configuration_frozen") is True,
                               "configuration_id": manifest.get("configuration_id")},
                  "configuration": {"profiles": {p: specs[p] for p in profiles},
                      "compression_profile": selected, "repeats": args.repeats,
                      "warmup": args.warmup, "workers": args.workers, "timeout_s": args.timeout,
                      "max_source_bytes": args.max_source_bytes,
                      "max_corpus_pcm_bytes": args.max_corpus_pcm_bytes,
                      "runner_memory": {"canonical_pcm_retained_bytes": sum(len(s["_canonical_pcm"]) for s in sources),
                          "canonical_pcm_cap_bytes": args.max_corpus_pcm_bytes,
                          "max_one_source_wav_bytes": args.max_source_bytes,
                          "codec_child_rss_is_measured_separately": True},
                      "command_templates": {
                          "vvf_encode": [vvf, "encode", "<manifest-relative-source>", "-o",
                                         "<unique-output>", "<profile-arguments>", "--max-samples", "<frames*channels>",
                                         "--max-bytes", "<audio-v1-geometry-bound>"],
                          "vvf_decode": [vvf, "decode", "<encoded-vvfa>", "-o", "<unique-pcm-output>",
                                         "--max-samples", "<frames*channels>", "--max-bytes", "<audio-v1-geometry-bound>"],
                          "vvf_parallel_encode": [vvf, "encode", "<manifest-relative-source>", "-o",
                                                  "<unique-output>", "<profile-arguments>", "--workers", "1|2|4|configured"],
                          "ffmpeg_reference_encode": [ffmpeg, "-i", "<validated-source-wav>",
                              "-map_metadata", "-1", "-c:a", "flac",
                              "-compression_level", "8|12", "<unique-flac-output>"],
                          "ffmpeg_reference_decode": [ffmpeg, "-i", "<flac>", "-f",
                              "u8|s16le|s24le", "-c:a", "pcm_u8|pcm_s16le|pcm_s24le", "<unique-output>"],
                          "rss_wrapper": [time_exe, "-f", "VVF_PEAK_RSS_KIB=%M", "<command>"]}},
                  "tools": {"vvf_audio_version": _version([vvf, "--version"]),
                      "vvf_audio_sha256": sha256_file(Path(vvf)),
                      "ffmpeg_version": _version([ffmpeg, "-version"]),
                      "ffmpeg_sha256": sha256_file(Path(ffmpeg))},
                  "host": {"system": platform.system(), "release": platform.release(),
                      "machine": platform.machine(), "processor": platform.processor(),
                      "python": sys.version, "cpu_model": _cpu_model()},
                  "revision": _git_revision(), "dirty": _git_dirty(),
                  "command_log": "commands.jsonl",
                  "coverage": coverage, "compression": {"weighted_vvf_flac8_ratio": weighted_ratio,
                      "max_source_ratio": max((x["ratio"] for x in comparison_rows), default=None),
                      "rows": comparison_rows}, "gates": gates, "failures": failures,
                  "sources": reports,
                  "scratch_storage": {"normal_success_retained_bound_bytes": sum(
                      s["resource_limits"]["max_bytes"] * len(profiles) * 2 +
                      (s["frames"] * s["channels"] * 4 + 1024 * 1024) * 2
                      for s in reports),
                      "bound_assumes_success_cleanup": True,
                      "successful_artifacts": "first serial and selected worker stream per profile plus first FLAC-8/FLAC-12 streams",
                      "failed_or_mismatching_intermediates_are_retained_for_review": True},
                  "limitations": ["Smoke mode never qualifies release corpus.",
                      "FLAC-8/12 references are not applicable to float32-bit sources.",
                      "RSS is whole-process peak RSS from the local time executable.",
                      "The runner retains canonical PCM for the manifest, bounded by max_corpus_pcm_bytes; codec RSS is separate.",
                      "No media are downloaded; all inputs are local and manifest-digested."]}
        if args.mode == "release" and not qualified:
            output["exit_code"] = 1
        elif not integrity_pass:
            output["exit_code"] = 1
        return output
    except Exception:
        raise


def _version(cmd: list[str]) -> str:
    try:
        p = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                           timeout=10, check=False)
        return p.stdout.decode(errors="replace").splitlines()[0][:500] if p.stdout else f"exit {p.returncode}"
    except Exception as exc:
        return f"unavailable: {type(exc).__name__}"


def _cpu_model() -> str:
    try:
        for line in Path("/proc/cpuinfo").read_text(errors="replace").splitlines():
            if line.lower().startswith("model name"):
                return line.split(":", 1)[1].strip()
    except OSError:
        pass
    return platform.processor() or "unknown"


def _git_revision() -> str | None:
    try:
        p = subprocess.run(["git", "rev-parse", "HEAD"], stdout=subprocess.PIPE,
                           stderr=subprocess.DEVNULL, timeout=5, check=False)
        return p.stdout.decode().strip() if p.returncode == 0 else None
    except Exception:
        return None


def _git_dirty() -> bool | None:
    try:
        p = subprocess.run(["git", "status", "--porcelain"], stdout=subprocess.PIPE,
                           stderr=subprocess.DEVNULL, timeout=5, check=False)
        return bool(p.stdout.strip()) if p.returncode == 0 else None
    except Exception:
        return None


def _write_report(path: Path, report: dict[str, Any]) -> None:
    with path.open("x", encoding="utf-8") as f:
        json.dump(report, f, indent=2, sort_keys=True)
        f.write("\n")


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--manifest", required=True)
    p.add_argument("--vvf-audio", required=True)
    p.add_argument("--report", required=True, help="new JSON report; never overwritten")
    p.add_argument("--scratch", required=True, help="new scratch directory; never reused")
    p.add_argument("--mode", choices=("smoke", "release"), default="smoke")
    p.add_argument("--profile", action="append", help="named profile, repeatable; default+archival when omitted")
    p.add_argument("--profile-args", action="append", help="custom NAME=JSON_ARRAY encoder argv")
    p.add_argument("--compression-profile", default="archival")
    p.add_argument("--warmup", type=int, default=1, help="unmeasured encode/decode warmups per profile")
    p.add_argument("--repeats", type=int, default=3)
    p.add_argument("--workers", type=int, default=4)
    p.add_argument("--timeout", type=float, default=3600)
    p.add_argument("--max-source-bytes", type=int, default=256 * 1024 * 1024)
    p.add_argument("--max-corpus-pcm-bytes", type=int, default=1024 * 1024 * 1024)
    p.add_argument("--ffmpeg", default="ffmpeg")
    p.add_argument("--time-executable", default="/usr/bin/time")
    args = p.parse_args(argv)
    report_path = Path(args.report).absolute()
    scratch_preexisted = Path(args.scratch).exists()
    try:
        report = qualify(args)
        _write_report(report_path, report)
        print(json.dumps({"status": report["status"], "report": str(report_path),
                          "gates": report["gates"]}, indent=2))
        return 1 if report.get("exit_code") else 0
    except Exception as exc:
        failure = {"schema": REPORT_SCHEMA, "status": "runner_error",
                   "mode": args.mode, "corpus_qualified": False,
                   "error": f"{type(exc).__name__}: {exc}",
                   "manifest": Path(args.manifest).name,
                   "scratch": Path(args.scratch).name,
                   "command_log": ("commands.jsonl" if not scratch_preexisted and
                                   (Path(args.scratch) / "commands.jsonl").is_file() else None),
                   "partial_observations_retained": (not scratch_preexisted and
                                   (Path(args.scratch) / "commands.jsonl").is_file()),
                   "limitations": ["This report records an unsuccessful runner invocation."]}
        try:
            _write_report(report_path, failure)
        except FileExistsError:
            print(f"error: report already exists; refusing overwrite: {report_path}", file=sys.stderr)
            return 2
        except Exception as write_exc:
            print(f"error: {failure['error']}; report write failed: {write_exc}", file=sys.stderr)
            return 2
        print(json.dumps(failure, indent=2), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
