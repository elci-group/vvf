# Downscale research frames, first 15 seconds

Source window: the first 15 seconds of the 1080p picture, streamed to RGB and area-pooled. The small frames were not encoded, not muxed, and not given an audio track. 360 frames at the decoder's picture rate.

Gates, fixed before the run: temporal-activity Spearman ≥ 0.90, scale-free flatness Spearman ≥ 0.80, left-neighbor Spearman ≥ 0.80, left-neighbor level at least half of 1080p, active-picture fraction within 0.02, and cut precision/recall ≥ 0.85 when 1080p has at least 3 cuts. Cut rule is the existing thumbnail estimator applied to full-frame RGB mean absolute difference (at least 12 levels and at least 3× the local median, 3 frames apart). A match is ±1 frame.

Flat means a cell's widest channel range is ≤ 8. The scale-free grid is 16×9. The 64×64 figure uses only whole tiles, so it is an encoder-block signal and is not required to match across sizes.

| Rung | Activity ρ | Flat ρ | Spatial ρ | Contrast kept | High-frequency error | Active | Cuts | Research picture |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 1080p 1920x1080 | 1.000 | 1.000 | 1.000 | 1.00 | 0.00 | 0.816 | 0 (F1 1.00) | reference |
| 720p 1280x720 | 1.000 | 1.000 | 0.993 | 1.30 | 1.47 | 0.816 | 0 (F1 1.00) | usable |
| 480p 854x480 | 1.000 | 1.000 | 0.985 | 1.77 | 1.97 | 0.817 | 0 (F1 1.00) | usable |
| 240p 426x240 | 0.999 | 0.999 | 0.958 | 2.93 | 3.41 | 0.816 | 0 (F1 1.00) | usable |

Activity ρ is Spearman against the 1080p per-frame series. High-frequency error is the mean absolute difference between each full-frame sample and the pooled sample that covers it, in 8-bit levels.

## Levels an encoder can read

These are properties of the sample grid. They do not name what is in the picture.

| Rung | Motion p10 | Motion p50 | Motion p90 | Holds | Flat cells | Flat 64px tiles | Left-neighbor | Clipped samples |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1080p | 15.44 | 37.00 | 57.32 | 3.1% | 23.1% | 26.8% | 1.93 | 27.00% |
| 720p | 15.44 | 36.96 | 57.08 | 3.1% | 23.1% | 22.5% | 2.51 | 26.65% |
| 480p | 15.44 | 36.98 | 56.85 | 3.1% | 23.2% | 18.2% | 3.42 | 26.46% |
| 240p | 15.44 | 36.94 | 56.04 | 3.1% | 23.3% | 6.2% | 5.67 | 26.14% |

Motion is the mean absolute channel difference from the previous frame. A hold is a frame under 1 level of that difference. Clipped samples sit on 0 or 255 after the decoder's RGB conversion.

Cut frames (1080p index): none.

Fewer than 3 cuts at 1080p, so cut agreement is reported and is not a pass/fail gate on this window.

Per-frame series: `series.csv`. Machine-readable summary: `telemetry.json`.

## Reading

The first 2.1 seconds are a partial, heavily clipped picture: frame 0 has 86% of its samples on 0 or 255, and only 27% of the frame is above a near-black row/column test. Frames 51 through 61 are exact repeats (motion 0) at every size. `cropdetect` on the same 15 seconds settles on the full 1920×1080 frame, so the 81.6% average active area is that opening, not a permanent black bar.

After frame 62 the picture is moving the whole time. The quietest tenth of frame steps is already 15.4 levels, the median step is 37, and the largest step (frame 113, 84 levels) is 2.3× the median. The cut rule needs a step of at least 12 and at least 3× its neighbours, so it correctly fires nowhere. Every rung agrees. This window does not contain a hard cut, so it cannot show whether a real cut would survive the pool.

Motion, the 11-frame freeze, the 16×9 flat-cell fraction, clipping, and active area keep the same shape at 720p, 480p, and 240p. Those are the general signals. Their levels barely move: median motion stays within 0.1 level, and the scale-free flat fraction stays within 0.2 percentage points.

Two numbers in the table above are easy to misread.

Left-neighbor difference rises from 1.93 at 1080p to 5.67 at 240p, so "contrast kept" prints 2.93. That is the pixel pitch getting longer: a 240p neighbour is about 4.5 source pixels away, so a slow ramp becomes a bigger step. It is not recovered detail.

The high-frequency error is the real loss. A 720p sample disagrees with the 1080p samples it covers by 1.47 levels on average, 480p by 1.97, 240p by 3.41. This opening is already soft (adjacent 1080p samples differ by about 2 levels), so the pool is throwing away a small remainder.

Absolute 64×64 flatness does not travel. Over the whole window it falls from 26.8% of tiles at 1080p to 6.2% at 240p, and the per-frame series correlation falls to 0.65. After the opening the gap is wider: 17.1% versus 0.9%. A 64-pixel tile covers about 3% of the 1080p width and about 15% of the 240p width. Skip or constant-tile rates have to be counted at the encoder's own tile size. The 240p sheet will not supply them.

720p and 480p are usable research pictures for the signals that stayed put. 240p is usable for those same time series and is not usable as a 64×64 tile census. None of the three was encoded.
