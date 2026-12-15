#!/bin/bash
# Version 17 (specs/reference-v17.md): the tiled default for samples bricks.
# 1. Encode the 128-frame 4K clip with the version 17 build (default settings,
#    same protocol as docs/evidence/weft/integration/encode.sh, whose version 13
#    file of the same clip, 57,021,128 B, is the comparison).
# 2. Brick versions of both files (vvf inspect).
# 3. Decode both files with the version 17 build (which reads both), rotated:
#    W8 = windowed, 8 workers, hashed; P8 = progressive into pacer. Gated as in
#    the WEFT measurement: no other process over 50% of a core (cap 15 min),
#    then package <= 55 C (cap 2 min).
set -u
cd /home/sal/vvf
W=/home/sal/vvf/target/weft-work
E=/home/sal/vvf/docs/evidence/samples-v17
V=/home/sal/vvf-weft-wt/vvf-v17
PACER=/home/sal/vvf/target/rt30/tools/pacer
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
busy() { top -b -n 2 -d 1 -w 512 | awk '/^top -/{n++} n==2 && $1 ~ /^[0-9]+$/ && $9+0 > 50 {print $12}' | grep -v -e '^top$' -e cosmic | head -3 | tr '\n' ,; }
cool() { local t0=$(date +%s); while [ -n "$(busy)" ] && [ $(( $(date +%s) - t0 )) -lt 900 ]; do sleep 10; done
         t0=$(date +%s); while [ "$(pkg)" -gt 55 ] && [ $(( $(date +%s) - t0 )) -lt 120 ]; do sleep 3; done; }
others() { local b; b=$(busy); echo "${b:-none}"; }
{ echo "date_utc=$(date -u +%FT%TZ)"; sha256sum $V | cut -c1-16; git -C /home/sal/vvf-weft-wt rev-parse HEAD; uptime; } > $E/host.txt
if [ ! -f $W/4k-v17.vvf ]; then
  mkdir -p $W/spill; rm -rf $W/spill/*
  cool
  echo "== encode 4k-v17 $(date +%T) load=$(cut -d' ' -f1 /proc/loadavg) others=$(others)" > $E/encode.txt
  ( ulimit -v 6291456
    { python3 -c "import struct,sys;sys.stdout.buffer.write(b'RGBV'+struct.pack('<IIIII',3840,2160,1,24,128))"
      ffmpeg -v error -nostdin -ss 10 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1; } \
    | /usr/bin/time -f '%e %U %M' -o $W/4k-v17.enc.time $V encode - -o $W/4k-v17.vvf --tiled --memory-profile consumer \
      --workers 8 --tile-edge 256 --window-frames 8 --span-frames 64 --spill-dir $W/spill --spill-quota 800000000 \
      --no-span-overlap --max-work 100000000000 --max-output-bytes 4294967296 > $W/4k-v17.enc.txt 2>&1 )
  echo "  encode wall_user_rss=$(tail -1 $W/4k-v17.enc.time) bytes=$(stat -c %s $W/4k-v17.vvf) $(grep -o 'source_sha256=[0-9a-f]\{16\}' $W/4k-v17.enc.txt) $(grep -o 'samples_version=[0-9]*' $W/4k-v17.enc.txt)" >> $E/encode.txt
  grep -h '^candidates' $W/4k-v17.enc.txt >> $E/encode.txt
  rm -rf $W/spill/*
fi
for f in 4k-today 4k-v17; do
  echo "$f bytes=$(stat -c %s $W/$f.vvf) $($V inspect $W/$f.vvf --max-output-bytes 4294967296 2>&1 | grep -o 'brick_versions=\[[0-9, ]*\]')" >> $E/bricks.txt
done
OUT=$E/decode.tsv
[ -f $OUT ] || printf 'file\tmode\trun\tstart_C\tload\tothers\twall_s\tuser_s\tmaxrss_kib\tresult\n' > $OUT
one() { # file mode run
  local f=$1 m=$2 r=$3 env=() res t=$W/.time17
  [ $m = P8 ] && env=(VVF_PROGRESSIVE=1)
  cool
  local s=$(pkg) l=$(cut -d' ' -f1 /proc/loadavg) o=$(others)
  if [ $m = P8 ]; then
    res=$(/usr/bin/env "${env[@]}" /usr/bin/time -f '%e %U %M' -o $t $V decode $W/$f.vvf -o - --workers 8 --max-output-bytes 4294967296 2>>$E/stderr.txt | $PACER)
  else
    res=sha=$(/usr/bin/time -f '%e %U %M' -o $t $V decode $W/$f.vvf -o - --workers 8 --max-output-bytes 4294967296 2>>$E/stderr.txt | sha256sum | cut -c1-16)
  fi
  read -r wall user rss < <(tail -1 $t)
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' $f $m $r $s $l $o $wall $user $rss "$res" >> $OUT
}
for m in W8 P8; do
  for r in 1 2 3; do
    if [ $((r % 2)) = 1 ]; then one 4k-today $m $r; one 4k-v17 $m $r; else one 4k-v17 $m $r; one 4k-today $m $r; fi
  done
done
echo done >> $E/encode.txt
