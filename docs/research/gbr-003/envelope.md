# GBR-003 resource-envelope compliance, 14 December 2026

Experimental profile only. This account uses the caps in `vvf-gbr` and the measurements already filed for Phase A, Phase B, Phase C, the native UHD comparison, and the temporal benchmark. No new timing was taken. No model was called. Paid inference stays suspended. Phase D stays blocked. `Task::pixels` is unchanged. Nothing here admits output. Gates G1 and G8 stay open. Gate G3 stays open. Suspension condition 4 stays open. The inference ceiling stays absent.

A mebibyte in this account is 1,048,576 bytes. An RGB8 pixel is 3 bytes.

## What §14 asks to count

Requests, documents, parsed programmes, execution and verification buffers, dependency state, speculative output, provider and network overhead, and frame integration. Execution RSS is one line in that list. The proposed experimental budgets, carried forward from §14, are 64 MiB restricted, 128 MiB standard, 256 MiB extended, and 512 MiB research-only. Production admission stays at `Task::pixels`.

## Caps the code enforces

### Production admission

`Task::pixels` refuses a side above 1024, a frame count above 16, or a pixel count above 1,048,576. The largest admitted RGB buffer is one 1024² frame, 3,145,728 bytes (3 MiB). A 256² task of 16 frames is also 1,048,576 pixels, 3 MiB if that span is materialised. `parse_candidate` refuses a document above 1,048,576 bytes. `run_r1` refuses a programme above 65,536 instructions.

### Experimental profile

`experimental::admit` allows a frame up to 7680×4320 and 33,177,600 pixels. The output-byte cap is 512 MiB. For RGB8 the pixel cap binds first: a full 7680×4320 frame is 99,532,800 bytes (94.921875 MiB), inside the 512 MiB cap. `execute_programme` then calls `run_r1`, so the 65,536-instruction cap still applies. The 7680×4320 shape is admissible. That shape was not executed.

### IR2

`MAX_FRAMES` is 64. The product `n * frames` must be at most 33,177,600, and the RGB bytes of that product must be at most 512 MiB. `1024² × 32` is 33,554,432 pixels and is rejected with `VVF resource limit: GBR IR2 pixels`. `1024² × 16` is 16,777,216 pixels and is allowed. `MAX_OPS` is 4,096, including a nested body. `MAX_PATCH` is 4,096. A subprogram whose own body contains a subprogram is rejected, so dependency depth is one level. The store cap is `2 * n * frames` pixel visits. The machine retains one frame: `n` RGB pixels and `n` written flags. `temporal_copy` charges `n` visits and allocates no second frame. A paint plus `F - 1` temporal copies therefore charges `F * n` visits, half of the cap. `temporal_shift` charges `n` visits for each later frame. It allocates one scratch of frame 0 and drops that scratch when the op returns.

`discover_frames` still accepts one or two frames. `parse_candidate` rejects an IR2 document, so the 1 MiB response ceiling does not apply to these programmes. IR2 has no separate document-byte ceiling. The bounds on an IR2 document are the operation count, the patch count, and the frame count.

### Native decode limits on the interview file

The serial interview decode used `Limits::default`: a side of 4096, 16,777,216 pixels, 256 MiB of file bytes, and 256 MiB of output bytes. The sealed file is 57,021,128 bytes (54.380 MiB). One UHD RGB frame is 24,883,200 bytes (23.73046875 MiB). Those declared caps held. They bound the file and the declared output. They are not a resident-set kill.

## Budget arithmetic

| Frame | Pixels | One RGB buffer | IR2 retained (pixels + flags) |
| --- | ---: | ---: | ---: |
| 256² | 65,536 | 0.1875 MiB | 0.25 MiB |
| 1024² | 1,048,576 | 3 MiB | 4 MiB |
| 2048² | 4,194,304 | 12 MiB | 16 MiB |
| UHD 3840×2160 | 8,294,400 | 23.73046875 MiB | 31.640625 MiB |
| 4096² | 16,777,216 | 48 MiB | 64 MiB |
| 7680×4320 | 33,177,600 | 94.921875 MiB | 126.5625 MiB |

The 4096² IR2 pair is 67,108,864 bytes, equal to the restricted budget, before the programme, the ready list, or a verification copy. One 4096² RGB buffer is 48 MiB and leaves 16 MiB. Two 4096² RGB buffers are 96 MiB: inside the 128 MiB standard budget, and outside the restricted budget. One 7680×4320 RGB buffer is outside the restricted budget and inside the standard budget. The retained IR2 pair for that frame is 126.5625 MiB, which leaves 1.4375 MiB inside the standard budget.

The row-band variant keeps a 256-row band beside the full buffer. At 4096² that band is 3 MiB, so the two buffers are 51 MiB, still inside 64 MiB and still without a verification copy.

A canonical verification buffer beside the execution buffer was measured at 64² and 256² in Phase B. It was not run at 2048², 4096², or UHD. The sizes above are arithmetic. They are not a new timing.

## Measured resident peaks

These marks are the ones already recorded. This account did not re-run the probes. Phase A, Phase B, and Phase C did not record `VmHWM`.

