#!/usr/bin/env python3
"""Measure delivery through Studio's exact, bounded native range interface."""
import argparse
import hashlib
import json
from pathlib import Path
import math
import os
import platform
import statistics
import sys
import time

from studio_range import FIELDS, HEADER, inspect_vvf, read_vvf_range


def request(raw):
    try:
        path, first, last = raw.rsplit(":", 2)
        return Path(path), int(first), int(last)
    except (ValueError, TypeError) as e:
        raise argparse.ArgumentTypeError("Use FILE.vvf:START:END (end exclusive)") from e


def p95(seq):
    xs = sorted(seq)
    return xs[max(0, math.ceil(len(xs) * .95) - 1)]


def peak_rss_mib():
    try:
        import resource
        unit = 1024**2 if platform.system() == "Darwin" else 1024
        return {name: round(resource.getrusage(unit_id).ru_maxrss / unit, 2)
                for name, unit_id in [("host", resource.RUSAGE_SELF), ("largest_waited_child", resource.RUSAGE_CHILDREN)]}
    except ImportError:
        return None


def schedule(clip, batch):
    path, meta, a, b = clip
    for first in range(a, b, batch):
        yield path, meta, first, min(first+batch, b)


def measure(cli, clips, batch, fps, project=None, stream=True):
    elapsed = []
    begin = time.perf_counter()
    def inputs():
        if project is not None:
            for _, frames in project.batches(batch=batch, stream=stream):
                yield frames
        else:
            for clip in clips:
                for path, meta, first, last in schedule(clip,batch):
                    yield read_vvf_range(cli,path,meta,first,last)
    for frames in inputs():
        at = time.perf_counter() - begin
        elapsed.extend([at] * len(frames))
        del frames
    period = 1/fps
    # Startup is reported separately. No sleeping, preroll or hidden proxy pass.
    late = [max(0.0, t - (elapsed[0]+k*period)) for k,t in enumerate(elapsed)]
    misses = sum(t>0.000_001 for t in late)
    sufficient = len(elapsed) >= math.ceil(fps*2)
    return {"frames":len(elapsed), "first_ready_ms":round(elapsed[0]*1000,2),
            "elapsed_ms":round(elapsed[-1]*1000,2), "effective_fps":round(len(elapsed)/elapsed[-1],3),
            "late_frames_after_first_ready":misses, "lateness_p95_ms":round(p95(late)*1000,2),
            "max_lateness_ms":round(max(late)*1000,2), "has_two_seconds_of_source":sufficient,
            "meets_headless_deadlines":sufficient and misses==0 and len(elapsed)/elapsed[-1]>=fps}


def verify(cli, clips, batch, references):
    digest = hashlib.sha256()
    for (path,meta,a,b), ref in zip(clips,references):
        w,h,num,den,count=(meta[k] for k in FIELDS)
        with ref.open('rb') as original:
            assert original.read(24)==HEADER.pack(b"RGBV",w,h,num,den,count), "reference header differs"
            size=w*h*3
            for _,_,start,end in schedule((path,meta,a,b),batch):
                original.seek(24+start*size)
                frames = read_vvf_range(cli,path,meta,start,end)
                for pixels in frames:
                    if original.read(size)!=pixels:
                        raise ValueError("Native range pixels differ from the RGBV reference")
                    digest.update(pixels)
                del frames
    return digest.hexdigest()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--vvf",required=True)
    p.add_argument("--clip",type=request,action="append",default=[])
    p.add_argument("--project",type=Path,help="Benchmark the actual resolved Studio edit graph")
    p.add_argument("--restart-per-batch",action="store_true",help="Use separate native requests per project batch")
    p.add_argument("--reference",type=Path,action="append",default=[])
    p.add_argument("--batch",type=int,choices=(1,2,3,4),default=4)
    p.add_argument("--repeats",type=int,choices=range(1,6),default=3)
    p.add_argument("--report-progress",action="store_true",help="Print each completed timing pass on stderr")
    p.add_argument("--fps",type=float,default=24)
    a=p.parse_args()
    if bool(a.project)==bool(a.clip):
        p.error("Select a Studio project or one or more --clip slices")
    if not math.isfinite(a.fps) or a.fps<=0 or (a.reference and len(a.reference)!=len(a.clip)):
        p.error("Positive target FPS required; provide no references or one per clip")
    clips = []
    for path, start, end in a.clip:
        meta=inspect_vvf(a.vvf,path)
        if (meta["width"],meta["height"])!=(3840,2160) or not 0<=start<end<=meta["count"]:
            p.error("Select a non-empty native 3840×2160 range")
        clips.append((path,meta,start,end))
    project = session = None
    readiness = None
    graph_spans = None
    if a.project:
        from studio import Project
        from studio_playback import TimelinePlayback
        begin = time.perf_counter()
        project = Project(a.project,vvf=a.vvf)
        session = TimelinePlayback(project)
        if (session.video.width,session.video.height)!=(3840,2160):
            p.error("Project must resolve to native 3840×2160")
        readiness=round((time.perf_counter()-begin)*1000,2)
        graph_spans=[dict(first=l,end=r,source=ident[:12] if ident else None,
                          source_first=off) for l,r,ident,off in session.spans]
    try:
        passes = []
        for number in range(1,a.repeats+1):
            result=measure(a.vvf,clips,a.batch,a.fps,session,not a.restart_per_batch)
            passes.append(result)
            if a.report_progress:
                print(f"Pass {number}: {result['effective_fps']:.3f} fps, "
                      f"{result['late_frames_after_first_ready']} late frames",file=sys.stderr,flush=True)
    finally:
        if project:
            project.close()
    out = {"scope":"Headless Studio range delivery; no Goya rendering or display present, no audio",
           "workload": [{"source":p.name,"first":s,"end":e,"source_frames":m["count"],"source_fps":m["den"]/m["num"]}
                        for p,m,s,e in clips], "target_fps":a.fps,"batch_frames":a.batch,"workers_per_call":2,
           "graph_spans":graph_spans,"project_preparation_ms":readiness,
           "project_stream_contiguous_ranges":bool(session and not a.restart_per_batch),
           "platform":platform.platform(), "affinity_cpus":len(os.sched_getaffinity(0)) if hasattr(os,"sched_getaffinity") else os.cpu_count(),
           "measurements":passes,"median_effective_fps":round(statistics.median(r["effective_fps"] for r in passes),3),
           "max_rss_mib_separate_not_additive":peak_rss_mib(),
           "exact_reference_rgb8_sha256_untimed":verify(a.vvf,clips,a.batch,a.reference) if a.reference else None}
    print(json.dumps(out,indent=2))


if __name__=="__main__":
    main()
