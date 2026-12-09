# VVF-AUD-001 implementation reconciliation

Historical incremental record. Later sections supersede earlier implementation
gaps (for example WAV ingestion is now implemented). The current completion
contract and per-gate status are [VVF-AUD-002](../directives/VVF-AUD-002.md) and
the [execution ledger](audio-completion.md). This document does not certify an
enterprise release or substitute for original-lossless corpus qualification.

## Baseline

Repository search found no PCM ingestion, audio bitstream, audio decode or audio
residency accounting path. Existing source ingestion and containers are video.
No existing audio payload can therefore be measured as a VVF compression ratio.
Existing dirty workspace changes were retained; no video container ABI changed.

## Delivered experimental foundation

`vvf_container::audio` implements an audio-only versioned block stream, checked
framing, payload CRC32, raw fallback, integer predictive residuals, observed-range
packing (SSE), constant/previous/gradient/periodic prediction (TRP), reversible
stereo mid-side and channel-zero anchors (AADC), and bounded integer delay with
polarity and exact correction (PSDR). Each mechanism can be independently disabled.
Every block is independent and can be passed to `decode_block` on a caller-owned
execution lane. Final stream order is source-relative. No disk, GPU, network,
floating arithmetic or decoder search is required by the codec.

The public API supports i32 samples and binary32 bit containers, channel order
without speaker-layout semantics, fixed block boundaries, and bounded byte/sample
counts. Raw sample payloads are always available; framing can expand noise.
The whole-stream helper holds its output. Incremental Read/Write APIs and the
standalone `vvf-audio` CLI now process one block at a time. Failed I/O poisons
codec state; CLI failures remove newly created partial output. This does not
establish a measured streaming working-memory target or async worker integration.

## Measured synthetic evidence

Run `cargo run -p vvf-container --example audio_baseline --release --locked --offline`.
`audio-baseline.csv` contains complete encoded bytes, encode/decode elapsed
microseconds, exact comparison and independent feature masks for silence, ramps,
periodic, delayed stereo and noise. Hardware: x86_64 Intel Core 5 120U, Linux;
release Rust build. Single-run timings are informational, not latency percentiles.
Each fixture has 4096 stereo frames at 48 kHz, represented as i32 (32768 bytes).
Silence uses 236 bytes with all mechanisms; noise uses 33004 including framing.
There is no measured corpus advantage against FLAC or any other audio codec.
`audio-reference.json` now adds five synthetic comparisons against FFmpeg 6.1.1
FLAC/ALAC and Zstandard 1.5.5. All twenty decoded outputs exactly matched source
PCM. These fixtures use 16-bit precision left-justified in i32 containers; complete
file sizes on short clips are sensitive to reference container padding. VVF was
larger than FLAC on the ramp fixture. Timings include process startup and file I/O;
they do not establish codec-only speed, first-sample latency or competitive gates.

Release audio tests cover all 16 mechanism combinations, 1/2/6/32 channels,
integer extremes, shifted polarity, NaN payloads, signed zero, deterministic
re-encoding, raw byte accounting, truncations, mutations and resource limits.
Direct payload tests bypass the checksum to exercise structural validation.
The existing container library's 53 tests also passed. Targeted Clippy and
format checks are required by the accompanying delivery specification.

## Remaining directive programme and acceptance gates

All fifteen enterprise acceptance gates remain open pending their complete
qualification; this change supplies prototypes for portions of those gates.

1. Reference corpus: acquire speech/music/surround/studio sources with provenance.
2. Wire contract: experimental v1 is written; stability and interoperability open.
3. Audio-only: incremental library and raw PCM CLI exist; WAV ingestion and final packaging open.
4. Mechanisms: foundational variants exist; harmonic synthesis, gain/filter paths,
   adaptive zonal grouping and shared transformation chains open.
5. Arbitration: complete record bytes plus operation penalty, opt-in bounded Rice
   and bounded subdivision exist; calibrated profiles, general Golomb/entropy
   candidates and representative segmentation qualification open.
6. Determinism: local exact tests pass; cross-platform matrix open.
7. Bounds: block and sample limits exist; fuzzing and measured peak RSS open.
8. AV synchronisation: sample ranges and exact rational source/video tick conversion
   exist; device clocks, unified container timing and playback integration open.
9. RAM-first async: bounded local encoding and a dedicated asynchronous decode
   lane exist; OS/device scheduling and real-time playback qualification open.
10. Distributed: local work identities, exact returned-payload validation, shared
    unstarted-work acquisition and deterministic assembly exist. Network transport,
    remote authorisation and distributed scheduler integration remain open.
11. Competitive benchmarks: synthetic FLAC/ALAC/Zstandard comparisons exist; representative corpus and other reference codecs open.
12. Ablation: synthetic report exists; representative corpus ablations open.
13. Security: parser tests exist; sustained fuzzing and audit open.
14. Playback: hardware declared for microbench only; real-time playback open.
15. Profiles: simple cost knob exists; measured named profile qualification open.

