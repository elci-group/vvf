#!/usr/bin/env python3
"""Actual Chromium AV editorial workflow, reproducible from generated local camera stand-ins."""
import asyncio
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import threading
import wave
import zipfile

from playwright.async_api import async_playwright, expect
from professional import Workspace, load_collection, make_server
from studio import Project, Video

MODE = Video(320,180,1,24,72)


def run(*args, output=False):
    return subprocess.run(list(map(str,args)),check=True,
                          stdout=subprocess.PIPE if output else subprocess.DEVNULL).stdout


def make_source(path, pattern, audio_filter, duration):
    run("ffmpeg","-v","error","-f","lavfi","-i",pattern+f"=size=320x180:rate=24:duration={duration}",
        "-f","lavfi","-i",audio_filter+f":sample_rate=48000:d={duration}",
        "-c:v","libx264","-preset","ultrafast","-pix_fmt","yuv420p","-threads:v","1",
        "-c:a","pcm_s16le","-ac","2",path)


def oracle(path):
    picture=run("ffmpeg","-v","error","-i",path,"-map","0:v:0","-an","-threads:v","1",
                "-pix_fmt","rgb24","-f","rawvideo","pipe:1",output=True)
    audio=run("ffmpeg","-v","error","-i",path,"-map","0:a:0","-vn","-ac","2","-ar","48000",
              "-f","s16le","pipe:1",output=True)
    return picture,audio


def crossings(pcm,a,b):
    # Fixed point s16le stereo; detect the fixture's audible dominant tone
    # without using timestamps or trusting the codec metadata.
    signal=[x for (x,y) in struct.iter_unpack("<hh",pcm[int(a*48000)*4:int(b*48000)*4])]
    return sum(x<=0<y for x,y in zip(signal,signal[1:]))/(b-a)


