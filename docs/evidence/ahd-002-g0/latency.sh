#!/bin/bash
# VVF-AHD-002 G0b: nanoseconds per dependent memory step on the iGPU, by memory kind and
# working set, one lane and 505 lanes. The brick decoder needs one such step per coder bit.
cd /home/sal/vvf
X=target/ahd/release/examples/gpu_latency
echo "== env $(date -Is) ac=$(cat /sys/class/power_supply/AC0/online) gpu_max_MHz=$(cat /sys/class/drm/card1/gt_max_freq_mhz)"
for kind in ro rw rmw; do for w in 256 4096 65536 1048576; do $X --kind $kind --words $w --lanes 1 --steps 200000; done; done
for w in 256 4096; do $X --kind wg --words $w --lanes 1 --steps 1000000; $X --kind private --words $w --lanes 1 --steps 1000000; done
# Many lanes: does latency hide (time per step per lane flat) or queue?
for kind in rmw wg private; do for n in 8 128 505; do $X --kind $kind --words 4096 --lanes $n --steps 100000; done; done
echo "EXIT $(date -Is)"
