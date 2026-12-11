# Experimental native lossless audio

> **In short:** `vvf-audio` stores WAV or raw PCM losslessly, in blocks that can each be decoded on their own, so you can seek without reading from the start. On the measured NBA recording the archival profile is 0.65% smaller than FLAC -8 and 0.5% larger than FLAC -12, but it encodes slowly. Release qualification (an original-lossless corpus, other platforms, sustained fuzzing) is not done.

The completion programme is [VVF-AUD-002](directives/VVF-AUD-002.md), with
an [execution and qualification ledger](evidence/audio-completion.md). It separates
implemented audio compression from release qualification. Original-lossless corpus,
independent platform results and sustained fuzzing are required before an
enterprise-ready claim. The older foundations record is historical evidence.

Build the audio entry point independently of video experiments:

```sh
baby --recipe .baby-audio.toml --install-dir "$PWD/bin" --no-boar --no-clean
bin/vvf-audio encode input.pcm -o output.vvfa --rate 48000 --channels 2
bin/vvf-audio decode output.vvfa -o reconstructed.pcm
cmp input.pcm reconstructed.pcm
```

Input is raw PCM or a RIFF/WAVE file; reconstructed output contains interleaved
little-endian signed 32-bit samples. For raw input, sign-extend smaller integer
PCM to this representation. WAV input (integer PCM 8/16/24/32-bit, including
WAVE_FORMAT_EXTENSIBLE, or IEEE float32) supplies rate, channels and format;
`--rate`, `--channels` or `--format` must agree with it if given. Integer WAV
samples are sign-extended (8-bit is re-centred), so `cmp` the output against a
sign-extended copy, not the WAV file. `--format
f32-bits` treats each 32-bit word as an original IEEE binary32 bit pattern,
including exceptional values. It does not perform float arithmetic. WAV headers,
metadata and channel-layout labels are not preserved by this raw PCM interface.
The CLI prints sample rate, channels and per-channel frame count on completion.
`vvf audio-encode` and `vvf audio-decode` provide the same handler when the video
frontend builds successfully. Outputs must not already exist.

Use `--block-frames 1..4096` (default 1024), `--max-samples N` and `--max-bytes N`
to set framing and total stream limits. Sample limits count interleaved values;
byte limits apply to encoded streams. The default sample cap is 8388608 and
default encoded cap is 64 MiB. These are stream safety caps, not residency limits.
Serial CLI encode/decode process one block at a time, buffering file I/O independently.
Malformed streams, incomplete input, write errors and limit violations fail.
Files created by the command are removed after failure; existing files are
never overwritten. Source modification during encoding is not supported.

`--no-sse`, `--no-trp`, `--no-aadc` and `--no-psdr` independently disable experts.
Effective-depth SSE stores common trailing offset zeros once per record. All
experts retain exact correction samples. No representation is forced to beat
raw storage. No ordinary video profile silently enables this audio experiment.

Library clients can use `vvf_container::audio::stream::{Encoder,Decoder,Header}`
with any standard Write/Read implementation. Encoder push accepts an independently
framed interleaved chunk; finish validates total frames. Decoder next_block returns
validated samples and first source frame, and requires no previous block history.
Calling until None also validates end-of-stream. Discard partial output on errors.
The incremental APIs are synchronous building blocks. An independent asynchronous
decode lane and exact source-to-video timing API are also available below.
Applications still own device playback and clock discipline. Distributed worker
integration is still open.

## Parallel workers and direct seeks

```sh
bin/vvf-audio encode input.pcm -o parallel.vvfa --rate 48000 --channels 2 --workers 4 --queue-blocks 8 --worker-memory-bytes 16777216
bin/vvf-audio decode parallel.vvfa -o excerpt.pcm --start 48000 --frames 24000 --index-bytes 1048576
```

