# RSS of the decoder against frames published, sampled each ~2 s.
import os, subprocess, sys, time, threading
vvf, f = sys.argv[1], sys.argv[2]
env = dict(os.environ, VVF_PROGRESSIVE="1")
p = subprocess.Popen([vvf, "decode", f, "-o", "-", "--workers", "8", "--max-output-bytes", "4294967296"],
                     stdout=subprocess.PIPE, env=env)
head = p.stdout.read(24)
frame = int.from_bytes(head[4:8], "little") * int.from_bytes(head[8:12], "little") * 3
state = {"got": 0}
def sample():
    t0 = time.perf_counter()
    while p.poll() is None:
        try:
            rss = [l for l in open(f"/proc/{p.pid}/status") if l.startswith(("VmRSS", "Threads"))]
        except OSError:
            break
        print(f"t={time.perf_counter()-t0:6.1f} frames={state['got']//frame:4d} " + " ".join(x.split()[0] + x.split()[1] for x in rss), flush=True)
        time.sleep(2)
threading.Thread(target=sample, daemon=True).start()
while True:
    b = p.stdout.read(1 << 22)
    if not b: break
    state["got"] += len(b)
p.wait()
