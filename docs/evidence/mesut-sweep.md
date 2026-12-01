# Mesut interview worker sweep

One sequential trial per configuration on the shared Intel Core 5 120U host. Source extraction was performed once from t=10 s through t=70 s at 240×135, 24 fps, 1,440 frames. Both release binaries were built from the same working tree. Mesut memory allowance was 2 GiB and resident-frame allowance was eight.

Motion, gain curves and entropy-candidate selection were disabled to match the preceding hardware benchmark. Candidate selection below measures native container selection/serialization. Verification includes internal parse and exact frame comparison. Decode timing mode materializes sequences in both builds so reconstruction, serialization and writing have distinct timings. These timings describe that mode.

| Build | Encode s | Plan s | Selection s | Verify s | Encode write s | Decode s | Parse s | Reconstruct s | RGBV serialize s | Decode write s | Encode RSS KiB | Decode RSS KiB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| ordinary | 141.882 | 127.504 | 0.846 | 12.278 | 0.023 | 11.751 | 0.585 | 10.965 | 0.074 | 0.037 | 387104 | 480068 |
| mesut1 | 192.834 | 179.736 | 0.936 | 10.910 | 0.025 | 10.079 | 0.496 | 9.269 | 0.076 | 0.060 | 388408 | 481540 |
| mesut2 | 320.981 | 308.594 | 1.344 | 9.622 | 0.020 | 7.374 | 0.590 | 6.412 | 0.117 | 0.054 | 389988 | 481676 |
| mesut4 | 351.743 | 336.010 | 3.839 | 10.049 | 0.031 | 4.153 | 0.600 | 2.964 | 0.119 | 0.216 | 388840 | 481612 |
| mesut8 | 397.160 | 389.801 | 1.318 | 4.704 | 0.015 | 2.931 | 0.688 | 1.922 | 0.085 | 0.042 | 391536 | 481948 |

All encoded files are 59,232,879 bytes with SHA-256 `cd27fb8eb9852af702b5ff91c94bf3ad22a0a48edcfcab47a5c694e9da784c6d`. All decoded RGBV files exactly match the fresh source, SHA-256 `ba00ed8e1eda7e6a5b6d96a9fa8cc18d22def28c213cfa7b88c4c3e3d0652e63`.

Eight-worker decode is 4.01× faster than ordinary. Eight-worker encode is 2.80× slower. Planning accounts for almost all encoder regression. Shared atomic work accounting, per-pixel jobs and repeated planner scratch allocation are profiling targets. This sweep does not isolate their individual costs. Single runs and shared-host conditions limit precision.

Run `python3 tools/mesut_sweep.py` after placing ordinary and Mesut release binaries at the paths used by the harness. Use a fresh scratch area for reruns because codec outputs use exclusive creation. Complete commands, phase times, RSS and hashes are retained in [mesut-sweep.json](mesut-sweep.json).

The targeted release CLI contract tests passed. Repository health remains 73/100 against an 80-point requirement. Poka reports an unknown traci tool.
