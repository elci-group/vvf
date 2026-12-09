# VVF-AUD-002 execution ledger

Date: 2026-12-02. Directive: [VVF-AUD-002](../directives/VVF-AUD-002.md).

## Starting state

User authorised a technical directive and execution through a series of Luna
swarms. Existing dirty video changes were recorded and are outside this change.
Agents use `gpt-6-luna` with high reasoning. Central integration owns the directive,
delivery gate and this ledger. Coordination service is temporary: loopback-only
locksmithd with database under `/tmp/vvf-audio-locks`, not a production service.

## Swarm 0 — discovery

Agents: `audio_audit_codec`, `audio_audit_cli`, `audio_audit_evidence`.
All three performed read-only independent discovery and returned findings.

Confirmed implementation: bounded exact audio block codec, Rice and partitioned
Rice, LPC, adaptive segmentation, local parallel validation, direct seeks,
decode-ahead cancellation and rational sample timing. No new high-confidence
arithmetic exploit was identified in this bounded review; this is not a security
certification. WAV RIFF length and extensible metadata validation are incomplete.
CLI output is exposed at its final path before success. Independent wire fixtures
and representative original-lossless qualification evidence are missing.

Baseline command:
`cargo test -p vvf-container --test audio --test audio_parallel --test audio_lane
--test audio_residual --test audio_lpc --release --locked --offline`.
Result: 30 passed, zero failed (9 + 4 + 8 + 5 + 4).

Historical corpus: one lossy-derived stereo recording, not an original-lossless
release corpus. Existing archival bytes 3,828,708; FLAC-8 3,853,823; FLAC-12
3,810,261. Those figures must not be generalised to other content.

## Swarm 1 — assignment

Lane A owns audio CLI hardening and its tests. Lane B owns independent container
conformance tests. Lane C owns qualification tooling and harness tests. Shared
codec changes and documentation integration remain with later swarms/integrator.
Release gates will be updated only from executed checks and retained evidence.

## Swarm 1 — results and central review

Lane B added six independent wire conformance tests. Known answers cover raw i32
and binary32 words, signed previous/gradient prediction, negative-floor stereo
mid-side, a canonical 31-zero Rice escape and uneven partitions. Whole-stream,
incremental and indexed decoders agree. Both debug and release runs passed all
six. Malformed feature declarations, padding, lengths and truncations fail.
The small deterministic mutation campaign is a regression test, not sustained
fuzz qualification. Central review confirmed fixtures are assembled from explicit
wire fields rather than calling the encoder as their oracle.

Lane A implemented strict RIFF/WAVE validation and same-directory staged output.
The initial central combined run passed six standalone handler tests and two new
standalone executable integration tests. These check serial/parallel exact bytes,
decode-ahead, seeks across a block boundary, float words, overwrite/input collision
refusal and corruption cleanup. Later balanced-profile and RF64 regressions are
subject to the final integrated run below.

Lane C implemented the corpus runner and regression tests. Central review
identified incorrect reference handling of sign-extended 16-bit samples, a
compression-row type check and a stale per-profile reference reset. All were fixed
before the recorded asset run. The old corpus harness's filename collisions and
host-endian widening were also fixed. End-to-end tests cover actual FLAC reference
round trips, held-out gate aggregation and serial-repeat byte identity.

## Swarm 2 — compression completion

The explicit balanced preset enables Rice, LPC and partitioned Rice with
4096-frame blocks; it disables PSDR and adaptive subdivision. Default and archival
settings remain compatibility baselines. A three-repeat pre-change probe on the
existing decoded-lossy recording measured archival median 13.812 s and the
balanced-equivalent settings 5.397 s: 2.56x faster, with 3,832,191 bytes against
3,828,708 (+0.091%). Every reconstructed sample matched, and repeats had identical
encoded SHA-256. This is a single-source, startup-inclusive shared-host probe
without warmup, not release performance qualification. Raw observations:
[audio-profile-baseline.json](audio-profile-baseline.json).

The user then supplied `test-assets/Triggered (Nice Arrangement).wav` (141.2 s,
stereo PCM s16le, 48 kHz) and `test-assets/raw_iphone_footage.MOV` (12.476667 s,
mono PCM s16le audio, 48 kHz; HEVC video). Camera audio extracted to WAV has
byte-identical PCM to an independent stream-copy dump. Supplied PCM is labelled
as such; Suno's upstream generation/encoding history has not been independently
verified. No studio-master or representative-corpus claim follows from the WAV
extension. Assets are used locally; redistribution rights are not asserted.

The local analysis run, including a retry with access to analyzer caches, returned
provisional 73/100 against the required 80. Analyzer integrity was degraded,
including the existing Poka unknown-tool `traci` error. G14 therefore remains
unpassed; this programme does not lower the threshold.

## Integrated reconstruction regression

