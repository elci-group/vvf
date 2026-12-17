#!/usr/bin/env bash
# bench.sh BINARY [FRAMES]: serial decode on P-core 2; prints instructions and
# cycles per pixel and the decoded RGB hash for both KOTA files.
B=$1; N=${2:-16}
T=/home/sal/vvf/target/rt30/tools/pcount
for f in /home/sal/vvf/test-assets/compare-k611gsX3-Bs/encoded.vvf /home/sal/Videos/VVF/k611gsX3-Bs/KOTA-Oregon-fast.vvf; do
  out=$( { taskset -c 2 $T $B decode $f -o - --workers 1 --end $N --max-output-bytes 4294967296 --max-work 100000000000 2>/tmp/claude-1000/s/730371746415/scratchpad/fast/err | sha256sum; } 2>&1 )
  line=$(grep pcount /tmp/claude-1000/s/730371746415/scratchpad/fast/err)
  python3 - "$f" "$N" "$line" "$out" <<'PY'
import sys,re
f,n,line,out=sys.argv[1:]
d=dict(re.findall(r'(\w+)=([\d.]+)',line)); px=1920*1080*int(n)
print(f"{f.split('/')[-1]:24s} instr/px {int(d['instructions'])/px:7.1f}  cycles/px {int(d['cycles'])/px:6.1f}  hash {out.split()[0][:16]}")
PY
done
