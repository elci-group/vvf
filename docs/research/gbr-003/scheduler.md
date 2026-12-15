# GBR-003 reverse scheduling, 14 December 2026

Experimental profile only. This is the local §12 state machine in `scheduler::Obligation`. No request was issued. No clock was read. No model was called. Paid inference stays suspended. Phase D stays blocked. `verification::verify` was not called. `Task::pixels` is unchanged. Nothing here admits decoder output. Gate G7 stays open.

## What the machine does

An obligation starts unassigned and open. `consider` moves it to speculative only when providers are enabled and `Estimate::may_submit` is true. Otherwise it returns `Issue::Withheld` and leaves the state unassigned. The return is `Ok`, so a disabled provider is not an error for a caller to propagate into decode. The decoder does not call this function.

The in-flight labels are received, validating, executing, and verified, in that order. Each step checks the previous label. `mark_verified` records that the caller already verified. `mark_admitted` is the only step that clears `is_open`. Reject, supersede, and expire leave the obligation open. Expire is also legal before issue. A terminal label accepts no further step.

`Estimate::may_submit` is the same predicate as before. A true result still grants no scheduling credit, no completion credit, and no playback-buffer credit.

## What is unwired

Playback position, the native frontier, memory, CPU and GPU contention, seeking, and stop are not fields. A caller can fold a measured quantile into the existing estimate. This machine does not measure one. The concurrency ladder stays behind the paid suspension. G7 stays open.

Phase D stays blocked. Nothing in this note authorises an external model call.
