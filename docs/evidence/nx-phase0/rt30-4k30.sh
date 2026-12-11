#!/bin/bash
# RT30 4K30 acceptance run (requested from the NX session, 2026-12-10): re-encode the 30 s clip with the
# RT30 research settings, then exactness and 3 back-to-back pacer runs at thermal steady state.
cd /home/sal/vvf
B=/home/sal/vvf/target/release/vvf; R=/home/sal/vvf/target/rt30; F=$R/full/4k30-g.vvf
pkg() { for z in /sys/class/thermal/thermal_zone*; do [ "$(cat $z/type)" = x86_pkg_temp ] && echo $(( $(cat $z/temp) / 1000 )); done; }
echo "== encode $(date +%T) pkg=$(pkg)C load=$(cut -d' ' -f1 /proc/loadavg) free=$(df -h / | awk 'NR==2{print $4}')"
CLIPS=4k30 $R/full/enc.sh $B g --cut-rule none --golomb
tail -3 $R/full/4k30-g.enc.log | cut -c1-300
while pgrep -x weft >/dev/null; do sleep 10; done
echo "== exactness $(date +%T) pkg=$(pkg)C"
/usr/bin/time -o $R/full/t.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $B decode $F -o - --workers 8 --max-output-bytes 4294967296 2>/dev/null | sha256sum | cut -c1-16 > $R/full/h.txt
echo "out=$(cat $R/full/h.txt) (source 60e02026d96e893e) wall=$(cut -d' ' -f1 $R/full/t.txt) user=$(cut -d' ' -f2 $R/full/t.txt) rss_mib=$(( $(cut -d' ' -f3 $R/full/t.txt) / 1024 ))"
echo "== 4K30 pacer runs, back to back, progressive, 8 workers $(date +%T)"
for run in 1 2 3; do
  s=$(pkg); l=$(cut -d' ' -f1 /proc/loadavg); w=$(pgrep -x weft >/dev/null && echo yes || echo no)
  p=$( /usr/bin/time -o $R/full/t.txt -f "%e %U %M" /usr/bin/env VVF_PROGRESSIVE=1 $B decode $F -o - --workers 8 --max-output-bytes 4294967296 2>/dev/null | $R/tools/pacer )
  echo "run$run start_C=$s end_C=$(pkg) load=$l weft=$w wall=$(cut -d' ' -f1 $R/full/t.txt) user=$(cut -d' ' -f2 $R/full/t.txt) rss_mib=$(( $(cut -d' ' -f3 $R/full/t.txt) / 1024 )) | $p"
done
echo "== done $(date +%T)"
