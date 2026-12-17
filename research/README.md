# Research tracks

Longer investigations that sit beside the [directives](../docs/directives/README.md). None of them changes the normative decoders or the archival formats; each records its own status at the top.

| Track | Question | Where it stands |
| --- | --- | --- |
| [Same-time decoder controls](../docs/evidence/decode-controls/same-time-v1/README.md) | Which decode-time variables reduce work, retained memory or source reads without holding earlier frames? | 117 measured rows on three canonical frame requests: viewport and spatial coverage reduce source work/reads; output resolution, RGB precision and chroma sampling reduce retained buffers but require exact upstream decode. New controls remain research prototypes. |
| [Kev planning](kev-planning/README.md) (formerly [JEV-PLAN-001](jev-planning/JEV-PLAN-001-discovery.md)) | Can a small advisory model predict the encoder's planning choices, so that work can be skipped safely? | Kev-0.5B was not admitted: it was wrong too often, slow, and used more than 512 MiB. No safe pruning rule was found. What came out of it is `--footprint-quota`, which stops losing candidates early (see the [reference](../docs/cli-reference.md#tiled-encoding-version-12)). |
| [VVFA streaming](vvfa-streaming/README.md) (VVFA-RD-001, AUD-003 to AUD-006) | Can a `.vvfa` lossless audio file also serve a cheaper, approximate stream for low bandwidth? | VVFA-RD-001 stages R0–R3 are measured and R4–R8 not started. AUD-004 to AUD-006 found no material advantage for the methods tested, and AUD-004 delivery is frozen. The lossless format and its archival files are unchanged. VVF never produces lossy audio: the VVFA-D code builds only with the research feature `lossy-audio-research`. |
| [VVFD-001](vvfd/VVFD-001.md) | What does a cooperative, latency-qualified decoder need? | Step 01 (2026-12-03): on the serial tiled decoder, no window met the 33.4 ms frame budget. Real-time 4K playback has since been reached by other means ([VVF-RT30-001](../docs/directives/VVF-RT30-001.md), [VVF-ELIM-001](../docs/directives/VVF-ELIM-001.md)); steps 02–07 are specified but not started. |

Some benchmark harnesses live under [`benchmarks/`](../benchmarks/), for example the decode qualification run in [TDQB-1](../benchmarks/tdqb/TDQB-1-REPORT.md). Reproducible experiments on real clips live under [`experiments/`](../experiments/).
