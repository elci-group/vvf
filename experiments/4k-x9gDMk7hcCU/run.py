#!/usr/bin/env python3
"""Bounded, recorded native-4K VVF experiments. No resolution reduction."""
import hashlib
import json
import os
import platform
import resource
import shutil
import signal
import struct
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
REPO = ROOT.parents[1]
SOURCE = ROOT / 'source/youtube-4k-av1.mp4'
WORK = Path('/dev/shm/vvf-4k-x9gDMk7hcCU')
VVF = REPO / 'bin/vvf'
FF = ['ffmpeg', '-hide_banner', '-loglevel', 'error', '-nostdin', '-threads', '1', '-filter_threads', '1']
W, H, FPS, COUNT = 3840, 2160, 24, 8
REPORT = {'status': 'running', 'scope': 'Native 4K excerpt experiments plus full-source feasibility audit; not a completed full-video transcode', 'results': [], 'commands': []}

def bank(path):
    subprocess.run(['bank', str(path), '-p'], check=True, capture_output=True)
    return path

def save():
    (ROOT / 'report.json').write_text(json.dumps(REPORT, indent=2) + '\n')

def digest(path, skip=0):
    h = hashlib.sha256()
    with path.open('rb') as f:
        f.seek(skip)
        while block := f.read(1024*1024):
            h.update(block)
    return h.hexdigest()

def limits():
    os.setsid()
    resource.setrlimit(resource.RLIMIT_AS, (3*1024**3, 3*1024**3))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    os.nice(10)