`--workers 1..32`, `--queue-blocks 1..64` or `--worker-memory-bytes N` opts into
parallel encoding (otherwise encoding stays serial). Defaults for this path are
2 workers, a 4-block window and a 64 MiB conservative reservation budget. Jobs
become runnable as PCM enters RAM. Workers acquire unstarted independent blocks
from a shared queue, so faster workers can consume more work without overlapping
ownership. There is no disk stage or fixed per-worker partition to exhaust.

The window covers queued, running and completed work together. It advances after
the preceding window is committed, bounding residency even with a slow first
job. Complete worker results are matched by source range/channel count and decoded
against retained canonical input before source-ordered publication. Worker errors,
incorrect payloads and panics fail the operation. Output bytes match serial
encoding for identical options, regardless of completion order. Thread creation
and result-validation overhead can make parallel encoding slower on small inputs.

The CLI prints block count, peak window occupancy and the preflight reservation.
The reservation covers PCM/result slots, estimated codec scratch, coordinator
buffers and 256 KiB configured stacks per worker. Allocator, runtime and
caller-owned I/O buffering overhead are excluded. It is an admission bound on
these components, not a measured process RSS limit. Application source memory is
not required to contain the whole recording. Library entry point:
`vvf_container::audio::parallel::encode_pcm` with `ParallelOptions`.

Decode `--start` and `--frames` count per-channel sample frames. Start defaults to
zero and an omitted frame count means through end-of-stream. Range bounds use
checked integer arithmetic. The CLI buffers at most 4096 selected frames at once.
`--index-bytes` defaults to 1 MiB and caps logical index-entry storage. Opening the
index scans block headers without reconstructing audio or retaining payloads;
subsequent seeks reconstruct only overlapping blocks. Every selected block must
pass checksum, structure and arithmetic checks. Corruption in an unselected
payload is not checked by a partial decode. Whole-stream decode still validates
all blocks. No persisted seek index or video presentation clock is added.
Library entry point: `vvf_container::audio::seek::IndexedDecoder`.

`cargo run -p vvf-container --example audio_parallel_probe --release --locked --offline`
reports in-process synthetic worker timings, block latency quantiles, startup,
reservation and direct seek latency. [Recorded telemetry](evidence/audio-parallel.json)
is a single run on a declared desktop CPU, not a representative corpus result.

## Opt-in residual coding and acoustic block subdivision

```sh
bin/vvf-audio encode input.pcm -o compact.vvfa --rate 48000 --channels 2 --rice --adaptive-blocks --workers 4
```

`--rice` enables bounded Rice coding as an independent residual expert as well
as for the existing predictors. Each record compares complete packed and Rice
sizes; larger Rice candidates are discarded. Large residuals use an explicit
escape after at most 31 unary zeros. Decoding has bounded input consumption and
accepts no unused bytes or nonzero final padding. The raw PCM fallback remains
available. A mandatory Rice feature bit makes older decoders refuse these streams
rather than interpret a new residual layout as old packing.

`--adaptive-blocks` allows independent acoustic subdivisions within each source
block limit. A cheap range-width check gates further evaluation. At most three
binary split levels are evaluated; new child blocks are at least 128 frames.
Subdivisions compete against the original block including all extra framing.
Only a strict net byte saving is admitted. Predictor state and channel anchors
restart in each leaf, preserving direct seek and independent worker execution.
This is bounded cost-based subdivision, not exhaustive segmentation or audio
recognition. It has no dependency on video shots. Library options are `rice`
and `adaptive` on `vvf_container::audio::Options`; both default to false.
Nonzero operation penalties bypass adaptive splitting until split CPU costs are
calibrated. The mechanisms can be ablated independently or combined.

Parallel queue limits still count submitted source work units; each unit may
produce up to eight final audio blocks. All returned leaves must match retained
canonical PCM and completely cover their authorised source range before output.
CLI `audio_work_units` counts submitted units and `audio_blocks` counts final
serialized leaves. Window reservations include both representations and results.

