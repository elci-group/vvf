"""Produce the human-readable report from retained measurements."""
import hashlib
import json
import time
from pathlib import Path

root=Path(__file__).resolve().parent
report_path=root/'report.json'
r=json.loads(report_path.read_text())
r['finished_utc']=time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime())
r['source_format_id']='401'
r['resource_policy']={'address_space_bytes_per_command':3*1024**3,'rss_guard_mib_per_process_group':1900,'rss_sample_interval_seconds':0.25,'command_timeout_seconds':180,'threads_per_ffmpeg_codec':1,'concurrent_codec_jobs':1}
r['experimental_limits']=['Full-video VVF transcode was not completed.','Three 8-frame excerpts cover only one second total, spread across the video.','Single trials; no confidence intervals, no sustained throughput or general codec conclusions.','Reference is RGB decoded from an already lossy YouTube AV1 stream, not the original camera signal.','All tested frames retain 3840x2160 resolution. Audio was excluded.','FFV1 uses intra-only GOP1; AV1 uses cpu-used8, single thread, zero lookahead. This is a specified baseline, not an exhaustive codec tuning study.','VVF failures report no file size, reconstruction score, or throughput. Guard termination is not a successful encode.','No VVF playback experiment could be performed without a successful 4K VVF artifact.','Original AV1 attempts with default lookahead hit the same guard; zero-lookahead retries are reported separately.']
r['scripts_sha256']={p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in root.glob('*.py')}
report_path.write_text(json.dumps(r,indent=2)+'\n')

lines=['# Native 4K source experiment','', '**Outcome: blocked for full-video VVF encoding.** Native-4K excerpt experiments completed; the whole video was not transcoded to VVF.','',
'## Source and scope','',
f'- URL: https://www.youtube.com/watch?v=x9gDMk7hcCU',
f'- Downloaded the complete video-only 4K AV1 stream: {r["source_file_bytes"]:,} bytes.',
f'- Dimensions: 3840 × 2160; frame rate: 24 fps; container duration: {r["probe"]["format"]["duration"]} seconds.',
f'- Source SHA-256: `{r["source_sha256"]}`.',
f'- Estimated full RGB24 footprint: {r["full_source_feasibility"]["raw_rgb_bytes_estimated"]:,} bytes (about {r["full_source_feasibility"]["raw_rgb_bytes_estimated"]/1e9:.1f} GB).',
'- Canonical reference: unscaled ffmpeg RGB24 output decoded from that AV1 stream. Losslessness below means exact equality to those RGB bytes.',
'- Main trials: 8 frames each at 00:10, 08:47, and 17:10 (0.333 seconds per excerpt). Total measured coverage is one second, not 17 minutes.',
'', '## Why the full run could not proceed','',
'The current CLI reads an entire RGBV file into memory and has a fixed 256 MiB input-file limit. At 4K RGB24 this admits at most ten frames. The complete source would need about 629 GB as RGB, while only about 650 MB of disk was free before download and 330 MB after it. There is no long-video streaming path in this CLI.',
'', 'Even short 4K trials failed under the recorded process memory allowance: the default compiler exhausted its work budget; increasing work to 100 billion and output allowance to 1 GiB made the storage-profile runs exceed the 1,900 MiB process-group RSS guard. A minimal two-frame run also exceeded that guard. This establishes failure under this experiment’s limits, not proof that VVF can never encode 4K on another machine or implementation.',
'', '## VVF trials','', '| Trial | Frames | Outcome | Wall time |', '|---|---:|---|---:|']
for c in r['commands']:
    if '-vvf-' not in c['name']:continue
    outcome=c.get('stop_reason') or ('Success' if c['exit_code']==0 else c['output'].splitlines()[0])
    lines.append(f'| {c["name"]} | {2 if "2frames" in c["name"] else 8} | {outcome} | {c["elapsed_seconds"]:.2f} s |')
lines+=['','No successful 4K VVF output exists for these runs. VVF compression ratios, quality scores and playback performance are therefore **not available**.','','## Conventional lossless baselines','','Every excerpt contains 199,065,600 raw RGB bytes. All successful baseline decodes were checked by byte count and SHA-256 against the exact excerpt.','','| Start | Codec | Encoded bytes | Raw / encoded | Encode time | Decode time | Encode peak RSS | Exact RGB match |','|---|---|---:|---:|---:|---:|---:|---|']
baselines=[]
for trial in r['results']:
    for b in trial['baselines']:
        if b['codec']=='ffv1':baselines.append((trial['start_seconds'],b))
for trial in r.get('followup',[]):
    if 'baseline' in trial:baselines.append((trial['start_seconds'],trial['baseline']))
for start,b in sorted(baselines,key=lambda x:(x[0],x[1]['codec'])):
    if b['encode']['exit_code']==0:
        rss=b['encode'].get('peak_rss_kib')
        lines.append(f'| {start}s | {b["codec"]} | {b["bytes"]:,} | {199065600/b["bytes"]:.2f}× | {b["encode"]["elapsed_seconds"]:.2f}s | {b.get("decode",{}).get("elapsed_seconds",0):.2f}s | {rss/1024:.1f} MiB | {b["lossless_rgb_verified"]} |')
    else:
        lines.append(f'| {start}s | {b["codec"]} | — | — | {b["encode"]["elapsed_seconds"]:.2f}s | — | — | Failed: {b["encode"].get("stop_reason")} |')
lines+=['','For exact matches: maximum channel error = 0, MSE = 0, and PSNR = infinity relative to the canonical RGB reference. SSIM/VMAF and rate-distortion curves were not run.','','## Interpretation','', 'This experiment found a practical 4K readiness failure in the current VVF implementation. The same machine completed the conventional baseline checks on identical frames. Before a full-video VVF experiment is possible, the CLI needs bounded streaming or chunked input, and the encoder needs lower memory use at 4K. Sufficient output storage is also required. These excerpt results do not establish full-video compression ratios or sustained playback capability.','','## Reproduction and evidence','', '- `run.py`: source audit, three native-4K excerpt trials, default-budget VVF trial, boosted storage-profile VVF trials, FFV1 and initial AV1 baselines.', '- `followup.py`: two-frame VVF trial with optional features disabled; AV1 retries with lookahead disabled.', '- `report.json`: exact commands, binary/source hashes, FFmpeg version, dirty working-tree provenance, errors, timings, memory measurements and canonical hashes.', '- `logs/`: per-command output and GNU time records. Guard-terminated processes may have no GNU time peak because the timing process was terminated too; the stop reason and sampled group peak (where available) are retained.', '- `source/youtube-4k-av1.mp4`: complete downloaded 4K video-only source; `source/metadata.json`: ffprobe evidence.', '- `results/`: successfully encoded zero-lookahead lossless AV1 excerpt containers.', '', 'Run from this directory using a fresh scratch area: `python3 run.py`, then `python3 followup.py`, then `python3 summarize.py`. Commands require yt-dlp for source acquisition, FFmpeg, GNU time, bank, the recorded VVF binary and sufficient resources. Large raw intermediates are temporary and deleted only after their measurements/hashes are retained. The source is preserved.','']
(root/'REPORT.md').write_text('\n'.join(lines))
print(root/'REPORT.md')