def run(name, command, timeout=180):
    logfile = bank(ROOT / ('logs/' + name + '.log'))
    rssfile = bank(ROOT / ('logs/' + name + '.time'))
    started = time.monotonic()
    reason = None
    observed_peak = 0
    with logfile.open('wb') as log:
        p = subprocess.Popen(['/usr/bin/time', '-f', '%M', '-o', str(rssfile), *map(str, command)], stdout=log, stderr=subprocess.STDOUT, preexec_fn=limits)
        while p.poll() is None:
            if time.monotonic()-started > timeout:
                reason = 'timeout'
            # Limit only this experiment's process group, never other applications.
            total_rss = 0
            for stat in Path('/proc').glob('[0-9]*/stat'):
                try:
                    fields = stat.read_text().rsplit(')', 1)[1].split()
                    if int(fields[2]) == p.pid:
                        total_rss += int(fields[21])*os.sysconf('SC_PAGE_SIZE')
                except (OSError, ValueError, IndexError):
                    pass
            if total_rss > 1900*1024**2:
                reason = 'experiment process group exceeded 1900 MiB RSS guard'
            observed_peak = max(observed_peak, total_rss)
            if reason:
                os.killpg(p.pid, signal.SIGTERM)
                try:
                    p.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    os.killpg(p.pid, signal.SIGKILL)
                break
            time.sleep(0.25)
        p.wait()
    lines = rssfile.read_text().splitlines()
    peak = next((int(line) for line in reversed(lines) if line.isdigit()), None)
    result = {'name': name, 'command': list(map(str,command)), 'exit_code': p.returncode, 'elapsed_seconds': time.monotonic()-started, 'peak_rss_kib': peak, 'sampled_process_group_peak_rss_kib': observed_peak // 1024, 'stop_reason': reason, 'log': str(logfile.relative_to(ROOT)), 'output': logfile.read_text(errors='replace')[-20000:]}
    REPORT['commands'].append(result)
    save()
    print(name, 'exit=', p.returncode, 'seconds=', round(result['elapsed_seconds'],2), 'rss_kib=', peak, reason or '', flush=True)
    return result

def raw_to_rgbv(raw, rgbv, count):
    bank(rgbv)
    with rgbv.open('wb') as f, raw.open('rb') as inp:
        f.write(b'RGBV' + struct.pack('<5I', W,H,1,FPS,count))
        shutil.copyfileobj(inp,f)

def baseline(tag, raw, codec):
    encoded = WORK / (tag+'.'+codec+'.mkv')
    decoded = WORK / (tag+'.'+codec+'.rgb')
    args = ['-c:v','ffv1','-level','3','-coder','1','-context','1','-g','1','-pix_fmt','bgr0'] if codec == 'ffv1' else ['-c:v','libaom-av1','-crf','0','-b:v','0','-cpu-used','8','-lag-in-frames','0','-row-mt','0','-pix_fmt','gbrp','-colorspace','rgb']
    enc = run(tag+'-'+codec+'-encode', FF + ['-f','rawvideo','-pixel_format','rgb24','-video_size',f'{W}x{H}','-framerate',str(FPS),'-i',raw,*args,'-threads','1',encoded], 180)
    result = {'codec':codec,'encode':enc,'lossless_rgb_verified':False}
    if enc['exit_code'] == 0:
        result.update(bytes=encoded.stat().st_size, sha256=digest(encoded))
        dec = run(tag+'-'+codec+'-decode', FF + ['-i',encoded,'-f','rawvideo','-pix_fmt','rgb24','-threads','1',decoded],180)
        result['decode'] = dec
        if dec['exit_code'] == 0:
            result['decoded_sha256'] = digest(decoded)
            result['lossless_rgb_verified'] = decoded.stat().st_size==raw.stat().st_size and digest(decoded)==digest(raw)
        if codec=='av1':
            # Small playable conventional reference retained, with full provenance.
            destination = bank(ROOT / ('results/'+tag+'.av1-lossless.mkv'))
            shutil.copyfile(encoded,destination)
        encoded.unlink(missing_ok=True)
    decoded.unlink(missing_ok=True)
    return result

def main():
    REPORT['started_utc'] = time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime())
    REPORT['platform'] = platform.platform()
    REPORT['source_url'] = 'https://www.youtube.com/watch?v=x9gDMk7hcCU'
    REPORT['vvf_sha256'] = digest(VVF)
    REPORT['git_head'] = subprocess.check_output(['git','rev-parse','HEAD'],cwd=REPO,text=True).strip()
    REPORT['working_tree'] = subprocess.check_output(['git','status','--short'],cwd=REPO,text=True)
    REPORT['ffmpeg_version'] = subprocess.check_output(['ffmpeg','-version'],text=True)
    REPORT['source_sha256'] = digest(SOURCE)
    REPORT['source_file_bytes'] = SOURCE.stat().st_size
    probe = json.loads(subprocess.check_output(['ffprobe','-v','error','-show_streams','-show_format','-of','json',SOURCE],text=True))
    REPORT['probe'] = probe
    (ROOT/'source/metadata.json').write_text(json.dumps(probe,indent=2)+'\n')
    stream = next(s for s in probe['streams'] if s['codec_type']=='video')
    assert (stream['width'],stream['height'])==(W,H), 'Source must be native 4K'
    REPORT['full_source_feasibility'] = {'frames_estimated':round(float(probe['format']['duration'])*FPS), 'raw_rgb_bytes_estimated':round(float(probe['format']['duration'])*FPS)*W*H*3,'current_max_file_bytes':256*1024**2,'max_4k_frames_per_default_rgbv':(256*1024**2-24)//(W*H*3),'streaming_long_video_input':False,'disk_free_after_download':shutil.disk_usage(ROOT).free,'reason':'Current CLI loads complete RGBV source into memory, with fixed 256 MiB input limit. Full-source encode is not admitted; excerpts are measured separately.'}
    save()
    for start in [10,527,1030]:
        tag=f't{start:04d}-8frames'
        raw = WORK / (tag+'.rgb')
        rgbv = WORK / (tag+'.rgbv')
        result = {'start_seconds':start,'frames':COUNT,'duration_seconds':COUNT/FPS,'dimensions':[W,H],'canonical_rgb':'ffmpeg decoded RGB24; no scaling; reference is decoded YouTube AV1, not camera-original footage','baselines':[]}
        extraction=run(tag+'-extract',FF+['-ss',str(start),'-i',SOURCE,'-frames:v',str(COUNT),'-f','rawvideo','-pix_fmt','rgb24','-threads','1',raw],180)
        result['extraction']=extraction
        if extraction['exit_code']:
            REPORT['results'].append(result);save();continue
        assert raw.stat().st_size == W*H*3*COUNT
        result['source_rgb_bytes']=raw.stat().st_size
        result['source_rgb_sha256']=digest(raw)
        raw_to_rgbv(raw,rgbv,COUNT)
        if start == 10:
            result['vvf_default_admission']=run(tag+'-vvf-default',[VVF,'benchmark',rgbv],90)
        result['vvf_storage']=run(tag+'-vvf-storage',[VVF,'benchmark',rgbv,'--profile','storage','--max-work','100000000000','--max-output-bytes','1073741824'],180)
        REPORT['results'].append(result);save()
        rgbv.unlink(missing_ok=True)
        for codec in ['ffv1','av1']:
            result['baselines'].append(baseline(tag,raw,codec));save()
        raw.unlink(missing_ok=True)
    REPORT['status']='completed_excerpt_experiments_full_video_blocked'
    REPORT['finished_utc']=time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime())
    save()

if __name__=='__main__':
    try:
        main()
    except BaseException as error:
        REPORT['status']='failed'
        REPORT['failure']=repr(error)
        save()
        raise