[Residual ablations](evidence/audio-residual.json) record twenty exact synthetic
comparisons (baseline, Rice, adaptive and both across five fixtures). Rice and
subdivision increased encoder work. On noise neither increased complete storage.
On the sparse-gradient fixture Rice reduced 11436 bytes to 821; on alternating
silence/noise subdivision reduced 16556 to 8512. These are deliberately structured
fixtures, not representative corpus or FLAC superiority claims. Defaults remain
unchanged pending representative measurements. Reproduce with:

```sh
cargo run -p vvf-container --example audio_residual_probe --release --locked --offline
```

## Independent audio decode lane and rational timing

```sh
bin/vvf-audio decode input.vvfa -o reconstructed.pcm --decode-ahead-blocks 4 --decode-memory-bytes 4194304 --decode-wait-ms 5000
```

These options enable a dedicated `vvf-audio-decode` thread with its own bounded
queue. It does not use the video execution pool or wait for GPU/video refinement.
`--decode-ahead-blocks` accepts 1..64; queue slots cover queued output plus the
single block currently being reconstructed. The queue applies backpressure before
starting another block. The CLI drains validated samples to the output file and
prints block count, peak queue occupancy and its conservative reservation.
Decode-ahead currently applies to whole-stream decoding; seek excerpts use the
indexed path. Device playback and OS scheduling guarantees are outside this CLI.

Library entry point `vvf_container::audio::lane::AudioLane::spawn` returns before
header I/O and accepts any owned Send + Read source. `header`, `wait_ready` and
`next_block` accept caller deadlines. Wait timeouts are retryable. `wait_ready`
supports startup thresholds and short valid tails. Earlier validated blocks may
be consumed before a later corruption error is reported; EOF and terminal errors
remain observable on subsequent reads. The complete stream is validated only
when next_block returns None. Shutdown alone does not validate a stream.

A cloneable `Cancellation` handle discards queued output and wakes blocked queue
operations. Drop also cancels without waiting for I/O. `shutdown(timeout)` cancels,
waits for termination and joins a completed worker; the wait is bounded. An
arbitrary Read already blocked in external I/O cannot be forcibly interrupted.
If shutdown times out, the thread is detached until that Read returns. Network or
custom sources must supply their own I/O deadlines or interruption mechanism to
bound resource lifetime. `Cancellation::wait_finished` can observe eventual exit.

The default lane admits four queue slots under a 4 MiB reservation budget. Its
reservation includes worst-case block sample arrays, decoder scratch, queue slots
and a configured 256 KiB thread stack. Runtime/allocator overhead, caller input
buffers and samples already handed to the consumer are outside this accounting;
this is not measured process RSS. Stream payload lengths are checked against
frame/channel geometry before allocation. Producer panics become terminal errors.

`vvf_container::audio::clock::SampleClock` maps source frame identities to the
video timebase without floating-point accumulation. Its constructor takes sample
rate, seconds-per-video-tick numerator/denominator and the video tick where audio
frame zero begins. `timestamp(frame)` retains exact fractional ticks as an integer
remainder and denominator. `frame_at_tick` supports explicit floor/ceil selection,
with checked output ranges. For 48 kHz audio and a 1001/30000 video timebase, the
first video tick spans 1601.6 sample frames: floor selects frame 1601 and ceil
selects 1602. The API retains that fraction instead of rounding every block.

This supplies scheduling and source-time foundations. It does not implement an
audio-device clock, drift correction, a unified AV container, or qualified
real-time playback. [Lane telemetry](evidence/audio-lane.json) records one synthetic
in-memory run with first-block, consumer-wait and full-queue cancellation timings.
Reproduce it with `cargo run -p vvf-container --example audio_lane_probe --release --locked --offline`.

## Reproduce measured comparisons

```sh
python3 tools/audio_benchmark.py --vvf "$PWD/bin/vvf-audio" --output /tmp/audio-new-run
cargo run -p vvf-container --example audio_baseline --release --locked --offline
```

