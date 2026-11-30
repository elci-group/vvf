# VVF-TD-003 Phase 1 — streaming ingestion and windowed verification

**Directive:** [VVF-TD-003](../directives/VVF-TD-003.md), §14 Phase 1 (with §11 and §12)
**Date:** 2026-11-30
**Status:** Implemented in the `hd-experts` working tree (uncommitted). The exit gate is met for ingestion of the 15 s native-4K clip without holding the source. Frame-windowed verification is demonstrated at native 4K up to 8 frames; the 360-frame 4K encode still cannot run, because compilation holds the whole source (Phases 2–3).
**Builds on:** [Phase 0b](td003-phase0b.md) (`source_read`), [Phase 0c](td003-phase0c.md)

## 1. Changes

| Item | Change | Location |
| --- | --- | --- |
| Frame reader | `SourceStream` reads RGBV from any `Read`, a file or a pipe, one frame at a time, and keeps a SHA-256 of exactly the bytes read. Header validation is shared with `source_parse`. It rejects short payloads and trailing bytes, and reports the digest only once every frame has been read. | `crates/vvf-verify/src/stream.rs` |
| Residency admission | Opening a stream needs two frames' worth of `max_output_bytes`. Materializing for compilation (`into_video`) admits the parsed frames against `max_output_bytes` and `max_work`, as `source_parse` does, and no longer against `max_file_bytes`. The serialized source is never resident. | same |
| SHA-256 | FIPS 180-4, standard library only (no new dependency), tested against the FIPS vectors including 10⁶ × `a`. At 9 GB scale it matches coreutils `sha256sum` (§3). | `crates/vvf-verify/src/sha256.rs` |
| Windowed quality | `QualityAccumulator` gives the same `max_error`, MSE and PSNR as `quality`, which now uses it, frame by frame. | `stream.rs`, `lib.rs` |
| `encode` from a file or `-` | The source is streamed in, then **released right after compilation**: expert selection and encoding need only the scene. Final verification decodes 32 MiB windows (`window_frames`), at least one frame each, and compares each window before decoding the next. The comparison source depends on the input: <ul><li>A **file** is re-read, and its digest must equal the first read's. Otherwise the result is `source changed during encoding`, and no output is written.</li><li>A **lossless stdin** source is compared by digest. Exact reconstruction reproduces the RGBV bytes, so the digests are equal; any difference is a failure.</li><li>A **lossy stdin** source cannot be re-read, so it stays resident and is compared frame by frame.</li></ul> The report gains one line: `verification=frames\|digest windows= window_frames= source_sha256= decoded_sha256=`. | `apps/vvf-cli/src/main.rs` |
| `verify --source input.rgbv\|- [--max-error N]` | Checks any container type against a source stream in the same windowed way, and reports frames, windows, max error, MSE, PSNR and both digests. Geometry or frame-count mismatches, and truncated or padded sources, are rejected. | same |
| Windowed `verify` | Plain `verify` of native, property and temporal containers now decodes in windows instead of one whole-sequence `Video`. CIDM and HDLS already decoded per frame. | same |
| `inspect input.rgbv\|-` | Streams a source and reports its header, repeated frames and SHA-256. Inputs are recognised by stdin or by the RGBV magic. | same |
| Limit flags | `inspect` and `verify` accept `--max-work` and `--max-output-bytes`, as `decode` does. | same |
| Report limits (bug fix) | `report_scene` and `report_temporal` re-parsed the written container with `Limits::default()`. An encode admitted under raised limits therefore wrote its file and then exited 1 with `parsed allocation bytes`. This happened at native 4K, and also in the 0c build (§3). They now use the caller's limits. | same |

`benchmark` and `encode-cidm` keep whole-sequence measurement and are unchanged.

## 2. Output identity

The Phase 0c and Phase 1 builds ran the same corpus: 13 synthetic generators × 5 modes, plus 8 real crops in storage mode at 1e11 work and in default mode. All **81** runs have identical container bytes, exit codes and existing report lines. Every successful run carries the new verification line. Native 4K × 2 and × 8 also produce identical bytes in both builds (§3).

Tests:
- `vvf-verify` adds three unit tests: stream and parse equality with digests, every truncation and trailing byte, residency admission above `max_file_bytes`, and windowed against whole quality.
- It also adds two SHA-256 tests: the FIPS vectors, and split updates.
- `apps/vvf-cli/tests/streaming.rs` adds three integration tests:
  - Stdin and file encodes produce identical files in lossless and lossy modes, and decoded digest equals source digest.
  - `verify --source` accepts the correct source from a file and from a pipe, and rejects an altered byte unless `--max-error` admits it. It also rejects truncated, padded and different sources.
  - A truncated stdin encode is refused without output, and `inspect` reports identical digests from a file and from stdin.

The `source changed during encoding` path is not covered by an automated test.

## 3. Measurements

Peak RSS is GNU time's maximum resident set size. Runs used `ulimit -v 4 GiB` as a guard.

