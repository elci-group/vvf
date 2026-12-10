# WEFT source language (experimental)

WEFT is a text syntax for a small reconstruction plan. The standalone frontend compiles UTF-8 source into a validated plan and can print it canonically. It does not encode video, execute the plan against image data, or define a VVF wire format.

## Minimal source

```text
weft 1
canvas 4 2
fill 0 0 4 2 #203040
emit 0
```

The first two statements select WEFT version 1 and declare the canvas width and height. Rectangle origins use zero-based pixel coordinates measured from the upper left. Width and height must be positive and the rectangle must stay inside the canvas.

## Statements

Each statement occupies one line. Blank lines and `//` comments are ignored. `#RRGGBB` is a six-digit RGB hexadecimal colour, not a comment.

```text
weft 1
canvas WIDTH HEIGHT
fill X Y WIDTH HEIGHT #RRGGBB
copy_rect prev SOURCE_X SOURCE_Y WIDTH HEIGHT DEST_X DEST_Y
apply_residual X Y WIDTH HEIGHT ID
emit 0
release ID
```

`copy_rect prev` reads the previous frame supplied by the host. `apply_residual` adds RGB channel deltas from a host-supplied resource identified by an integer. A released resource cannot be used or released again. `release` is a lifetime fence, not a request to free caller-owned memory. A plan must contain exactly one `emit 0`, and only resource releases may follow it.

## Compile and inspect

Save the example as `scene.weft`, then run from the workspace:

```sh
cargo run --locked -p vvf-cli --bin weft -- check scene.weft
cargo run --locked -p vvf-cli --bin weft -- dump scene.weft
```

`check` succeeds only when source parsing and plan validation succeed. `dump` emits a canonical form without comments or noncanonical whitespace. Syntax errors identify the source line and byte column. Validation checks bounds and caps the plan's total pixel work; it does not load frame or residual data. The frontend also limits source size, line length, and instruction count.

WEFT v1 is experimental. Its syntax and Rust API may evolve, and a valid source file is not a VVF bitstream. The Rust builder provides a typed frontend to the same plan.