The comparison tool requires local FFmpeg, Zstandard and Bank. It refuses an
existing output directory, generates five deterministic synthetic stereo fixtures,
checks exact decoded PCM for VVF, FFmpeg FLAC/ALAC and Zstandard, and writes sizes,
process elapsed times, source digests and tool versions. Default duration is
16384 frames at 48 kHz; `--frames` allows 1024..480000. Reference formats and
container overhead are included. These short fixtures strongly expose container
padding and startup costs; results are not representative music/speech estimates.
The fixture source precision is 16 bits left-justified in 32-bit PCM words.
Compression of this noise fixture exploits padding bits, not random information.

See [wire specification](../specs/audio-v1.md), [measured data](evidence/audio-reference.json)
and [remaining acceptance gates](evidence/audio-foundations.md).


## Linear prediction, partitioned Rice and the archival profile

```sh
bin/vvf-audio encode input.wav -o archival.vvfa --profile archival --workers 4
bin/vvf-audio encode input.wav -o custom.vvfa --rice --lpc --rice-partitions
```

`--lpc` adds TRP-4 quantised linear prediction (orders up to 32, stored integer
coefficients, integer-only reconstruction, mandatory feature bit 1).
`--rice-partitions` adds Rice coding with up to 64 partitions per record, each
with its own parameter (mandatory feature bit 2). `--profile archival` enables
Rice, partitioned Rice, LPC and adaptive blocks with 4096-frame source blocks.
Options apply in order, so a later flag modifies the profile; `--profile
default` resets. All remain opt-in; the default encoder is unchanged.
Decoders that predate these feature bits refuse such streams.

`--profile balanced` enables Rice, partitioned Rice and LPC with 4096-frame
blocks while omitting PSDR's delayed-channel search and adaptive subdivision.
Use it when encode time matters; `archival` still tries those additional searches
for potentially smaller files. Neither profile changes reconstruction accuracy.
On the initial single-source probe balanced-equivalent settings encoded 2.56x
faster for 0.091% more bytes; consult the
[completion ledger](evidence/audio-completion.md) for subsequent asset measurements
and the scope of that observation. It is not a universal compression guarantee.

## Input validation and safe publication

RIFF size must match the complete file, and every chunk must fit that extent.
The parser rejects duplicate format/data chunks, data before format, inconsistent
byte rate or block alignment, invalid rate/channel counts and malformed trailing
chunks. Unknown ancillary chunks use fixed-size scratch. RF64, BW64 and big-endian
RIFX WAVE are explicitly unsupported, even when raw PCM settings are supplied.
Standard PCM/float format chunks are 16 bytes, or 18 bytes with a zero extension.
Extensible WAV requires a 40-byte format chunk, cbSize 22, an exact PCM/IEEE-float
GUID and valid precision equal to the container precision. A nonzero channel mask
must name exactly the declared number of channels. Reduced valid precision is
rejected; channel labels and WAV metadata are not retained in VVFA.

Encode and decode stage output beside the requested destination as
`.vvf-audio-PID-ID.stage`. The final path stays absent until the operation validates,
flushes and syncs its file. A same-filesystem hard link then publishes it atomically
without replacing an existing or concurrently created destination. Filesystems
that cannot provide hard links fail closed. Ordinary errors remove the staging
file; they never remove a different process's destination. Power-loss durability
of the directory entry is not guaranteed: the directory is not fsynced.

A killed process may leave an orphan staging file. Confirm its producing process
has stopped and that no encode/decode owns it before removing that specific file.
Do not delete files matching a broad staging glob while work is active. An output
path collision is resolved by choosing a new path, not overwriting the old result.
CLI limits apply to stream samples/bytes; worker reservations are separately
documented accounting bounds, rather than hard process-RSS caps.

## Offline qualification and release status