`cargo test --workspace --release --locked --offline` passed **691 tests, zero
failures, zero ignored** across 98 test/doc-test suites. The first sandboxed run
failed six network socket tests with `Operation not permitted`; the authorised
outside-sandbox rerun passed the complete workspace. Those are environmental
failures, not suppressed tests. The final profile-fixture Clippy cleanup is
covered again by scoped acceptance.

`deliver --spec docs/evidence/audio-deliver.toml --allow-commands --strict
--format json` passed every existing audio check, including format, Clippy,
container library tests, CLI, residuals, LPC, queues, seeks and decode lane.
The additional AUD-002 delivery gate covers new conformance/profile/process
regressions and qualification tooling separately.

The new executable was installed as `bin/vvf-audio` using the repository Baby
recipe. Default and archival algorithms were not changed; the balanced constructor
is additive and uses the existing audio-v1 feature declarations and decoder.

## Swarm 3 — independent review and disposition

Lane B reviewed the audio CLI and root process tests without editing them; it
found no concrete sample-loss, bounds, overwrite-race or ordinary-error-cleanup
defect. Lane A reviewed the balanced preset, conformance fixtures and mutation
probe; its Clippy finding in the profile fixture was fixed and strict checks pass.
Lane B independently reviewed the runner's post-fix release gates and found no
remaining concrete false-pass in that bounded review.

Lane C reviewed CI/documentation. Missing audio manifest/historical-harness CI
triggers were added. Linux CI now requires FFmpeg and time; Windows explicitly
does not execute the POSIX reference integration. Documentation now explains
held-out splits, frozen configuration IDs, declared provenance, memory caps and
staging recovery. Workflow YAML/static checks pass; hosted Windows execution and
actionlint remain unexecuted. No reviewer certified an enterprise release.

Review also found failure-observation loss on subprocess exceptions. The current
runner creates and fsyncs `commands.jsonl` in fresh scratch, recording sanitized
command events and semantic observations before cleanup: source/profile/repeat,
exactness, encoded sizes/hashes, elapsed time and RSS. Timeout handling kills and
reaps the process tree. Targeted tests preserve earlier observations after an
injected later timeout. This logging/lifecycle follow-up landed after the completed
successful asset run; that run retains its full successful JSON metrics and the
exact executed script snapshot, but does not claim to contain the newer JSONL log.

## Supplied-asset measurements

Command: `python3 artifacts/audio-aud002/audio_qualify.executed.py --manifest
artifacts/audio-aud002/corpus/manifest.json --vvf-audio /home/sal/vvf/bin/vvf-audio
--report artifacts/audio-aud002/qualification.json --scratch
artifacts/audio-aud002/measurements --mode smoke --profile archival --profile
balanced --compression-profile balanced --repeats 3 --warmup 1 --workers 4`.

Frozen configuration ID: `AUD002-2c888d87ea1ee17c2fa9`. Executed runner SHA-256:
`64ec2d95b108d3352585fe7dcd987cda07e802378c9da49a09eddc118d9071ab`.
Sources and executable digests, tool versions, raw repetitions, min/median/max,
process RSS and every profile's worker checks are retained in the machine report.
The two newly supplied files were held out; the older interview was tuning data.
The full run completed successfully with **no mismatches and no failed checks**
other than the explicitly unqualified release-corpus coverage gate.

| Supplied PCM | Archival bytes | Balanced bytes | FLAC-8 bytes | FLAC-12 bytes | Archival / balanced encode median |
|---|---:|---:|---:|---:|---:|
| Suno, stereo 48 kHz, 141.2 s | 12,606,108 | 12,646,939 | 12,921,644 | 12,644,456 | 33.535 / 13.299 s |
| iPhone, mono 48 kHz, 598,922 samples | 487,990 | 488,525 | 503,429 | 495,163 | 0.620 / 0.315 s |
| Earlier lossy-derived interview, tuning only | 3,828,708 | 3,832,191 | 3,853,823 | 3,810,261 | 14.462 / 5.645 s |

Balanced is 2.52x faster on the Suno track at +0.324% bytes versus archival, and
2.13% smaller than FLAC-8. On camera PCM it is 2.96% smaller than FLAC-8 and
1.97x faster than archival. Balanced is 0.020% larger than FLAC-12 on Suno and
1.34% smaller on camera PCM. Do not replace those individual tradeoffs with a
universal superiority claim. The camera WAV's exact sample duration is 12.477542 s;
the MOV's nominal stream duration reported by ffprobe was 12.476667 s. All
598,922 stream-copy PCM samples were retained and independently compared.

All three measured serial repetitions and 1/2/4-worker outputs are byte-identical
for each source/profile. Balanced decode medians were 0.454 s (Suno), 0.0315 s
(camera) and 0.220 s (interview); stereo real-time decode factors exceed 100 on
this declared host. These are startup-inclusive shared-host observations, not
cross-platform, energy, real-time-device or tail-latency qualification.

