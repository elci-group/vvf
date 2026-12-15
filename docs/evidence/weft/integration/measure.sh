#!/bin/bash
# VVF-WEFT-001 §8: end-to-end measurement of WEFT frame carry as the default
# path for every programme brick. Three decoders, rotated order, one binary pair:
#   per-pixel  = after binary with VVF_NO_CARRY=1 (VVF before WEFT)
#   before     = HEAD 840e67e (carry for whole-brick requests; progressive
#                bricks re-start carry every 4 frames)
#   after      = HEAD + the integration (carry streamed over every programme brick
#                in serial, parallel, progressive and spill paths)
# Modes: W8 = windowed decode, 8 workers, output hashed; W1 = serial (pinned to a
# P-core thread); P8 = progressive (the playback path), 8 workers, into pacer.
# Gate before each run: package <= 55 C (cap 120 s). Load and temperature logged.
set -u
cd /home/sal/vvf
W=/home/sal/vvf/target/weft-work
E=/home/sal/vvf/docs/evidence/weft/integration
BEFORE=/home/sal/vvf-weft-wt/vvf-before
AFTER=/home/sal/vvf-weft-wt/vvf-after
PACER=/home/sal/vvf/target/rt30/tools/pacer
OUT=$E/decode.tsv
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
# Other sessions (a Codex AFRO benchmark, builds) share the machine: before each run, wait
# (cap 15 min) until no other process uses > 50% of a core, then for package <= 55 C (cap 2 min).
busy() { top -b -n 2 -d 1 -w 512 | awk '/^top -/{n++} n==2 && $1 ~ /^[0-9]+$/ && $9+0 > 50 {print $12}' | grep -v -e '^top$' -e cosmic | head -3 | tr '\n' ,; }
cool() { local t0=$(date +%s); while [ -n "$(busy)" ] && [ $(( $(date +%s) - t0 )) -lt 900 ]; do sleep 10; done
         t0=$(date +%s); while [ "$(pkg)" -gt 55 ] && [ $(( $(date +%s) - t0 )) -lt 120 ]; do sleep 3; done; }
others() { local b; b=$(busy); echo "${b:-none}"; }
{ echo "date_utc=$(date -u +%FT%TZ)"; sha256sum $BEFORE $AFTER | cut -c1-16; git -C /home/sal/vvf-weft-wt rev-parse HEAD; git -C /home/sal/vvf-weft-wt diff --stat; uptime; } > $E/host.txt
[ -f $OUT ] || printf 'file\tmode\tdecoder\trun\tstart_C\tload\tothers\twall_s\tuser_s\tmaxrss_kib\tresult\n' > $OUT
one() { # file mode decoder run
  local f=$1 m=$2 d=$3 r=$4 bin env=() pin=() w=8 res t=$W/.time
  case $d in per-pixel) bin=$AFTER; env=(VVF_NO_CARRY=1);; before) bin=$BEFORE;; after) bin=$AFTER;; esac
  case $m in W1) w=1; pin=(taskset -c 2);; P8) env+=(VVF_PROGRESSIVE=1);; esac
  cool
  local s=$(pkg) l=$(cut -d' ' -f1 /proc/loadavg) o=$(others)
  if [ $m = P8 ]; then
    res=$(/usr/bin/env "${env[@]}" /usr/bin/time -f '%e %U %M' -o $t "${pin[@]}" $bin decode $W/$f.vvf -o - --workers $w --max-output-bytes 4294967296 2>>$E/stderr.txt | $PACER)
  else
    res=sha=$(/usr/bin/env "${env[@]}" /usr/bin/time -f '%e %U %M' -o $t "${pin[@]}" $bin decode $W/$f.vvf -o - --workers $w --max-output-bytes 4294967296 2>>$E/stderr.txt | sha256sum | cut -c1-16)
  fi
  read -r wall user rss < <(tail -1 $t)
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' $f $m $d $r $s $l $o $wall $user $rss "$res" >> $OUT
}
rotate() { # file mode runs
  local order=(per-pixel before after)
  for r in $(seq 1 $3); do
    for k in 0 1 2; do one $1 $2 ${order[$(( (k + r) % 3 ))]} $r; done
    echo "$1 $2 run $r $(date +%T) $(uptime)" >> $E/load.txt
  done
}
# Programme-brick paths and progressive output hash, one run per decoder (profiled).
paths() { # file
  for d in per-pixel before after; do
    local bin=$AFTER env=(VVF_PROGRESSIVE=1 VVF_DECODE_PROFILE=1)
    [ $d = before ] && bin=$BEFORE
    [ $d = per-pixel ] && env+=(VVF_NO_CARRY=1)
    sha=$(/usr/bin/env "${env[@]}" $bin decode $W/$1.vvf -o - --workers 8 --max-output-bytes 4294967296 2>$W/prof.txt | sha256sum | cut -c1-16)
    echo "$1 P8 $d sha=$sha $(grep -h 'programme_bricks' $W/prof.txt || echo 'programme_bricks (not reported by this binary)')" >> $E/paths.txt
  done
}
for f in ${FILES:-4k-today 4k30-today}; do paths $f; done
rotate 4k-today W8 3
rotate 4k-today P8 3
rotate 4k-today W1 3
rotate 4k30-today W8 2
rotate 4k30-today P8 2
echo done >> $E/load.txt