No lossless-to-lossy storage parity, compression superiority, decoder throughput,
energy, P95/P99 latency or production readiness is claimed. Audio is experimental
and is not silently enabled in existing video encoding profiles.

## Continuation validation and workspace constraint

Nine audio tests passed in release, including incremental/whole-stream equivalence,
I/O failure poisoning, incomplete finish, effective-depth coding and widened side
minima. The standalone CLI test passed and all 20 external comparison round trips
were exact. Targeted container Clippy passed with warnings denied. The audio
binary was built and installed with the repository's Baby workflow.

The main `vvf` frontend initially passed its new CLI integration test, then a
subsequent build encountered three mismatched calls in the separately changing
`apps/vvf-cli/src/tiled.rs` (write_windows/consolidate). That video work was left
untouched. The standalone `vvf-audio` target builds independently. Workspace-wide
build acceptance remains open; warnings in existing non-audio dependencies also
remain outside this change's targeted Clippy result.

## Bounded parallel execution and seeking

Local encoding now accepts incremental PCM into a shared RAM queue. A fixed
canonical window bounds queued, executing and completed jobs together. Workers
consume independent unstarted blocks; results are matched by first frame, frame
count and channel count, reconstructed and compared against retained canonical
source before serialisation. No worker-returned source samples are trusted.
Failures and panics produce controlled errors. This is local execution, not a
claim of integrated or authorised remote worker support.

The new seek reader scans existing framing into a memory-budgeted index, then
reconstructs only selected blocks. Tests show that corruption in a preceding
unselected payload does not prevent a later seek, while selecting the corrupt
payload fails. Full-stream validation still requires decoding all blocks.

Validation adds four release integration tests for 1/2/4-worker equivalence,
integer/float bits, window and reservation bounds, admission before output,
truncation/trailing samples, empty streams, out-of-range seeks and index budgets.
A library test forces out-of-order completion, injects an incorrect worker
payload and injects worker panics. Both standalone CLI tests pass, including
parallel/serial byte equality and a range spanning a block boundary. The library
suite now contains 54 passing tests, in addition to nine audio and four parallel
integration tests. Targeted codec and standalone frontend Clippy pass.

`audio-parallel.json` records one in-process synthetic run on Intel Core 5 120U,
Linux x86_64, Rust release build. For 32768 stereo frames at 48 kHz, the serial
encode took 98.47 ms, versus 101.47/64.56/53.63 ms for 1/2/4 worker lanes,
including exact coordinator result validation. Every output was byte-identical.
The 4-worker reservation was 2023688 bytes and maximum window occupancy was 8.
This is an accounting reservation, not measured RSS. Block/startup latency and
in-memory seek timings are retained in the JSON; no real-time playback, embedded,
cross-platform, energy or representative-corpus gate is closed by this probe.

## Asynchronous decode lane and exact presentation time

A dedicated audio thread now reconstructs into a bounded queue independently of
video/GPU work. Queue slots cover completed and in-progress output together;
preflight reservation includes decoder scratch and a configured worker stack.
Header, startup threshold and sample waits use explicit deadlines. Timeouts can
be retried. Cancellation discards queued output and wakes queue operations;
shutdown waits are bounded. Arbitrary blocking input must provide its own I/O
interruption or deadline; a timed-out shutdown detaches until input returns.
No unsupported guarantee of forcibly cancelling external I/O is made.

The CLI adds optional decode-ahead queue, memory and wait settings. Its new test
checks exact asynchronous output, invalid budgets/settings, incompatible seek
options and removal of partially written files after corruption. Eight release
lane/timing tests cover integer and float bits, 1/2/6 channels, queue backpressure,
empty tails, cancellation, prefix-then-error delivery, producer panics, blocked-I/O
shutdown, successful timeout retry, geometry-based payload admission and exact
rational video mapping including output overflow and 24-hour source positions.

The timing adapter retains exact fractional video ticks and provides explicit
floor/ceil sample selection. It is not a device presentation clock and does not
close the AV playback qualification gate. `audio-lane.json` declares hardware and
records one synthetic in-memory run. First-block time includes thread spawn;
wait quantiles include consumer queue waits. Reservation is not measured RSS.
All enterprise acceptance gates remain pending full corpus/platform/device
qualification despite the additional implemented foundations.

## Exact residuals and adaptive segmentation

Bounded Rice now competes with packing for predictor residuals and as a standalone
signed-value expert. Unary prefixes are capped at 31 zeros, followed by either
low bits or an exact escape value. Explicit parameter, width, input, padding and
feature-declaration checks bound reconstruction. Per-record encoded lengths may
not exceed packing, retaining the geometry allocation bound. Raw fallback stays
available. A new mandatory feature bit declares Rice; unsupported older decoders
refuse it. Feature-zero streams and default encoder byte choices are retained.

