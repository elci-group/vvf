#!/usr/bin/env python3
"""Optional Playwright traversal with owned/local Emirates fixture and independent expected output."""
import asyncio
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

from playwright.async_api import async_playwright, expect
from studio import HEADER, Video
from professional import make_server, Workspace, load_collection
from studio import Project
import threading

ROOT=Path(__file__).resolve().parent

async def main():
    raw=Path(os.environ["STUDIO_TRIAL_RGBV"]).read_bytes()
    codec=os.environ["VVF_STUDIO_TEST_VVF"]
    g=os.environ["GOYA_STUDIO_BIN"]
    browser_exec=os.environ.get("CHROMIUM")
    out=Path(os.environ.get("STUDIO_EVIDENCE",str(ROOT/"evidence")));out.mkdir(exist_ok=True)
    dims=HEADER.unpack(raw[:HEADER.size])
    _,w,h,num,den,n=dims;assert n>=46 and den//num==12
    one=w*h*3
    src=raw[HEADER.size:]
    with tempfile.TemporaryDirectory(dir=out.parent,prefix=".browser-trial-") as t:
        p=Path(t); u=p/"Emirates · Exterior study";Project(u,create=True).close()
        clip_a=p/"Emirates - arrival wide.rgbv"
        clip_a.write_bytes(Video(w,h,num,den,36).header()+src[:36*one])
        clip_b=p/"Emirates - facade cutaway.mp4"
        subprocess.run(["ffmpeg","-v","error","-f","rawvideo","-pixel_format","rgb24","-video_size",f"{w}x{h}",
            "-framerate","12","-i","pipe:0","-c:v","libx264","-threads","1","-crf","18",str(clip_b)],
            input=src[27*one:43*one],check=True)
        work=Workspace(u,codec)
        server=make_server(work,load_collection(goya=g),0)
        threading.Thread(target=server.serve_forever,daemon=True).start()
        url=f"http://127.0.0.1:{server.server_port}"
        async with async_playwright() as pw:
            browser=await pw.chromium.launch(executable_path=browser_exec,args=["--no-sandbox","--disable-dev-shm-usage","--disable-background-networking"])
            page=await browser.new_page(viewport={"width":1440,"height":900},accept_downloads=True)
            errors=[];page.on("pageerror",lambda error:errors.append(str(error)))
            assert (await page.request.post(url+"/edit",data={"command":{"op":"undo"},"id":"x","revision":0})).status==400
            await page.goto(url)
            await page.locator("body[data-ready=true]").wait_for()
            await expect(page.locator("#asset_list")).to_contain_text("No media imported")
            await expect(page.locator("#append")).to_be_disabled()
            async def import_media(path,label):
                await expect(page.locator("#import_local")).to_be_enabled()
                async with page.expect_file_chooser() as chooser:
                    await page.locator("#import_local").click()
                await (await chooser.value).set_files(path)
                await page.locator("#import_fps").fill("12")
                await page.locator("#import_dialog button[value=import]").click()
                await expect(page.locator("#notice")).to_contain_text("Imported "+label,timeout=12000)
            await import_media(clip_a,clip_a.name)
            await import_media(clip_b,clip_b.name)
            await expect(page.locator("#asset_list button")).to_have_count(2)
            await page.get_by_role("button",name=clip_a.name,exact=False).first.click()
            await page.locator("#append").click()
            await expect(page.locator("#revision")).to_contain_text("001")
            await page.screenshot(path=out/"01-VVF-Studio-Library.png")
            await page.locator("#nav_edit").click()
            await expect(page.locator("#monitor_surface img")).to_be_visible(timeout=12000)
            async def seek(n):
                await page.locator("#seek_value").fill(str(n));await page.locator("#seek").click()
                await expect(page.locator("#monitor_surface img")).to_have_attribute("alt","Program frame "+str(n),timeout=10000)
            await seek(12)
            # Keyboard split: focus a workspace element, not the frame input.
            await page.locator("#nav_edit").focus()
            await page.keyboard.press("s")
            await expect(page.locator("#revision")).to_contain_text("002")
            await expect(page.locator(".track-stage .clip")).to_have_count(2)
            await page.get_by_role("button",name=clip_b.name,exact=False).first.click()
            await page.locator("#place_layer").click()
            await expect(page.locator("#revision")).to_contain_text("003")
            await expect(page.locator(".clip.layer")).to_have_count(1)
            await page.locator("#place_layer").click()
            await expect(page.locator("#notice")).to_contain_text("overlap")
            await expect(page.locator("#revision")).to_contain_text("003")
            async def source_seek(n):
                await page.locator("#source_seek_value").fill(str(n))
                await page.locator("#source_seek").click()
                await expect(page.locator("#source_monitor_surface img")).to_have_attribute("alt","Source frame "+str(n),timeout=12000)
            await source_seek(3)
            await page.locator("#source_mark_in").click()
            await source_seek(1)
            await page.locator("#source_mark_out").click()
            await expect(page.locator("#notice")).to_contain_text("cannot be before")
            await expect(page.locator("#revision")).to_contain_text("003")
            await source_seek(7)
            await page.locator("#source_mark_out").click()
            await expect(page.locator("#source_range")).to_contain_text("In 3 · Out 7 · 5 frames")
            await page.get_by_role("button",name=clip_a.name,exact=False).first.click()
            await expect(page.locator("#insert_range")).to_be_disabled()
            await page.get_by_role("button",name=clip_b.name,exact=False).first.click()
            await expect(page.locator("#source_range")).to_contain_text("In 3 · Out 7 · 5 frames")
            await seek(15)
            await expect(page.locator("#source_monitor_surface img")).to_have_attribute("alt","Source frame 7")
            await page.locator("#nav_edit").focus()
            await page.keyboard.press(",")
            await expect(page.locator("#revision")).to_contain_text("004")
            await expect(page.locator("#duration")).to_have_text("41 frames")
            await expect(page.locator(".clip.layer")).to_have_count(2)
            await seek(5)
            await page.locator("#overwrite_range").click()
            await expect(page.locator("#revision")).to_contain_text("005")
            await expect(page.locator("#duration")).to_have_text("41 frames")
            await expect(page.locator(".clip.layer")).to_have_count(2)
            await seek(17)
            await page.screenshot(path=out/"02-VVF-Studio-Three-Point-Edit.png")
            await page.locator("#nav_deliver").click()
            await expect(page.locator("#monitor_surface img")).to_have_attribute("alt","Program frame 17")
            await page.locator("#export_path").fill("Emirates-Master-N0.vvf")
            await page.locator("#render").click()
            await expect(page.locator("#export_status")).to_contain_text("VERIFIED",timeout=30000)
            await expect(page.locator("#export_receipt")).to_contain_text("41 frames")
            await expect(page.locator("#receipt_download")).to_be_visible()
            await page.screenshot(path=out/"03-VVF-Studio-Deliver.png")
            async with page.expect_download() as download:
                await page.locator("#receipt_download").click()
            d=await download.value
            assert d.suggested_filename=="Emirates-Master-N0.vvf"
            target=p/d.suggested_filename
            await d.save_as(target)
            await page.locator("#render").click()
            await expect(page.locator("#notice")).to_contain_text("already exists")
            await page.locator("#nav_operations").click()
            await page.locator("#ops_refresh").click()
            await expect(page.locator("#audit_details")).to_contain_text("export verified")
            await page.screenshot(path=out/"04-VVF-Studio-Operations.png")
            await page.locator("#undo").click()
            await expect(page.locator("#revision")).to_contain_text("006")
            await page.locator("#redo").click()
            await expect(page.locator("#revision")).to_contain_text("007")
            await page.locator("#nav_edit").click()
            await expect(page.locator(".clip.layer")).to_have_count(2)
            await page.set_viewport_size({"width":1280,"height":800})
            await expect(page.locator("#monitor_surface img")).to_be_visible()
            await page.screenshot(path=out/"05-VVF-Studio-Desktop-1280.png")
            assert not errors,errors
            await browser.close()
        # Build expected edit independently from browser/import operations, no Project.render or frame() call.
        assets=work.state()["assets"]
        identity=next(a["id"] for a in assets if a["label"]==clip_b.name)
        cutaway=(u/"assets"/(identity+".rgbv")).read_bytes()[HEADER.size:]
        assert len(cutaway)==16*one
        prior=src[:12*one]+cutaway+src[28*one:36*one]
        selected=cutaway[3*one:8*one]
        inserted=prior[:15*one]+selected+prior[15*one:]
        edited=inserted[:5*one]+selected+inserted[10*one:]
        expected=Video(w,h,num,den,41).header()+edited
        decoded=p/"master.rgbv"
        subprocess.run([codec,"decode",str(target),"-o",str(decoded),"--decode-n","0"],check=True,capture_output=True)
        assert decoded.read_bytes()==expected
        receipt=work.state()["jobs"][-1]["receipt"]
        assert receipt["samples_sha256"]==hashlib.sha256(expected).hexdigest()
        assert receipt["output_sha256"]==hashlib.sha256(target.read_bytes()).hexdigest()
        with work.project() as pp:
            assert pp.state()["revision"]==7 and len(pp.state()["graph"]["layers"])==2
        (out/"browser-trial.json").write_text(json.dumps({"receipt":receipt,"display":["1440x900","1280x800"],"success":True,
                       "independent_rgbv_bytes":len(expected),"browser_errors":errors,"editorial_operations":["range-mark","ripple-insert","overwrite-v1","undo","redo"]},indent=2))
        if os.environ.get("STUDIO_TRIAL_MASTER"):
            Path(os.environ["STUDIO_TRIAL_MASTER"]).write_bytes(target.read_bytes())
        server.shutdown();server.server_close()
        print("PASS: Chromium dual monitor, marks, ripple insert, overwrite, undo/redo, native VVF exact parity")
asyncio.run(main())
