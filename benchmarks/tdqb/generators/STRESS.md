# Stress generators

`src/generate.rs` builds deterministic RGB8 clips. No file in this directory is a media asset.

| Pattern | What it stresses |
| --- | --- |
| `noise` | High entropy. Same integer mixer as `vvf_verify::synthetic("noise")`. |
| `alternating` | Adjacent samples at 0 and 255. |
| `ramp` | Per-frame integer slope, plus a spatial gradient. |
| `cut` | One temporal discontinuity at the midpoint. |
| `freeze` | Every frame equal to the first noise frame. |
| `flash` | Alternating frames, one of them saturated white. |
| `moving` | One bright pixel translates along the first row. |
| `saturation` | Per-channel 0 and 255 blocks. |
| `odd-noise` | The noise pattern at 15×9, so width and height are odd. |

Alpha is not generated. `vvf-core` documents alpha as outside the RGB8 field.

The default compiler leaves piecewise search off (`CompileOptions::piecewise`). Piecewise gates are still checked by constructing them and calling `Gate::sample`. A generated clip does not promise that the planner emits a piecewise gate.

Rounding ties are checked on `interpolate_rgb` and `ModulationCurve::sample`, not by hoping a ramp hits a half-step.
