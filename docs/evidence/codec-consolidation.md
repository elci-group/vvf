# Codec consolidation, 2026-12-17

Baseline 466ffda includes the spatial sidecars and pending codec work.
Emulsify compared snapshots of Cargo.toml, crates and apps/vvf-cli. Its
nearest-neighbour order was Studio (0.94), WEFT (0.78), footprint quotas
(0.83), then parallel decode (0.99). These scores describe adjacent
compatibility. Hybreed flagged structural conflicts and requested review
on all four full branch comparisons. We selected individual changes.

- Port the range scheduler from Studio d2952b8. Clip before subdividing
  so an unaligned request for eight frames in one brick window needs two
  four-frame batches instead of three partial or full batches. Leave the
  editor and its commands on Studio.
- Keep the direct Rust decoder. WEFT 304a0cf reports no playback win
  over that control in docs/weft-qualification.md on its branch.
- Retain main's existing footprint quotas and parallel tiled workers.
  The projected quota on 77c4663 trades file size for speed. Preserve
  default compression and main's newer memory controls over ae9ba5e.
- Use the same contiguous RGB24 slices as tiled output for hashing and
  streaming. Read resident RGBV directly into its final frame storage.

## Local release comparison

Build both revisions with cargo build --release --locked --offline -p vvf-cli.
Use the local 1920×1080 interview file (2784 frames, 256×256 tiles, 64-frame
windows). Decode with --start 257 --end 265 --window-frames 4 --no-afro.
For the separate encode test crop those eight frames to 320×180 at (800,450),
preserve the timebase and use --profile lossless. Decode the resulting file
with default options. Compare both encoded files, both range outputs and
each reconstructed crop against its source byte for byte.

Median process wall time in milliseconds over eight runs per binary,
alternating which binary ran first. All byte comparisons passed.

| Operation | Baseline | Integrated |
| --- | ---: | ---: |
| Lossless crop encode | 915.3 | 889.1 |
| Crop decode | 79.2 | 74.4 |
| Full-resolution range decode | 652.2 | 514.1 |

An earlier four-run trial during other build activity had slower crop
medians for the candidate (1267 vs 925 ms encode, 79 vs 73 ms decode).
The range gain held in both trials. Small crop differences are sensitive
to host load. These measurements do not establish a universal winner.
