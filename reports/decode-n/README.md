# VVF decoder N visual report

The companion [same-time resource-control report](controls.html) explores
viewport, spatial coverage and output formats. Generate its local page and
assets with `python3 tools/decode_controls_web.py` after the measured probe
and comparison-figure scripts have completed. It uses this same Rust server.

**Canonical identity correction:** the initial labels used requested output
slots as if they identified the source pictures. They do not: suffix-hold-v1
can put an unchanged earlier canonical frame into a later output slot. This
is temporal staleness, not same-timestamp spatially lossy reconstruction.
The report now labels both identities and their age. All 54 comparisons have
been independently verified against exact canonical frame pixels; none is a
spatially degraded version of the canonical frame it actually uses.

Actual decoder PNG exports for integer dN=1 through 7, with exact dN=0 and
dN=8 as boundary references. Includes all three measured clips, side-by-side
and wipe comparison, enlarged native crops, amplified absolute differences,
and a seven-level contact sheet. All runtime files are local and dependency
free. No report files are added to the automatically published `site/` tree.

The selected point is the highest-MSE **measured tile-frame**, not an
exhaustive worst-frame search. Its containing whole frame is exported by the
actual decoder; the selected crop's SSE and maximum error must exactly match
the original diagnostics. Whole-frame metrics are computed separately.
The two 4K clips overlap and are not independent sources.

Build and serve from the repository root:

```sh
rustc --edition 2021 -O reports/decode-n/server/main.rs -o target/decode-n-report-server
target/decode-n-report-server reports/decode-n 8769
# http://127.0.0.1:8769/
```

The standard-library Rust server binds only to loopback. Change the final
port argument if needed. The page also opens directly as `index.html`; its
data is loaded by a local script rather than cross-origin JSON fetches.

Rebuild screenshots and provenance after building `target/release/vvf`:

```sh
uv run --with pillow --with numpy python tools/decode_n_web_report.py
```

The report uses `suffix-hold-v1` and the preserved measurements in
`docs/evidence/decode-n/integer-1-7-v1/`. Screenshot generation does not modify
the video inputs. The only amplified image is the labelled difference view;
all reference and decoder PNGs preserve the original RGB8 pixels.

`evidence/exports.json` records decoder commands and both native RGB and PNG
hashes. `evidence/report-data.json` contains selections and metrics. The
frontend can share its current selection through the URL fragment.

Before regenerating, build the provenance probe:

```sh
cargo build --release --locked --offline -p vvf-container --example decode_n_frame_map
```

Screenshot generation now invokes the canonical provenance check automatically.
To audit existing PNGs without regenerating them:

```sh
uv run --with pillow python tools/decode_n_report_provenance.py
```

The probe reads the actual key indexes with the container library and applies
the same retention rule as the decoder. Each identified canonical image is
then independently decoded exactly and compared byte for byte. Results are
in `evidence/frame-provenance.json`. For example, output slot 121 at dN=7
uses canonical source frame 120; fixed-slot dN=1 through 6 still use 121.

Verification completed:

- 49 native full-frame PNGs and 54 comparison cases; every selected crop's
  SSE and maximum error agree with the preserved measurement diagnostics.
- All 54 clip/mode/N browser states checked, including exact baselines,
  gallery selection, keyboard control, wipe, tile markers and fragment reload.
- No JavaScript errors or failed HTTP responses; no horizontal overflow at
  1440, 768, 390 or 320 pixels. Server, assets and evidence files served over
  HTTP; path traversal is refused. Browser results are in
  `evidence/browser-checks.json`, with desktop/mobile screenshots beside it.
- Rust server formatting, JavaScript syntax and Python compilation checks pass.
  The required whole-repository `uni --fail-under 80` remains below threshold
  at a provisional 67/100. Existing repository-wide findings and analysis
  coverage limitations remain; see `evidence/analysis-summary.json` and
  `evidence/uni.log`. This report is not a production qualification.

Repeat the browser checks against the running server:

```sh
uv run --with playwright python tools/check_decode_n_report.py
```
