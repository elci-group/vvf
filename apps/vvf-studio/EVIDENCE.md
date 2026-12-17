# P0 checkpoint evidence — 17 December 2026

## Qualified narrow reference paths

- Commit 9e8a8b2e444778bd0cb0e0de618e278223ef85e6: local Python 3.12 suite 18 tests, 17 pass, 1 skipped (real VVF binary unavailable locally).
- [Studio-specific GitHub Actions run 49942712332](https://github.com/elci-group/vvf/actions/runs/49942712332) at that exact commit: success. Python reference tests pass, real Rust release VVF CLI builds with locked dependencies, required test invocation with VVF_STUDIO_TEST_VVF passes.
- Native test fixture: 3x2 RGB8, 8 deterministic original frames, trim source [2,7), five output frames. Encode real VVF with tiled/consumer settings and default exactness, verify conformance, verify source, decode dN=0, compare RGBV header and SHA-256, import back and compare full bytes with independent oracle. This is a small exact cross-tool integration test, not a 4K or competitive benchmark.
- Local TLS fixture: actual HTTPS GET and PUT on authorized explicitly permitted loopback with ephemeral self-signed IP-SAN CA; reject unapproved private and mixed DNS results, redirects, oversize source, incorrect hash; verify receipt only reports HTTP acknowledgement, not remote checksum.
- Additional stress: 10,000 trims, 10,000 undo, 10,000 redo restored initial/final reference graphs exactly, 5.045 s in local environment on a one-clip tiny synthetic fixture. Not a comprehensive mixed-operation performance qualification.
- Repository-wide gate [baseline run 49942605735](https://github.com/elci-group/vvf/actions/runs/49942605735) (d095f318faa3349b8795ede06c6662a48622f226) fails Ubuntu offline Clippy; Windows job canceled.
- Repository-wide gate [branch run 49942712281](https://github.com/elci-group/vvf/actions/runs/49942712281) (9e8a8b2e444778bd0cb0e0de618e278223ef85e6) likewise fails Ubuntu offline Clippy; Windows job canceled. Workspace debug/release tests did not execute in those jobs. Root cause not established; no claim that this pre-existing blocker has been repaired.

## Important limits

R1 UHD target is blocked here: a 3840x2160 RGB8 frame is 24,883,200 bytes and the current 2 GiB RGBV asset/render cap only accommodates 86 such frames. A 720-frame reference clip requires streaming/range-native source access and expanded bounded output/spool policy. Do not raise the cap and count it as a memory win. The reference graph renderer streams data, but the native import currently normalizes the whole asset to a private RGBV spool and seeks hash entire assets; optimize under verified identity and budget contracts before real-time claims. No codec core changes, no Goya parser/surface/host qualification, no conventional-format import and no 4K/lossless size/latency/power/whole-process working-set results. Existing 100-feature registry records eight partial statuses, 92 proposed, zero completed; P0 is still incomplete.
