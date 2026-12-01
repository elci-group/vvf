"""Sequential ordinary/Mesut interview sweep with retained phase and hash evidence."""
import hashlib, json, os, re, struct, subprocess, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WORK = Path('/dev/shm/vvf-mesut-sweep')
REPORT = ROOT / 'docs/evidence/mesut-sweep.json'

def bank(path):
    subprocess.run(['bank', str(path), '-p'], check=True)
    return path

def digest(path):
    h = hashlib.sha256()
    with path.open('rb') as f:
        for block in iter(lambda: f.read(1048576), b''):
            h.update(block)
    return h.hexdigest()

def save():
    REPORT.write_text(json.dumps(report, indent=2) + '\n')

source = ROOT / 'experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4'
rgbv = WORK / 'source.rgbv'
report = dict(status='running', frames=1440, dimensions=[240,135], fps=24,
              start_seconds=10, source_sha256=digest(source), runs=[],
              settings=['--no-motion','--no-gain-curves','--no-entropy-coding',
                        '--max-work','1000000000000000','--max-output-bytes','1073741824'],
              timing_scope='Timing mode uses materialized sequence decoding for both builds. Verification includes its internal parse. Candidate selection includes native container serialization; entropy candidates disabled to match prior run.',
              environment={'VVF_MESUT_MEMORY_BYTES':'2147483648','VVF_MESUT_RESIDENT_FRAMES':'8'})
started=time.monotonic()
if not rgbv.exists() or rgbv.read_bytes()[:4] != b'RGBV':
    with bank(rgbv).open('wb') as f:
        f.write(b'RGBV'+struct.pack('<5I',240,135,1,24,1440))
        f.flush()
        cmd=['ffmpeg','-hide_banner','-loglevel','error','-nostdin','-threads','1','-filter_threads','1','-ss','10','-i',str(source),'-frames:v','1440','-vf','scale=240:135:flags=area','-f','rawvideo','-pix_fmt','rgb24','pipe:1']
        subprocess.run(cmd, stdout=f, check=True)
assert rgbv.stat().st_size == 139968024
report['extraction_seconds']=time.monotonic()-started
report['source_rgbv_sha256']=digest(rgbv)
save()
for label,workers in [('ordinary',None),('mesut1',1),('mesut2',2),('mesut4',4),('mesut8',8)]:
    env=os.environ.copy()
    env.update(report['environment']);env['VVF_PHASE_TIMING']='1'
    if workers: env['VVF_MESUT_THREADS']=str(workers)
    binary=Path('/tmp/vvf-sweep-mesut' if workers else '/tmp/vvf-sweep-ordinary')
    run=dict(label=label, workers=workers, binary_sha256=digest(binary), operations=[])
    report['runs'].append(run);save()
    encoded=WORK/(label+'.vvf'); decoded=WORK/(label+'.rgbv')
    for operation,cmd,path in [('encode',[str(binary),'encode',str(rgbv),'-o',str(encoded)]+report['settings'],encoded),('decode',[str(binary),'decode',str(encoded),'-o',str(decoded),'--max-work','1000000000000000','--max-output-bytes','1073741824'],decoded)]:
        timing=bank(WORK/(label+'-'+operation+'.time'))
        log=bank(WORK/(label+'-'+operation+'.log'))
        started=time.monotonic()
        with log.open('w') as f:
            proc=subprocess.run(['/usr/bin/time','-f','%M','-o',str(timing)]+cmd,env=env,stdout=f,stderr=subprocess.STDOUT)
        text=log.read_text()
        item=dict(operation=operation,command=cmd,exit_code=proc.returncode,wall_seconds=time.monotonic()-started,phases={k:float(v) for k,v in re.findall(r'phase=(\w+) seconds=([\d.]+)',text)},log=text)
        try:item['peak_rss_kib']=int(timing.read_text().strip().splitlines()[-1])
        except ValueError: pass
        if path.exists():item.update(bytes=path.stat().st_size,sha256=digest(path))
        run['operations'].append(item);save()
        print(label,operation,item['exit_code'],item['wall_seconds'],flush=True)
        if proc.returncode:break
    if decoded.exists():run['exact_source_match']=digest(decoded)==report['source_rgbv_sha256'];save()
report['status']='complete'
save()