`tools/audio_qualify.py` checks a versioned corpus manifest and whole-file SHA-256
before running local tools. Start from `docs/audio-corpus.example.json`; place a
real manifest above its local sources and use paths relative to that directory.
Record provenance, local-use permission, sample geometry, content class and
original-lossless/decoded-lossy/synthetic classification. A PCM/WAV extension
alone does not establish studio-master provenance. The runner never downloads
media. Use unique report and scratch paths for each invocation.

For release evaluation, each original source declares `split: "tuning"` or
`split: "held_out"`. Only held-out originals contribute to release coverage,
compression and performance gates. Freeze profile settings before observing those
results, then declare manifest-root `configuration_frozen: true` and a nonempty
`configuration_id` identifying that fixed configuration. Smoke runs may omit these
declarations and always remain unqualified. Source origin and content labels are
declarations requiring maintainer provenance review; the tool cannot independently
verify recording history, licences or source independence.

```sh
python3 tools/audio_qualify.py --manifest /path/to/corpus/manifest.json \
  --vvf-audio "$PWD/bin/vvf-audio" --report /tmp/audio-smoke-new.json \
  --scratch /tmp/audio-smoke-new --mode smoke \
  --profile archival --profile balanced --compression-profile balanced
```

Smoke mode validates the selected inputs while explicitly declining release-corpus
qualification. Release mode requires the directive's original-lossless content
coverage, exact references, compression and speed gates; a failed required gate
returns nonzero. Reports retain measurements and limitations rather than treating
missing references as a pass. Float words have no bit-preserving FLAC reference;
that applicability boundary must remain visible. Codec tests, platform qualification,
sustained fuzzing and repository analysis remain separate acceptance gates.
The runner defaults to a 256 MiB per-WAV input limit and a 1 GiB aggregate
canonical-PCM retention budget (`--max-source-bytes`, `--max-corpus-pcm-bytes`).
These bound its Python-side corpus handling, separately from measured codec child
RSS. Fresh scratch retains command and semantic observations in `commands.jsonl`,
including failures and timeouts. POSIX timeout handling kills the process group;
Windows uses process-tree termination. Successful generated decode intermediates
may be removed after comparison; original inputs are preserved.

Independent format regressions run with
`cargo test -p vvf-container --test audio_conformance --test audio_profiles`.
The deterministic mutation probe runs with
`cargo run -p vvf-container --example audio_fuzz --release -- --iterations 1000000`.
Use `--seconds` for sustained runs, retain process CPU-time evidence and the seed,
and do not label a short smoke campaign as the one-CPU-hour release gate.

Reproduce the real-source comparison and ablations (FFmpeg and zstd required):

```sh
python3 -I tools/audio_corpus_benchmark.py --vvf-audio "$PWD/bin/vvf-audio" \
  --source experiments/audio-08p30IpgaPw/source/decoded-s16.wav \
  --work /tmp/vvf-audio-bench --output /tmp/audio-corpus.json
```

See `experiments/audio-08p30IpgaPw/source/SOURCE.md` for acquiring the source and
`docs/evidence/audio-corpus-nba.json` for the recorded results.

## Hosted converter (`vvfa-convertd`)

[`apps/vvfa-convert`](../apps/vvfa-convert/README.md) wraps this codec in a small HTTP service with a drop-a-file page. It accepts lossless audio only: WAV/RF64, FLAC, AIFF, ALAC, WavPack, TTA, APE or TAK, recognised by magic bytes and checked against a lossless-codec allowlist. ffmpeg decodes the first audio stream with only the `file` protocol and a forced demuxer. Samples are widened exactly as `vvf-audio encode` widens WAV samples. The service decodes the `.vvfa` again and compares every sample with the source before returning it. On the 60 s recording above, WAV and FLAC uploads both produced files byte-identical to `vvf-audio encode --profile balanced`. An optional `--brave-verification FILE` serves a Brave Creators verification file, so Brave users can tip the site in BAT. The service itself handles no payments.