The two held-out originals total only 153.68 seconds and have declared rather
than independently audited provenance. The manifest falls short of the twelve
sources, thirty minutes, independent speech/music origins, surround and
high-resolution requirements. `corpus_qualified` is **false**. Profile comparison
alone does not close G09's mechanism-ablation or representative-corpus gate.

## Mechanism diagnostics on the supplied held-out PCM

`python3 artifacts/audio-aud002/ablate.py` ran eight variations on each of the
two supplied assets, **16 exact reconstructions, zero mismatches**. It independently
disabled SSE, TRP including LPC, AADC, LPC, Rice including partitions, and
partitions; it also added PSDR and adaptive segmentation back to balanced.
Raw flags, bytes, hashes and single-run timings are retained in
[audio-completion-ablation.json](audio-completion-ablation.json).

On Suno, removing LPC added 2,349,714 bytes; removing Rice/partitions added
4,252,686; removing AADC added 1,709,225; removing partitions added 143,119.
Removing SSE or adding PSDR changed no bytes on either source. Adaptive
segmentation saved 40,831 bytes on Suno and 535 on camera audio, with additional
encode work. The frozen balanced preset was not retuned from these observations.
These are mechanism diagnostics on two files, not representative-corpus or
repeated timing qualification; G09's release requirement remains pending.

## Final verification and release disposition

The final scoped gate passed **14/14 checks**:
`deliver --spec docs/evidence/audio-completion.deliver.toml --allow-commands
--strict --format json`. The first run caught a missing stable source ID in the
new real-FFmpeg test fixture after semantic logging was added. The fixture was
fixed, the complete **14-test Python suite passed**, and the full scoped gate was
rerun successfully. Both successful delivery reports are retained:
[new completion gate](audio-completion-deliver.json),
[existing audio gate](audio-completion-existing-deliver.json).

A fresh end-to-end run of the final runner on the camera PCM also passed exact
serial repetition, 1/2/4-worker identity and both FLAC references. Its create-only
`artifacts/audio-aud002/logging-smoke/commands.jsonl` contains 68 flushed events,
including 14 semantic observations. The mono-only run has no stereo-speed cohort
and correctly does not pass that gate; it is explicitly smoke-only. The earlier
three-source report remains the performance evidence:
[audio-completion-qualification.json](audio-completion-qualification.json).

The final whole-repository analysis remains **73/100, provisional**, with degraded
coverage, below the unchanged required 80:
[audio-completion-uni.json](audio-completion-uni.json). Whole-workspace strict
Clippy fails in existing non-audio SSP code; whole-workspace format checks report
pre-existing files such as `mesut_probe.rs`; canonical documentation sync reports
stale `A03`, `A04`, `U13`. These broader failures were recorded, not suppressed or
fixed by overwriting unrelated video work. Exact logs are under
`artifacts/audio-aud002/` together with the successful 691-test workspace log.

| Gate | Disposition |
|---|---|
| G01–G06 | Implemented and locally verified: exactness, independent vectors, strict ingestion, atomic no-clobber publication, deterministic workers and bounded queues/limits. Platform scope remains G11. |
| G07–G09 | Selected supplied assets pass observed size/speed targets; 16 mechanism diagnostics are exact. Representative held-out corpus and corpus-qualified profile ablations remain pending. |
| G10 | Deterministic mutation smoke and hostile regressions pass; one CPU-hour sustained fuzzing and independent security qualification are not complete. |
| G11 | Local Linux checks pass; Linux/Windows CI is prepared. Hosted Windows and ARM64 execution remain unverified. |
| G12 | Final runner's 14 unit tests and real asset/logging runs pass; create-only reports, raw failure retention and process-tree timeouts are exercised. |
| G13 | Full release reconstruction (691 tests) and both audio delivery gates pass. Existing broader format/Clippy/documentation drift prevents a globally green repository release. |
| G14 | Fails unchanged >=80 requirement: provisional 73 with degraded analyzer coverage. |
| G15 | Enterprise release not approved; open gates remain explicit. |

The deliverable is the completed local audio implementation and qualification
programme, with executable `bin/vvf-audio`, not an enterprise certification.
Playable-device integration, unified AV packaging and authenticated distributed
audio remain separate integrations. No commit, push or deployment was performed.
The user's original test assets and pre-existing video edits were preserved.

Local compressed examples:
[Suno balanced](../../artifacts/audio-aud002/suno-balanced.vvfa) and
[iPhone balanced](../../artifacts/audio-aud002/iphone-balanced.vvfa).
Sources, frozen manifest, executed runner, first serial/parallel outputs and full
measurement reports remain under `artifacts/audio-aud002` (git-ignored local
artifacts). Decoding the long Suno example requires `--max-samples 13555200`;
decoded output is canonical little-endian i32 PCM, not a metadata-preserving WAV.
