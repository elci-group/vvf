# VVF experimental reference profile: SSP cross-shot long-term references

Status: experimental **version 15**, allocated to the SSP long-term-reference
wrapper (VVF-SSP-001 Phase B1). This file supersedes the earlier, never
allocated zone-tree draft that held the same version number; versions 1–14
keep their meaning and parsers (14 is SS-R regional subspacing), and 16 is
regional gain groups. A version 15 file stores a video shot by shot: shots
with no reference are complete version 13 files, and shots that reuse an
earlier shot's frame store a bare primed payload that decodes only through
the declared reference. Reference implementation: `vvf_core::ssp` (plan
types), `vvf_container::ssp` (wire form), `vvf_container::coded`
(`encode_primed_payload`/`decode_primed_payload`), `vvf_compiler::ssp`
(planner and admission), `vvf_decoder::ssp` (reconstruction).

## Boundaries of Phase B1

- Presentation order equals structural order: shot *k* presents the ticks
  that follow shot *k − 1*, the index's first ticks are the cumulative
  frame counts, and the reordered-map flag bit below is reserved.
- References are flat: a foundation is always declared in a shot that has
  no foundation itself, so reference depth is at most one.
- Reuse is lossless only: every admission decision is made on exact
  encodings of whole frames; the format carries no error budget.
- The measured evidence is synthetic-corpus only (exact recurrence by
  construction, `vvf_verify::ssp_corpus`); nothing here claims real-footage
  savings.
- CLI integration is deferred; everything is a library surface.

## Layout

All fixed integers are unsigned little endian. File = header ∣ children ∣
index ∣ trailer.

| Field | Bytes / interpretation |
| --- | --- |
| Header (40 B) | `VVF0`, u16 = 15, u16 flags = 0 (nonzero rejected), then eight u32: width, height, timebase numerator, denominator, frame count, shot count, resident frames (the declared decoder foundation-frame cache bound, at least 1), reserved = 0 |
| Children | one child per shot, in structural order, contiguous |
| Index | u32 shot count, then one entry per shot; the section is called `SIDX` |
| Trailer (16 B) | `SEND`, u64 byte offset of the index, u32 IEEE CRC32 over the 40 header bytes plus the complete index |

An index entry (u64 + 5 × u32 = 28 bytes per shot; the planning prose said
24 bytes while listing fields that total 28, and the field list is kept):

| Field | Bytes / interpretation |
| --- | --- |
| Child length | u64 |
| Child checksum | u32 IEEE CRC32 of the child's bytes |
| Frame count | u32 |
| First presentation tick | u32 |
| Foundation shot | u32; `0xFFFF_FFFF` = none |
| Foundation frame | u32 |

### Children

- **No foundation** (foundation shot `0xFFFF_FFFF`): the child is a
  *complete version 13 file*, modes 1 or 2, with its own CRC and key index.
  Its width, height, timebases and frame count must equal the parent
  header's declaration for that shot. It is independently parseable, like a
  v12 brick.
- **Foundation declared**: the child is a *bare primed payload* — the
  range-coded continuation of version 13 samples mode whose frame 0 uses
  the temporal-from-foundation predictor instead of the spatial one. There
  is no v13 framing around it: a bare v13 parser never sees it. Its
  identity and integrity come from the index (length + CRC32), like a v13
  mode 2 index entry. It is decodable only through its declared reference.

### The primed frame-0 rule (normative)

The primed payload is the single semantic extension over version 13 samples
mode. Models and predictor-selection error counts are **fresh** (exactly
like a mode 2 segment's). Frame 0 is predicted temporally from `prime` —
the declared foundation frame's samples, which are never emitted or paid
for: each pixel's prediction is the foundation's sample plus the median
edge predictor over the neighbours' changes since the foundation frame.
Frames 1… continue as version 13 samples mode verbatim (range coder, fresh
models, contexts, `BIT_COST`, per-pixel predictor selection with
Eₛ/Eₜ counters from zero). Decoding needs no hidden state: the decoder
holds the foundation samples, and the temporal predictor plus fresh models
are functions of samples alone.

## Validation

A parser rejects, before any child is read:

- a bad magic or version, nonzero flags, a nonzero reserved field, a file
  shorter than the minimum framing, and an index offset outside the file;
- zero width, height, timebases, frame count, shot count or resident
  frames; geometry, frame count or file size past the decoder's limits;
  `resident_frames × frame_bytes` past the output limit;
- a shot count above the frame count, an empty child length, a shot with
  zero frames, frame counts not summing to the header's frame count, child
  lengths not summing exactly to the index offset;
- first ticks that are not the cumulative frame counts starting at zero
  (presentation order = structural order);
- a foundation shot that is not strictly earlier in the index, a foundation
  in a shot that itself has one (depth would exceed one), and a foundation
  frame outside its shot;
- a trailer tag, offset or checksum mismatch (no valid trailer = unsealed =
  rejected).

When a child is read, its index CRC32 is verified. A no-foundation child
must additionally parse as a version 13 samples file with the parent's
geometry, timebases and frame count. A primed payload is validated by its
range decoder, which must consume it exactly.

## Reconstruction

`decode_range(start, end)` over presentation ticks locates the overlapping
shot spans by the cumulative first ticks and works shot by shot in order:

- **No foundation:** the child is range-decoded like any version 13 samples
  file, starting at its own last key at or before the local range, with two
  frames resident; only ticks in the requested range reach the caller.
- **Foundation:** the foundation frame's samples are taken from the decoder's
  cache, or decoded through the foundation shot's child up to the declared
  frame (a complete v13 file, so the decode starts at its last key at or
  before that frame — the cost is bounded by its key interval). The cache
  holds at most the header's `resident_frames` foundation frames, least
  recently used first. The primed payload then decodes against those
  samples, emitting only ticks in the requested range.

## Planner and admission (reference encoder, not normative)

The planner detects shots with the probe's Tier 0 cut estimator
(consecutive-frame thumbnail MAD against a local median; see
`vvf_compiler::ssp::detect_shots` for the documented deviation from the
planner's `SamplesEncoder` suggestion, which places no keys on the gate
corpora), screens foundation candidates per shot and horizon
(≤ 4 per horizon by thumbnail distance, deduplicated, ordered by distance
then frame), and admits per shot on real bytes only: the best candidate's
primed payload must be strictly smaller than the shot's version 13 segment
(the independent child less its file framing), with ties keeping
independent. Candidates come only from earlier shots that stayed
foundation-free, so flat depth is preserved. The whole-file economic gate
is `encode_ssp_candidate`: the version 15 file is returned to the caller
only when it is strictly smaller than the best independent encoding of the
same video; otherwise the caller keeps the independent file.

Measured on the ssp-broadcast gate corpus (192 frames of 128×72, eight
shots of 24): every shot after the first admits (primed children
12,822–12,872 bytes against 29,467–29,478 standalone), and the version 15
file is 119,655 bytes against 235,776 for the shots stored independently.
The comparison the whole-file gate makes is against the single keyed v13
file of the same video (116,229 bytes there, which shares one file header
across all shots), so on that corpus the gate keeps the independent file —
the gate exists precisely to report this honestly.
