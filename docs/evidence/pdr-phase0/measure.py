# Decode FILE with vvf to stdout; report seconds to frame 1 and 16, total, peak RSS, sha256.
# Usage: measure.py VVF FILE WORKERS [ENV=VAL ...]
import hashlib, os, resource, subprocess, sys, time
vvf, f, workers = sys.argv[1], sys.argv[2], sys.argv[3]
env = dict(os.environ)
for kv in sys.argv[4:]:
    k, v = kv.split("=", 1); env[k] = v
t = time.perf_counter()
p = subprocess.Popen([vvf, "decode", f, "-o", "-", "--workers", workers, "--max-output-bytes", "4294967296"],
                     stdout=subprocess.PIPE, env=env)
h = hashlib.sha256()
head = p.stdout.read(24); h.update(head)
w, hh = int.from_bytes(head[4:8], "little"), int.from_bytes(head[8:12], "little")
frame = w * hh * 3
marks, got, frames = {}, 0, 0
arrivals = []
while True:
    b = p.stdout.read(1 << 22)
    if not b: break
    h.update(b); got += len(b)
    while got >= (frames + 1) * frame:
        frames += 1
        now = time.perf_counter() - t
        arrivals.append(now)
        if frames in (1, 16): marks[frames] = now
total = time.perf_counter() - t
p.wait()
# Smallest start delay B with every frame i arriving by B + i/fps (fps from the RGBV timebase).
num, den = int.from_bytes(head[12:16], "little"), int.from_bytes(head[16:20], "little")
period = num / den
buffer30 = max(a - i / 30.0 for i, a in enumerate(arrivals)) if arrivals else -1
bufnat = max(a - i * period for i, a in enumerate(arrivals)) if arrivals else -1
rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss // 1024
print(f"first={marks.get(1,-1):.2f} f16={marks.get(16,-1):.2f} total={total:.2f} buffer30={buffer30:.2f} buffer_native={bufnat:.2f} frames={frames} rss_mib={rss} rc={p.returncode} sha={h.hexdigest()[:16]}")
