"""Run after run.py: isolate frame-count and AV1 lookahead memory effects."""
import json
import run as experiment

e = experiment
e.REPORT = json.loads((e.ROOT/'report.json').read_text())
e.REPORT['status'] = 'running_followup'
e.REPORT['followup'] = []
e.save()
raw=e.WORK/'t0010-2frames.rgb'
rgbv=e.WORK/'t0010-2frames.rgbv'
e.run('t0010-2frames-extract',e.FF+['-ss','10','-i',e.SOURCE,'-frames:v','2','-f','rawvideo','-pix_fmt','rgb24','-threads','1',raw])
assert raw.stat().st_size==e.W*e.H*3*2
e.raw_to_rgbv(raw,rgbv,2)
common=[e.VVF,'benchmark',rgbv,'--max-work','100000000000','--max-output-bytes','1073741824']
result=e.run('t0010-2frames-vvf-minimal',common+['--no-motion','--no-curve-fitting','--no-gain-curves','--no-shared-functions','--no-subspacing','--no-dcss','--no-null-classing'])
e.REPORT['followup'].append({'frames':2,'source_rgb_sha256':e.digest(raw),'source_rgb_bytes':raw.stat().st_size,'dimensions':[e.W,e.H],'vvf':result})
e.save()
rgbv.unlink(missing_ok=True)
raw.unlink(missing_ok=True)
for start in [10,527,1030]:
    tag=f't{start:04d}-8frames-lowdelay'
    raw=e.WORK/(tag+'.rgb')
    extract=e.run(tag+'-extract',e.FF+['-ss',str(start),'-i',e.SOURCE,'-frames:v','8','-f','rawvideo','-pix_fmt','rgb24','-threads','1',raw])
    if extract['exit_code']:
        continue
    # Disable lookahead to avoid retaining dozens of full 4K frames.
    reference=e.baseline(tag,raw,'av1')
    e.REPORT['followup'].append({'start_seconds':start,'frames':8,'source_rgb_sha256':e.digest(raw),'baseline':reference})
    raw.unlink(missing_ok=True)
    e.save()
e.REPORT['status']='completed_excerpt_experiments_full_video_blocked'
e.save()