**Full 15 s native-4K clip, ingestion** (360 frames, 3840×2160, 8,957,952,024 bytes). The RGBV header plus ffmpeg's raw RGB were piped straight into `vvf inspect -`, with nothing on disk:

| Measure | Value |
| --- | --- |
| Peak RSS | **73 MiB** |
| Wall time | 41 s, including ffmpeg's AV1 decode |
| SHA-256 | `e9b038f8…e5e13d50`, equal to coreutils `sha256sum` of the same stream (via `tee`) |

`vvf encode -` on the same stream at default limits refuses at the header with `Limit("source allocation/work")` after 10 ms at 26 MiB, writing nothing.

**Native 4K encodes**, `--max-work 1e11 --max-output-bytes 2–3 GiB`, default profile:

| Source | 0c build | Phase 1 build |
| --- | --- | --- |
| 3840×2160×2 | Identical bytes; exit 1 after writing (report bug); 1,619 MiB | 1,620 MiB (the peak is in compilation); verified in 2 windows of 1 frame; decoded = source digest |
| 3840×2160×8 (199 MiB of RGB) | Identical bytes; exit 1 after writing (report bug); 2,312 MiB | **2,028 MiB** (−12%); verified in 8 one-frame windows; decoded = source digest |

Phase 0 recorded that an 8-frame 4K encode exceeded its 1,900 MiB guard. `vvf verify 4k-x2.vvf --source - --max-output-bytes 2 GiB`, with the source piped from ffmpeg, passes with `max_error=0` at 899 MiB. Against the 4K × 8 file it passes at 1,137 MiB. Both peaks are the decoder's parsed scene; decoder residency is out of this directive's scope (§11).

**Real crops**, peak RSS, 0c → Phase 1. The saving is about one to two source sizes wherever the peak used to be in final verification:

| Encode | 0c | Phase 1 |
| --- | --- | --- |
| 960×540×32, storage | 294 MiB | 246 MiB (−16%) |
| 480×270×32, storage | 97 MiB | 85 MiB (−12%) |
| 960×540×16, storage / default | 224 / 174 MiB | 201 / 155 MiB (−10 / −11%) |
| 960×540×8, three timestamps, both modes | 137–219 MiB | 129–207 MiB (−5 to −7%) |
| 960×540×2 and 1920×1080×2 | 103–406 MiB | unchanged; the peak is in compilation or selection |

**Full 15 s duration at reduced resolution** (480×270×360, centre crop at t = 10 s, 140 MiB of RGB). At `--max-work 1e11`, both builds stop at `compiler work`. At `--max-work 1e13 --max-output-bytes 2 GiB`:

| Build | Result |
| --- | --- |
| Phase 0c | 55,619,546 bytes; peak 609 MiB |
| Phase 1 | **Identical bytes; peak 375 MiB (−38%)**. Verified in 5 windows of up to 86 frames, decoded digest equal to source digest (`e35c3a59…`) |

The Phase 1 run shared the machine with other test runs, so its wall time (243 s, against 168 s for 0c) is not comparable.

## 4. Exit gate

| Gate | Status |
| --- | --- |
| 15 s 4K clip ingested without holding the source | **Met**: streamed in at 73 MiB with its digest verified. |
| 15 s 4K clip verified frame-windowed | **Not demonstrable yet.** Verification is windowed, so its residency does not depend on duration. This is shown at native 4K × 8 and at the full 15 s duration at 480×270 (§3). But no 360-frame 4K container can be produced: compilation still materializes the whole source and an O(pixels) programme. That needs the ledger and the Padagonia tiles (Phases 2–3). |
| Lift the 256 MiB whole-file cap for `encode` | **Met**: admission is by the materialized frames against `--max-output-bytes`. |

## 5. Checks

- `cargo test --workspace --release --locked --offline`: 299 passed, 0 failed (Phase 0c: 291; the 8 added tests are listed in §2).
- `cargo clippy -p vvf-verify -p vvf-cli --all-targets -- -D warnings`: clean apart from the pre-existing `vvf-execution` warning. `cargo check -p vvf-cli --all-features`: passes.
- The new files, and `vvf-verify/src/lib.rs` and `vvf-cli/src/main.rs`, are rustfmt-clean.
- `uni --fail-under 80 .`: **73/100 (C, provisional), unchanged, so the gate still fails** ([summary](td003-phase1-uni.json)).
  - The observability tool reports 1,332 diagnostics against 1,311 in Phase 0c. The added ones are on new error-return paths, of the same repository-wide kind: "failure path has no nearby structured diagnostic event". The crates have no logging framework.
  - The review tool's counts (20 findings, 1 major) equal the previous snapshots.

## 6. Not done in Phase 1

- **Compilation still holds the source.** Ingestion streams, but `compile_scene` needs the whole `Video` until bricks exist (Phase 3).
- **No whole-encode ledger.** The source is now released before selection, but the scene, the candidate encodings and the decoder's parsed copy remain unaccounted together (Phase 2).
- **Lossy stdin encodes keep the source resident** for comparison. Spilling it would need the spill store (Phase 4).
- **Decoder residency** during verification is that of the parsed container (§11, follow-up directive).
