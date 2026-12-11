# VVF-AHD-001 Phase 0 evidence (2026-12-10)

Analysis: [VVF-AHD-001](../../directives/VVF-AHD-001.md).

| File | What |
| --- | --- |
| `gpu-scaling.txt` | `ahd_probe` on the iGPU: 135–2160 streams × workgroup 1/8/32, exact against the Rust reference |
| `cpu-capacity.txt` | The same chain on the CPU (`--cpu-only`): pinned P-core, pinned E-core, 8 and 12 processes |
| `contention.sh`, `contention.txt` | Paired 30 s 4K decodes: alone, + probe at 135 streams, + probe at 1080 streams; GPU pixels and battery power per run |
| `contention-run1-gpu-idle.txt` | First attempt. A probe-log flush bug made the probe finish *before* each GPU-labelled decode. Kept because it shows the after-effect: decodes right after 60 s of GPU load were 3.6–8.4% slower |
| `freq.sh`, `freq.txt` | Core and GPU clocks during decode, alone and with 135 streams |
| `power-samples.txt` | 2 Hz battery power and GPU clock samples for `contention.txt` (epoch seconds, µW, MHz) |

Probe: `cargo run --release -p vvf-accelerators --features gpu --example ahd_probe -- --streams 135 [--workgroup W] [--frames F] [--seconds S --log FILE] [--cpu | --cpu-only]`.