Opt-in subdivision evaluates at most three bisection levels, gated by observed
range-width evidence, and admits only strict complete-byte savings including
extra block headers. Child blocks carry no external predictor dependencies.
Serial and parallel paths use the same selector; all leaves from a work unit
must exactly cover and reconstruct its retained source before publication.
Nonzero operation penalties bypass subdivision pending calibrated CPU costs.
Saturating cost arithmetic now also handles u64::MAX penalties without wrapping.

Five new release integration tests cover Rice feature negotiation, sparse and
standalone residuals, hostile unary input, split accounting and seeks, exact
serial/parallel/lane agreement, extreme integers, float words and penalty bounds.
A new library test covers escaped values, truncations, trailing/padding rejection
and canonical escape checks. The CLI's fourth test covers both options with
parallel encode and asynchronous decode. All twenty synthetic ablations were
exact. `audio-residual.json` retains encoded/residual bytes, selected Rice record
counts, block counts, elapsed encode/decode time and declared hardware.

Measured sparse-gradient bytes fell from 11436 to 821 with Rice; alternating
silence/noise fell from 16556 to 8512 with subdivision. Noise remained 16556
including framing. Encode cost rose and no mechanism was promoted to default.
The five synthetic fixtures do not qualify a competitive corpus gate, and no
comparison to lossy storage density or universal ratio is inferred.

## TRP-4 linear prediction, partitioned Rice and first real-audio measurement

New opt-in experts, each declared by a mandatory feature bit so earlier decoders
refuse rather than misread them: record mode 10 (quantised LPC, orders up to
32, 1..16-bit stored coefficients, wasted-bit removal, integer-only decode with
an i64 bound below 2^53) and residual coding 36 (Rice with up to 64 partitions).
Encoder analysis is Welch-windowed Levinson-Durbin in binary64 basic arithmetic;
coefficients are stored, so decoders never search or repeat floating analysis.
`--profile archival` enables Rice, partitions, LPC and adaptive blocks with
4096-frame source blocks. The default profile is unchanged. The CLI now accepts
RIFF/WAVE (8/16/24/32-bit integer and float32, extensible headers). Packing and
Rice bit I/O now use word accumulators and arbitration only materialises the
winning record; encoded bytes were verified unchanged on the real source.

Source: user-supplied https://www.youtube.com/watch?v=08p30IpgaPw, 60.1 s
48 kHz stereo, decoded from YouTube's Opus stream to 16-bit PCM (provenance and
hashes in `experiments/audio-08p30IpgaPw/source/SOURCE.md`). Being decoded lossy
audio, it is real signal but not studio-master evidence; one source is not the
§15.1 corpus. Results: `audio-corpus-nba.json`, produced by
`tools/audio_corpus_benchmark.py` on Intel Core 5 120U, Linux x86_64, FFmpeg
6.1.1 encoders with metadata stripped, single wall-clock runs including process
start-up and I/O on a shared machine. All 23 encodings decoded bit-exactly.

| Codec | Bytes | vs FLAC -8 | Encode | Decode |
|---|---:|---:|---:|---:|
| VVF default | 8,579,260 | +122.6% | 54x RT | 924x RT |
| VVF rice+lpc (1024 blocks) | 4,073,587 | +5.7% | 8.7x | 490x |
| **VVF archival** | **3,828,708** | **-0.65%** | 4.4x (7.5x with 4 workers) | 412x |
| FLAC -5 / -8 / -12 | 3,897,098 / 3,853,823 / 3,810,261 | +1.1 / 0 / -1.1% | 331x / 181x / 37x | ~900x |
| WavPack default / -8 | 4,706,851 / 3,850,135 | +22.1 / -0.1% | 268x / 0.3x | 712x / 349x |
| ALAC | 4,682,330 | +21.5% | 181x | 655x |
| TTA | 3,935,323 | +2.1% | 263x | 610x |
| zstd -19 (PCM) | 10,435,484 | +170.8% | 29x | 2161x |

Archival ablations (bytes added when the mechanism is removed): TRP including
LPC 5,703,022; Rice 2,606,368; LPC alone 1,836,119; AADC mid-side 404,971;
partitioned Rice 21,599; adaptive subdivision 3,483; SSE 0; PSDR 0. Block size
4096 versus 1024 saved 233,013 bytes. On this source SSE and PSDR never win
under archival, yet PSDR's 66 delay candidates cost about a third of archival
encode time, and adaptive subdivision costs ~40% more encode time for 0.09%.
Peak RSS: VVF encode 3.0 MiB (5.0 MiB with 4 workers), decode 2.4 MiB, whole
process; FFmpeg references ~50 MiB (process, not codec working memory).

Gate status: this source meets the "within 10% of FLAC" initial gate and the
100x desktop decode gate, but neither is corpus-qualified. Archival encode is
4.4x real time single-threaded versus FLAC -8 at 181x. Known limitation: anchor
modes 5..7 have no wasted-bit field, so left-justified input (e.g. FFmpeg s32
output of 16-bit audio) loses PSDR/AADC anchor gains; WAV ingestion
sign-extends and avoids this. Not promoted to default: promotion, PSDR pruning
and speech/music/surround/high-resolution corpus coverage remain open.
