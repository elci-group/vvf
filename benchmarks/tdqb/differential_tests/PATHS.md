# Differential paths

`tests/contracts.rs` (`block_headers_gate_cursor_and_partial_ranges_match`) compiles one 4×2×4 ramp with the default scalar decoder and checks:

- block headers on and off
- gate cursor on and off
- a split range against one full decode
- two sequential decodes, by canonical RGBV SHA-256

That is one implementation, one thread, one operating system, debug and the release binary's decode of the smoke clips. It does not compare x86-64 with ARM64, Linux with Windows or macOS, scalar with SIMD, or CPU with a GPU kernel.

`decode_sequence_to_sink` exists only behind the `mesut` feature. This crate does not enable it, so the attested digest is computed after `decode_sequence` has already stored the frames. That is a second walk of the output buffer, not a hash fused into the sample kernel.
