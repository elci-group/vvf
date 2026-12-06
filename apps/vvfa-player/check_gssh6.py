#!/usr/bin/env python3
"""Run and record the scoped GSSH/6 Candidate consumer-pin gate."""
from pathlib import Path
import contextlib,hashlib,importlib.util,io,json,platform,re,subprocess,sys

ROOT=Path(__file__).resolve().parents[2]
APP=ROOT/'apps/vvfa-player'
EVIDENCE=ROOT/'artifacts/vvfa-player-20261205'
GOYA=Path('/home/sal/goya')

def digest(path):return hashlib.sha256(path.read_bytes()).hexdigest()
def run(command,log,expected=0):
    subprocess.run(['bank',str(log),'-p','-f'],check=True,capture_output=True)
    with log.open('w') as out:
        p=subprocess.run(command,cwd=ROOT,stdout=out,stderr=subprocess.STDOUT,timeout=180)
    if p.returncode!=expected:raise RuntimeError(f'Gate failed ({p.returncode}, expected {expected}): {command}; see {log}')
    return {'command':command,'exit_code':p.returncode,'log':str(log.relative_to(ROOT)),'log_sha256':digest(log)}

def main():
    spec=importlib.util.spec_from_file_location('gssh_compliance',GOYA/'scripts/gssh_compliance.py')
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    module.ROOT=ROOT;module.REGISTER=APP/'gssh-consumers.toml';module.SCAN_ROOTS=((ROOT/'apps',2),)
    captured=io.StringIO()
    with contextlib.redirect_stdout(captured),contextlib.redirect_stderr(captured):code=module.main(['--require-complete'])
    (EVIDENCE/'gssh6-register.log').write_text(captured.getvalue())
    if code:raise RuntimeError(captured.getvalue())
    commands=[run(['cargo','test','--offline','--manifest-path',str(APP/'Cargo.toml')],EVIDENCE/'tests.log'),
              run([sys.executable,'-m','unittest','discover','-s',str(GOYA/'scripts'),'-p','test_gssh_compliance.py','-v'],EVIDENCE/'shared-register-tests.log'),
              run(['cargo','test','--offline','--locked','--manifest-path',str(GOYA/'Cargo.toml'),'-p','goya-lang','--test','strict_corpus','--target-dir',str(APP/'target')],EVIDENCE/'shared-conformance.log'),
              run(['cargo','clippy','--offline','--manifest-path',str(APP/'Cargo.toml'),'--all-targets','--','-D','warnings'],EVIDENCE/'clippy.log'),
              run([str(EVIDENCE/'bin/vvfa-player'),'--check',str(ROOT/'artifacts/iphone-video-encode-20261202/iphone.vvfa')],EVIDENCE/'check.log')]
    replay=EVIDENCE/'refusal-replay'
    subprocess.run(['bank',str(replay)+'/', '-p','-d'],check=True,capture_output=True)
    changed=(APP/'scenes/player.gscene').read_text().replace('fill: #0b111b;','fill: #0b111b; stroke: #fff;',1)
    for name,text in [('player.gscene',changed),('notifications.gscene',(APP/'scenes/notifications.gscene').read_text())]:
        subprocess.run(['bank',str(replay/name),'-f'],check=True,capture_output=True);(replay/name).write_text(text)
    commands.append(run([str(EVIDENCE/'bin/vvfa-player'),'--check','--scenes',str(replay)],EVIDENCE/'refusal-replay.log',1))
    refusal=(EVIDENCE/'refusal-replay.log').read_text()
    match=re.search(r'VVFA-GSSH6-E002 bytes (\d+)\.\.(\d+)',refusal)
    if not match or changed[int(match[1]):int(match[2])]!='stroke: #fff;':raise RuntimeError('Built artifact did not preserve the exact unsupported-property refusal')
    native=json.loads((EVIDENCE/'playback-diagnosis.json').read_text())
    audio_ok=native['exit_code']==0 and native['max_stream_errors']==0 and len(native['stream_samples'])>=5 and native.get('binary_sha256')==digest(EVIDENCE/'bin/vvfa-player')
    sources=[p for p in APP.rglob('*') if p.is_file() and 'target' not in p.parts and '__pycache__' not in p.parts and p.suffix in ('.rs','.gscene','.toml','.py','.md')]
    report={'schema':'vvfa.gssh6-consumer/v1','contract':'GSSH/6','contract_status':'Candidate',
            'scope':'VVFA player consumers only; no whole-Goya compliance claim','profile':'GSSH/4-live + static-player/1 intentional pin',
            'inventory_gate_passed':True,'consumer_pin_gate_passed':True,
            'dimensions':{'strict_source_admission':'passed','semantic_preservation_or_exact_refusal':'passed_for_pinned_subset',
                          'runtime_behavior':'headless_controls_and_native_decode_passed','platform_qualification':'partial_observed_linux_audio; interactive_and_accessibility_unverified'},
            'observed_host':platform.platform(),'goya_validator_sha256':digest(GOYA/'scripts/gssh_compliance.py'),
            'sources':{str(p.relative_to(ROOT)):digest(p) for p in sorted(sources)},'commands':commands,
            'binary_sha256':digest(EVIDENCE/'bin/vvfa-player'),'audio_pipeline_evidence_passed':audio_ok,
            'audio_evidence_sha256':digest(EVIDENCE/'playback-diagnosis.json'),
            'all_platforms_qualified':False,'native_external_click_tests':'unavailable: desktop bridge missing DISPLAY',
            'gssh5_capability_resolution':'not_admitted_or_claimed'}
    if not audio_ok:raise RuntimeError('PipeWire evidence failed')
    (EVIDENCE/'gssh6.json').write_text(json.dumps(report,indent=2)+'\n')
    print(captured.getvalue().strip());print('PASS: scoped GSSH/6 Candidate consumer pin; independent platform limitations remain explicit')
    return 0

if __name__=='__main__':
    try:raise SystemExit(main())
    except (RuntimeError,OSError,KeyError,ValueError,subprocess.SubprocessError) as error:
        print(error,file=sys.stderr);raise SystemExit(1)
