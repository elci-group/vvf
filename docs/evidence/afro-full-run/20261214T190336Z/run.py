#!/usr/bin/env python3
"""Full native decode with live backend indicators and bounded RGBV hashing."""
import argparse, datetime, hashlib, html, json, os, platform, shutil, signal, struct, subprocess, threading, time
from pathlib import Path


def digest(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for block in iter(lambda: f.read(1 << 20), b''): h.update(block)
    return h.hexdigest()


def atomic(path, content):
    temporary = path.with_name(path.name + '.tmp')
    temporary.write_text(content)
    temporary.replace(path)


def decoder_pid(root, executable):
    pending = [root]
    for _ in range(8):
        if not pending: break
        pid = pending.pop(0)
        try:
            command = Path(f'/proc/{pid}/cmdline').read_bytes().split(b'\0')[0].decode()
            if command == executable: return pid
            pending.extend(map(int, Path(f'/proc/{pid}/task/{pid}/children').read_text().split()))
        except (OSError, ValueError): pass
    return None


def probe(pid):
    try:
        fields = Path(f'/proc/{pid}/stat').read_text().rpartition(')')[2].split()
        values = dict(line.split(':', 1) for line in Path(f'/proc/{pid}/status').read_text().splitlines() if ':' in line)
        drm = []
        for fd in Path(f'/proc/{pid}/fd').iterdir():
            try:
                target = os.readlink(fd)
                if target.startswith('/dev/dri/'): drm.append(target)
            except OSError: pass
        return {'ticks': int(fields[11]) + int(fields[12]), 'rss_kib': int(values.get('VmRSS', '0 kB').split()[0]),
                'threads': int(fields[17]), 'gpu_device_fds': sorted(set(drm))}
    except (OSError, ValueError, IndexError): return None


def dashboard(out, state, samples, source):
    current = {**state, 'sample': samples[-1] if samples else None}
    atomic(out / 'progress.json', json.dumps(current, indent=2) + '\n')
    elapsed = max(state['elapsed_s'], .001)
    fps = state['frames'] / elapsed
    sample = samples[-1] if samples else {}
    points = samples[-1200:]
    ceiling = max([24.0] + [p['rolling_fps'] for p in points])
    coords = ' '.join(f'{20+i*860/max(len(points)-1,1):.1f},{150-130*p["rolling_fps"]/ceiling:.1f}' for i,p in enumerate(points))
    refresh = '<meta http-equiv="refresh" content="2">' if state['status'] == 'running' else ''
    page = f'''<!doctype html><html><head><meta charset="utf-8">{refresh}<title>AFRO full run</title>
<style>body{{background:#101722;color:#e8eef5;font:17px system-ui;max-width:1000px;margin:40px auto;padding:20px}}.badge{{display:inline-block;padding:12px 20px;margin-right:12px;border-radius:8px;background:#263446}}.cpu{{background:#13583e}}.cards{{display:flex;gap:35px;margin:30px 0}}strong{{font-size:32px}}progress{{width:100%;height:24px}}small{{color:#a8b6c9}}svg{{width:100%;background:#182334;border-radius:10px}}</style></head>
<body><h1>Full-length AFRO decode</h1><p>{html.escape(source)} · {state['total_frames']} frames · 4K</p>
<div class="badge cpu">CPU · SELECTED</div><div class="badge">GPU · NOT SELECTED</div><div class="badge">GBR · NOT INTEGRATED</div>
<div class="cards"><div><strong>{state['frames']}/{state['total_frames']}</strong><br>complete frames received</div><div><strong>{fps:.2f}</strong><br>average decode FPS</div><div><strong>{sample.get('rss_kib',0)/1024:.1f} MiB</strong><br>decoder RSS</div></div>
<progress value="{state['frames']}" max="{state['total_frames']}"></progress>
<p>{html.escape(state['status'])} · elapsed {elapsed:.1f}s · CPU {sample.get('cpu_percent',0):.0f}% (100% = one core) · last 5s {sample.get('rolling_fps',0):.2f} fps</p>
<svg viewBox="0 0 900 180"><polyline fill="none" stroke="#5dd9b0" stroke-width="2" points="{coords}"/><text x="20" y="173" fill="#a8b6c9">Rolling decode FPS — {ceiling:.1f} fps at top of scale</text></svg>
<p><small>Current native tiled backend is CPU-only. Indicators describe decoder selection, not whole-machine GPU use. No GBR request or private-media transmission occurs. RGBV is streamed into SHA-256, never stored.</small></p></body></html>'''
    atomic(out / 'progress.html', page)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('input', type=Path)
    p.add_argument('--binary', type=Path, default=Path('target/release/vvf'))
    p.add_argument('--out', type=Path, required=True)
    p.add_argument('--expected-sha256', required=True)
    p.add_argument('--timeout', type=int, default=10800)
    a = p.parse_args()
    a.out.mkdir(parents=True, exist_ok=False)
    with a.input.open('rb') as f: header = f.read(40)
    magic, version, width, height, num, den, frames, tw, th, window = struct.unpack('<4sH2x8I', header)
    if version != 12 or min(width,height,num,den,frames) <= 0: raise ValueError('requires native tiled v12 input')
    frozen = (a.out / 'vvf').resolve()
    shutil.copy2(a.binary, frozen)
    shutil.copy2(__file__, a.out / 'run.py')
    expected_header = b'RGBV' + struct.pack('<5I',width,height,num,den,frames)
    frame_bytes = width*height*3
    env = {k:v for k,v in os.environ.items() if not k.startswith('VVF_')}
    command = ['timeout','--kill-after=5',str(a.timeout),'/usr/bin/time','-f','%e %U %S %M','-o',str(a.out/'time.txt'),str(frozen),'decode',str(a.input.resolve()),'-o','-']
    metadata = {'utc':datetime.datetime.now(datetime.timezone.utc).isoformat(),'input':str(a.input.resolve()),'input_sha256':digest(a.input),
        'binary_sha256':digest(frozen),'harness_sha256':digest(__file__),'platform':platform.platform(),'cpu_count':os.cpu_count(),
        'command':command,'settings':'Native CLI defaults; no AFRO, range, worker, memory or backend overrides; experimental VVF_* environment cleared.',
        'geometry':{'width':width,'height':height,'num':num,'den':den,'frames':frames,'window_frames':window},
        'engines':{'cpu':'selected: native tiled decoder','gpu':'not selected: native tiled path is CPU-only','gbr':'not integrated; no hosted calls'},
        'expected_rgbv_sha256':a.expected_sha256,'scope':'Full-file RGBV decode plus sink acceptance; SHA-256 consumer can apply backpressure; not presentation FPS. Shared host, warm file after input hashing.'}
    atomic(a.out/'metadata.json',json.dumps(metadata,indent=2)+'\n')
    state={'status':'running','frames':0,'total_frames':frames,'bytes':0,'elapsed_s':0}
    samples=[]; stop=threading.Event(); started=time.monotonic(); ticks=os.sysconf('SC_CLK_TCK')
    with (a.out/'decoder.stderr').open('wb') as errors, (a.out/'samples.jsonl').open('w') as trace:
        child=subprocess.Popen(command,stdout=subprocess.PIPE,stderr=errors,env=env,start_new_session=True)
        def monitor():
            previous=None; last_log=-10
            while not stop.is_set():
                now=time.monotonic(); state['elapsed_s']=now-started
                pid=decoder_pid(child.pid,str(frozen)); data=probe(pid) if pid else None
                if data:
                    cpu=0 if previous is None else max(0,100*(data['ticks']-previous[1])/ticks/max(now-previous[0],.001))
                    previous=(now,data['ticks'])
                    history=[s for s in samples if s['elapsed_s'] >= state['elapsed_s']-5]
                    base=history[0] if history else {'elapsed_s':0,'frames':0}
                    sample={**data,'elapsed_s':state['elapsed_s'],'frames':state['frames'],'cpu_percent':cpu,
                        'rolling_fps':(state['frames']-base['frames'])/max(state['elapsed_s']-base['elapsed_s'],.001),'load1':os.getloadavg()[0]}
                    samples.append(sample); trace.write(json.dumps(sample)+'\n'); trace.flush()
                dashboard(a.out,state,samples,a.input.name)
                if state['elapsed_s']-last_log >=10:
                    s=samples[-1] if samples else {}
                    print(f"CPU SELECTED {s.get('cpu_percent',0):.0f}% | GPU OFF | GBR NOT INTEGRATED | {state['frames']}/{frames} frames | {state['frames']/max(state['elapsed_s'],.001):.2f} fps | RSS {s.get('rss_kib',0)/1024:.1f} MiB",flush=True)
                    last_log=state['elapsed_s']
                stop.wait(.5)
        thread=threading.Thread(target=monitor); thread.start()
        h=hashlib.sha256(); output_header=bytearray(); first_frame=None; arrivals=[]
        try:
            with child.stdout:
                for block in iter(lambda: child.stdout.read(1<<20),b''):
                    if len(output_header)<24: output_header.extend(block[:24-len(output_header)])
                    h.update(block); state['bytes']+=len(block)
                    received=max(0,(state['bytes']-24)//frame_bytes)
                    if received>state['frames']:
                        t=time.monotonic()-started
                        if first_frame is None: first_frame=t
                        for tick in range(state['frames'],received): arrivals.append({'frame':tick,'arrival_s':t})
                        state['frames']=received
            status=child.wait()
        except BaseException:
            try: os.killpg(child.pid,signal.SIGKILL)
            except ProcessLookupError: pass
            child.wait(); state['status']='interrupted'; raise
        finally:
            stop.set(); thread.join(); state['elapsed_s']=time.monotonic()-started
            if state['status']=='interrupted': dashboard(a.out,state,samples,a.input.name)
    wall,user,system,rss=(a.out/'time.txt').read_text().strip().split()[-4:]
    valid=(status==0 and bytes(output_header)==expected_header and state['bytes']==24+frames*frame_bytes and h.hexdigest()==a.expected_sha256)
    state['status']='complete — exact output verified' if valid else 'FAILED — see decoder.stderr'
    result={**metadata,**state,'exit_code':status,'wall_s':float(wall),'user_s':float(user),'system_s':float(system),'max_rss_kib':int(rss),
        'decode_fps':frames/float(wall) if float(wall)>0 else None,'first_frame_s':first_frame,'rgbv_sha256':h.hexdigest(),'verified_exact':valid,
        'observed_gpu_device_fds':sorted({fd for s in samples for fd in s['gpu_device_fds']})}
    atomic(a.out/'result.json',json.dumps(result,indent=2)+'\n'); atomic(a.out/'arrivals.json',json.dumps(arrivals)+'\n')
    dashboard(a.out,state,samples,a.input.name)
    print(json.dumps(result,indent=2),flush=True)
    if not valid: raise SystemExit(1)

if __name__=='__main__': main()
