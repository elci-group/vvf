# TDQB-1 resolution matrix

The fixed-resolution rows below are the directive's corpus. They are not a run.
`generate::fixed_resolution_channel_samples` checks the integer total.

| Resolution | Clips | Frames | RGB8 channel samples |
| --- | ---: | ---: | ---: |
| 64 × 64 | 100 | 1,024 | 1,258,291,200 |
| 240 × 135 | 50 | 1,440 | 6,998,400,000 |
| 640 × 480 | 30 | 600 | 16,588,800,000 |
| 1280 × 720 | 20 | 360 | 19,906,560,000 |
| 1920 × 1080 | 20 | 360 | 44,789,760,000 |
| 1440 × 1920 | 10 | 374 | 31,021,056,000 |
| 3840 × 2160 | 10 | 360 | 89,579,520,000 |
| **Fixed-resolution total** |  |  | **210,142,387,200** |

That is more than 195 billion channel samples. Irregular dimensions (100 clips × 128 frames) and long-duration stress (5 clips × 10,000 frames) are specified without a single resolution, so they are not in the total.

The harness executes nine synthetic clips, 16×12 or 15×9, eight frames each. See `executed_subset` in `src/generate.rs` and `results/tdqb-1-bounded.json`. Real camera footage, animation, screen recordings and gaming footage are not in this run. The portrait file measured on 2026-12-02 remains a separate workflow record in `artifacts/iphone-video-encode-20261202/`.
