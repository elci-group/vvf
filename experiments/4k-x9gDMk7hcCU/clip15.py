"""A complete 15-second native-4K test; raw RGB is streamed, never stored."""
import hashlib
import json
import os
import struct
import subprocess
import sys
import time
from pathlib import Path
import run as e

START, SECONDS, FRAMES = 10, 15, 360
LOSSLESS = e.WORK/'clip15.ffv1.mkv'
PREVIEW = e.ROOT/'clip15/source-15s-4k-preview.mp4'

def hash_stream(args):
    p=subprocess.Popen(args,stdout=subprocess.PIPE)
    h=hashlib.sha256();size=0
    while block:=p.stdout.read(4*1024**2):
        h.update(block);size+=len(block)
    if p.wait():raise RuntimeError('RGB stream decode failed')
    print(json.dumps({'rgb_bytes':size,'sha256':h.hexdigest(),'frames':size//(e.W*e.H*3)}))

def source_rgb():
    return e.FF+['-ss',str(START),'-i',e.SOURCE,'-frames:v',str(FRAMES),'-f','rawvideo','-pix_fmt','rgb24','-threads','1','pipe:1']

def vvf_pipe(boost):
    readfd,writefd=os.pipe()
    os.write(writefd,b'RGBV'+struct.pack('<5I',e.W,e.H,1,e.FPS,FRAMES))
    args=[str(e.VVF),'benchmark','/dev/stdin']
    if boost:args+=['--profile','storage','--max-work','100000000000','--max-output-bytes','1073741824']
    encoder=subprocess.Popen(args,stdin=readfd)
    producer=subprocess.Popen(source_rgb()[:-1]+['pipe:1'],stdout=writefd)
    os.close(readfd);os.close(writefd)
    code=encoder.wait()
    producer.wait()
    sys.exit(code)

def safe_save():
    payload=json.dumps(e.REPORT,indent=2)+'\n'
    # Keep a RAM mirror and replace the persistent JSON only after a complete write.
    mirror=e.bank(e.WORK/'clip15-report.json')
    mirror.write_text(payload)
    pending=e.bank(e.ROOT/'clip15-report.pending.json')
    pending.write_text(payload)
    pending.replace(e.ROOT/'clip15-report.json')

def result_json(command):
    return json.loads(command['output'].strip().splitlines()[-1])

def main():
    e.REPORT={'status':'running','scope':'Complete 15-second native-4K video trial','start_seconds':START,'duration_seconds':SECONDS,'frames':FRAMES,'dimensions':[e.W,e.H],'fps':e.FPS,'source_url':'https://www.youtube.com/watch?v=x9gDMk7hcCU','source_sha256':e.digest(e.SOURCE),'source_path':str(e.SOURCE),'source_storage':'Temporary RAM-backed source symlink after disk filled during earlier report writing','vvf_sha256':e.digest(e.VVF),'commands':[],'started_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),'resource_policy':{'rss_guard_mib':1900,'address_space_gib':3,'raw_rgb_bytes':e.W*e.H*3*FRAMES,'raw_frames_stored_on_disk':False}}
    e.save=safe_save
    safe_save()
    script=Path(__file__).resolve()
    e.REPORT['vvf_default']=e.run('clip15-vvf-default',[sys.executable,script,'--vvf-child'],120)
    e.REPORT['vvf_boosted']=e.run('clip15-vvf-boosted',[sys.executable,script,'--vvf-child','--boost'],120)
    safe_save()
    enc=e.run('clip15-ffv1-encode',e.FF+['-ss',str(START),'-i',e.SOURCE,'-frames:v',str(FRAMES),'-vf','format=rgb24','-c:v','ffv1','-level','3','-coder','1','-context','1','-g','1','-pix_fmt','bgr0','-threads','1',LOSSLESS],600)
    e.REPORT['ffv1_encode']=enc
    if enc['exit_code']==0:
        e.REPORT['ffv1_bytes']=LOSSLESS.stat().st_size
        e.REPORT['ffv1_sha256']=e.digest(LOSSLESS)
        source=e.run('clip15-source-rgb-hash',[sys.executable,script,'--hash-source'],300)
        decoded=e.run('clip15-ffv1-rgb-hash',[sys.executable,script,'--hash-ffv1'],300)
        if source['exit_code']==0 and decoded['exit_code']==0:
            a,b=result_json(source),result_json(decoded)
            e.REPORT['canonical_rgb']=a
            e.REPORT['ffv1_rgb']=b
            e.REPORT['ffv1_exact_rgb_match']=a==b and a['frames']==FRAMES
            if a!=b:raise RuntimeError('FFV1 reconstruction mismatch')
        safe_save()
        LOSSLESS.unlink(missing_ok=True)
    preview=e.run('clip15-watchable-preview',e.FF+['-ss',str(START),'-i',e.SOURCE,'-frames:v',str(FRAMES),'-an','-c:v','libx264','-preset','veryfast','-crf','18','-pix_fmt','yuv420p','-threads','2','-movflags','+faststart',PREVIEW],300)
    e.REPORT['preview']=preview
    if preview['exit_code']==0:
        e.REPORT['preview_probe']=json.loads(subprocess.check_output(['ffprobe','-v','error','-show_streams','-show_format','-of','json',PREVIEW],text=True))
        e.REPORT['preview_note']='Watchable 15-second 4K H.264 preview, lossy, not the RGB reference used in the benchmark.'
    e.REPORT['status']='15_second_test_complete_vvf_rejected_input'
    e.REPORT['finished_utc']=time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime())
    safe_save()

if __name__=='__main__':
    if '--vvf-child' in sys.argv:vvf_pipe('--boost' in sys.argv)
    elif '--hash-source' in sys.argv:hash_stream(source_rgb())
    elif '--hash-ffv1' in sys.argv:hash_stream(e.FF+['-i',LOSSLESS,'-f','rawvideo','-pix_fmt','rgb24','-threads','1','pipe:1'])
    else:main()