| Process | Resident high-water | Against the proposed budgets |
| --- | ---: | --- |
| Temporal ladder, whole process | 9,512 KiB (9.289 MiB) | Inside 64 MiB |
| Serial UHD interview probe | 423,396 KiB (413.473 MiB) | 161,252 KiB above the 256 MiB extended budget. 100,892 KiB inside the 512 MiB research-only budget |
| Earlier 10-iteration probe, 4096², cumulative in one process | 63.5 MiB, as recorded in the directive reconciliation | Inside 64 MiB, with a thin remainder |

The temporal mark covers the whole ladder, including the 1024² × 16 span. Raw RGB of that span is 50,331,648 bytes. The process stayed at 9,512 KiB because the machine retains one frame and the harness keeps one reusable copy. Sixty-four frames of 256² raw RGB are 12,582,912 bytes. The 64-frame constant document is 2,639 bytes.

A motion-linked copy, measured after this account, keeps the one-frame store and holds one extra RGB frame while the op runs. That probe's high-water mark was 12,692 KiB (12.395 MiB), inside the 64 MiB restricted budget. Thermal zone 0 on that run moved from 67.0 °C to 72.0 °C. See the temporal shift report.

The native mark is the whole probe: thirty serial decodes of tick 0, thirty serial decodes of frames 0..8, and one discovery pass. Eight UHD frames of raw RGB are 199,065,600 bytes (189.84375 MiB). The resident peak is larger than that raw span. This account does not split the peak into file mapping, brick state, and pixel buffers. The peak is the compliance figure. The serial comparison that filed suspension condition 2 sits above the extended budget and inside the research-only budget. Before that run the host already had 2.8 GiB of swap in use, as recorded in the native UHD report. The 423,396 KiB figure is resident peak on that host.

Thermal zone 0 was observed and was not a kill. Phase A ended at 70.0 °C. Phase B ended at 76.0 °C. Phase C moved from 70.0 °C to 74.0 °C. The native UHD probe moved from 64.0 °C to 82.0 °C. The temporal probe stayed at 64.0 °C.

## Category account

**Requests.** No live reconstruction request was issued. Tick 0 of the interview file remains specified and unissued. The production response ceiling is 1,048,576 bytes. The largest filed R1 document is the 4096² periodic programme, 219,271 bytes, inside that ceiling. IR2 documents in the temporal file run from 118 bytes to 2,721 bytes.

**Documents.** Measured programme JSON is the document cost on the synthetic side. The sealed interview file is a container of 57,021,128 bytes, inside the `Limits::default` file-byte cap. It is a native container, and it is not a GBR candidate.

**Parsed programmes.** Filed R1 instruction counts are 1,536 at 1024², 2,816 at 2048², 5,120 at 4096², and 3,184 at UHD. Each sits inside 65,536. IR2 operation counts for the persistent programmes are the frame count, or one more when the spatial tile is two operations. The parsed instruction has no byte ceiling beyond the instruction count and, on the production path, the response bytes.

**Execution and verification buffers.** R1 execution allocates one RGB buffer of `n` pixels. IR2 allocates that buffer plus one flag byte per pixel, and charges visits up to `2 * n * frames`. V2 verification also builds a canonical oracle of one gate per pixel. That oracle was not executed above 256². Two full 4096² RGB buffers are 96 MiB.

**Dependency state.** IR2 dependency depth is one subprogram level. The production sandbox holds no provider dependency. Native decode does not call the experimental profile. `verification::verify` does not call it.

**Speculative output.** No generative candidate was retained. `execute` collects every emitted frame into one vector. `execute_progressive` offers the retained frame and leaves further retention to the caller. The temporal harness kept one reusable frame. The native probe's retained working set is the 413.473 MiB resident peak.

**Provider and network overhead.** This category has no sample. The inference ceiling is absent. Request bytes, token counts, and provider energy are unrecorded.

**Frame integration.** On a persistent background, frame 0 is offered before the later copies. Playback integration of a GBR result into the decoder is unmeasured. That measurement is D14.

## What the §14 list still leaves open

§14 names programme bytes, instruction count, expanded operations, pixels, allocation, dependency depth, execution time, concurrent runs, and retained output.

Enforced today: production response bytes, the instruction cap on `run_r1`, the IR2 operation count, production and experimental pixel caps, the IR2 frame count, the IR2 visit cap, the experimental output-byte cap, and a one-level subprogram depth.

A wall-clock kill is absent. A concurrent-run cap is absent. An RSS kill is absent. A thermal kill is absent. A provider-overhead sample is absent. Allocation is bounded by the pixel check and the output-byte check before the buffer is built. There is no separate allocator quota. On the progressive path, retained output after the callback is the caller's choice. The collecting `execute` keeps the span.

G1 asks for safe execution of the expanded dimensions. The experimental profile can admit those dimensions. It will not stop a run for a deadline, a resident-set budget, or a temperature. 7680×4320 was not executed. G1 stays open.

G8 asks for memory, security, and thermal envelopes. The memory figures above are an account. The native serial probe exceeded the extended budget on resident peak. The candidate parser still enforces the 1 MiB ceiling and `deny_unknown_fields` on the production path. IR2 stands outside that parser. Thermal readings were recorded and were not enforced. G8 stays open.

Phase D stays blocked. Nothing in this account authorises an external model call.