async def main():
    out=Path(os.environ["STUDIO_EVIDENCE"]);out.mkdir(exist_ok=True)
    codec=os.environ["VVF_STUDIO_TEST_VVF"]
    compiler=os.environ["GOYA_STUDIO_BIN"]
    with tempfile.TemporaryDirectory(dir=out.parent,prefix="studio-av-browser-") as temp:
        root=Path(temp)
        a,b=root/"Camera-A.mov",root/"Cutaway-B.mov"
        make_source(a,"testsrc2","aevalsrc=0.28*sin(2*PI*440*t)*lt(t\\,1)+0.28*sin(2*PI*880*t)*gte(t\\,1)",3)
        make_source(b,"smptebars","aevalsrc=0.28*sin(2*PI*660*t)",1)
        project=root/"AV Editorial";Project(project,create=True).close()
        work=Workspace(project,codec)
        server=make_server(work,load_collection(goya=compiler),0)
        threading.Thread(target=server.serve_forever,daemon=True).start()
        url=f"http://127.0.0.1:{server.server_port}"
        try:
            async with async_playwright() as pw:
                browser=await pw.chromium.launch(executable_path=os.environ.get("CHROMIUM","/usr/bin/chromium"),
                    args=["--no-sandbox","--disable-dev-shm-usage","--disable-background-networking"])
                page=await browser.new_page(viewport={"width":1440,"height":900})
                errors=[];page.on("pageerror",lambda e: errors.append(str(e)))
                await page.goto(url);await page.locator("body[data-ready=true]").wait_for()
                async def click(i): await page.locator("#"+i).click()
                for path in (a,b):
                    async with page.expect_file_chooser() as pick:
                        await click("import_local")
                    await (await pick.value).set_files(path)
                    await page.locator("#import_fps").fill("24")
                    await page.locator("#import_dialog button[value=import]").click()
                    await expect(page.locator("#notice")).to_contain_text("Imported "+path.name+" with stereo audio",timeout=12000)
                await page.locator('#asset_list button[title="Camera-A.mov"]').click()
                await expect(page.locator('#asset_list button[title="Camera-A.mov"]')).to_have_attribute("aria-pressed","true")
                await click("append")
                await expect(page.locator("#revision")).to_contain_text("001")
                initial=await (await page.request.get(url+"/state")).json()
                assert initial["frames"]==72,initial
                await click("nav_edit")
                async def seek(frame):
                    await page.locator("#seek_value").fill(str(frame));await click("seek")
                    await expect(page.locator("#monitor_surface img")).to_have_attribute("alt",f"Program frame {frame}",timeout=12000)
                await seek(12)
                await click("trim_begin")
                await expect(page.locator("#duration")).to_have_text("60 frames")
                await seek(18)
                await page.locator('#asset_list button[title="Cutaway-B.mov"]').click()
                await click("place_layer")
                await expect(page.locator(".clip.layer")).to_have_count(1)
                await seek(0)
                await click("preview_timeline")
                await expect(page.locator("#preview_status")).to_contain_text("Ready",timeout=25000)
                state=await (await page.request.get(url+"/state")).json()
                assert state["proxy"]["frames"]==60
                prepare=state["proxy"]["prepare_seconds"]
                rev=state["revision"]
                ranged=await page.request.get(url+f"/proxy-media?revision={rev}",headers={"Range":"bytes=0-63"})
                assert ranged.status==206 and len(await ranged.body())==64
                forbidden=await pw.request.new_context()
                assert (await forbidden.get(url+f"/proxy-media?revision={rev}")).status==400
                await forbidden.dispose()
                await click("preview_timeline")
                await expect(page.locator("#monitor_surface video")).to_be_visible(timeout=5000)
                for _ in range(60):
                    status=await page.locator("video").evaluate("v=>[v.currentTime,v.error?.message,v.canPlayType('video/mp4'),v.readyState]")
                    if status[0]>.20: break
                    if status[1]: raise AssertionError(status)
                    await asyncio.sleep(.08)
                else: raise AssertionError(status)
                metrics=await page.locator("video").evaluate("""video=>new Promise(resolve=>{
                  const start=performance.now(),frames=[];
                  const fn=(now,m)=>{frames.push([now,m.mediaTime]);if(now-start>=950){
                     const q=video.getVideoPlaybackQuality();resolve({observed_callbacks:frames.length,
                         elapsed_ms:now-start,total_frames:q.totalVideoFrames,dropped_frames:q.droppedVideoFrames,
                         media_delta:frames.at(-1)[1]-frames[0][1],muted:video.muted,
                         duration:video.duration,width:video.videoWidth,height:video.videoHeight});}
                       else video.requestVideoFrameCallback(fn);};
                  video.requestVideoFrameCallback(fn);})""")
                assert not metrics["muted"] and metrics["observed_callbacks"]>=20 and metrics["dropped_frames"]<=2,metrics
                seek_ms=await page.locator("video").evaluate("""v=>new Promise(resolve=>{
                  const t=performance.now();v.addEventListener('seeked',()=>resolve(performance.now()-t),{once:true});
                  v.currentTime=1.75;})""")
                assert seek_ms<500,seek_ms
                await page.screenshot(path=out/"VVF-Studio-Audible-Edit.png")
                await click("nav_deliver")
                await page.locator("#export_path").fill("AV-Editorial")
                await click("export_mp4")
                await expect(page.locator("#export_status")).to_contain_text("VERIFIED",timeout=25000)
                await page.locator("#export_path").fill("AV-Editorial")
                await click("export_master")
                await expect(page.locator("#export_status")).to_contain_text("VERIFIED",timeout=40000)
                await expect(page.locator("#export_receipt")).to_contain_text("exact edited PCM",timeout=55000)
                await expect(page.get_by_text("Download AV-Editorial.mp4",exact=True)).to_be_visible()
                await expect(page.get_by_text("Download AV-Editorial.zip",exact=True)).to_be_visible()
                await page.screenshot(path=out/"VVF-Studio-AV-Deliver.png")
                await page.set_viewport_size({"width":1280,"height":800})
                await click("nav_edit")
                await expect(page.locator("#preview_timeline")).to_be_enabled()
                assert await page.evaluate("document.documentElement.scrollWidth <= innerWidth+1")
                await page.screenshot(path=out/"VVF-Studio-AV-1280.png")
                await click("nav_edit");await click("undo")
                await expect(page.locator("#preview_status")).to_contain_text("No proxy")
                stale=await page.request.get(url+f"/proxy-media?revision={rev}",headers={"Range":"bytes=0-63"})
                assert stale.status==409 and not errors,(stale.status,errors)
                await browser.close()
            mp4=project/"deliverables"/"AV-Editorial.mp4"
            archive=project/"deliverables"/"AV-Editorial.zip"
            raw_a,audio_a=oracle(a);raw_b,_=oracle(b)
            n=MODE.frame_bytes
            intended_picture=raw_a[12*n:30*n]+raw_b+raw_a[54*n:72*n]
            intended_audio=audio_a[12*2000*4:72*2000*4]
            with zipfile.ZipFile(archive) as z:
                m=json.loads(z.read("manifest.json"))
                extracted=root/"checked.vvf";extracted.write_bytes(z.read("video.vvf"))
                audio=root/"checked.wav";audio.write_bytes(z.read("audio.wav"))
                with wave.open(str(audio)) as w:
                    assert (w.getframerate(),w.getnchannels(),w.getsampwidth(),w.getnframes())==(48000,2,2,120000)
                    assert w.readframes(w.getnframes())==intended_audio
                assert hashlib.sha256(audio.read_bytes()).hexdigest()==m["audio"]["sha256"]
                raw=root/"checked.rgbv";run(codec,"decode",extracted,"-o",raw,"--decode-n",0)
                assert raw.read_bytes()==Video(320,180,1,24,60).header()+intended_picture
            pcm=run("ffmpeg","-v","error","-i",mp4,"-map","0:a:0","-f","s16le","pipe:1",output=True)
            observed=[round(crossings(pcm,*window),1) for window in ((.1,.4),(.65,.9),(1.2,1.5))]
            assert all(abs(a-b)<10 for a,b in zip(observed,(440,880,880),strict=True)),observed
            for src in (mp4,archive):
                (out/src.name).write_bytes(src.read_bytes())
            print(json.dumps({"revision":rev,"frames":60,"display_rate":24,"proxy_prepare_seconds":prepare,
                  "proxy_seek_ms":seek_ms,"proxy_playback":metrics,"delivery_aac_tones_hz":observed,
                  "expected_tones_hz":[440,880,880],"archive_pcm_samples_per_channel":120000,
                  "archive_pcm_byte_exact":True,"archive_vvf_rgb8_byte_exact":True,
                  "stale_proxy_http":stale.status,"range_seek_status":ranged.status},indent=2))
        finally:
            server.shutdown();server.server_close();work.close()


if __name__=="__main__":
    asyncio.run(main())
