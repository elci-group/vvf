# Platform matrix

Qualification is implementation-specific. This run is one host.

| Axis | This run | Not run |
| --- | --- | --- |
| Instruction set | The machine's default x86-64 compile | A second architecture, including ARM64 |
| Operating system | Linux | Windows, macOS |
| Threads | Scalar `decode_sequence` | Mesut worker counts, shuffled schedules |
| SIMD / GPU | Features off | `acceleration`, `gpu` |
| Build | Debug tests and one release binary | A second optimiser or a cross compile |
| Access | Full decode and one split range in the unit test | Interrupted decode with spill, constrained RSS, seek across a sealed portrait file |

A later GPU kernel does not inherit this run. The manifest records `execution_backend: cpu-scalar` and `qualification_status: pending`.
