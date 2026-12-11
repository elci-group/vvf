# Exact global RGB gain experiment

> **In short:** This tries describing a whole-clip change in brightness or colour as one multiplier per channel, applied over the detail of frame zero. It is kept only if the whole file gets smaller and still decodes exactly. On by default; `--no-gain-curves` turns it off. Regional gain is not implemented.

This adds a bounded multiplicative model to the previous additive and fitted
curve candidates. A source-frame-zero detail field is retained while one
global Q8 RGB gain curve changes its appearance. Coefficient 256 means unity;
the permitted range is zero through fourfold gain. Values describe supplied
RGB code channels and do not claim to recover physical illumination.

The decoder applies gain, then existing additive offsets, checks the final
RGB range, and composites motion overlays. Gain is evaluated once at the
requested timestamp, including for cropped regions. An explicit additive
correction may rescue an intermediate multiplied value above 255. Clipping
before adding that correction would be incorrect and is tested.

The compiler infers exact coefficient intervals from all source pixels,
starting from frame-zero detail. It retains its previous additive/fitted
result before considering this optional representation. A global gain is
selected only on a strict complete-file size reduction and exact decoded
source equality. Unsupported changes and exhausted work/allocation budgets
keep the existing result. There are no regional gain masks or automatic
joint gain-and-offset fits in this iteration.

`--no-gain-curves` disables the independent experiment. The previous
`--no-curve-fitting` and `--max-break-diff-depth` controls remain independent.
The [v5 specification](../specs/reference-v5.md) defines coefficients,
rounding, composition order, wrapper nesting, validation and limits.

## Constructed-source measurements

| Source | Previous best bytes | Gain-enabled bytes |
| --- | ---: | ---: |
| exposure | 22308 | 3472 |
| colour-gain | 22308 | 3472 |

Both sequences are 16x12 RGB8, 32-frame fixtures with a unity first frame.
The exposure source shares an irregular scalar gain across channels;
colour-gain uses independent RGB gains. Spatial detail varies across pixels,
so the resulting changes are not uniform additive offsets. These deliberately
constructed relationships demonstrate the mechanism, not expected savings
on general video, perceptual equivalence or an advantage over AV1/HEVC.

The maintained harness preserves configurations A through H with gain
disabled; I enables it over the current best additive/fitted pipeline.
Thirteen fixtures are reconstructed exactly, encoded repeatedly for byte
determinism, and measured as complete containers. Timings are exploratory
single-run observations; concurrent verification can affect them and no
latency or energy superiority is inferred.

[Integration tests](evidence/gain-tests.txt) cover direct seeks, gain plus
additive/motion ordering, intermediate range rescue, malformed nesting and
resource failures, incompatible local changes and zero-base channels.
[Full ablation](evidence/gain-ablation.json) retains commands and binary
hashes. [Deliver checks](evidence/gain-deliver.json) and the required
[uni snapshot](evidence/gain-uni.json) remain separate acceptance evidence.
