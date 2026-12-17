"""Measure browser presentation of an already encoded local MP4 proxy; no encode work included."""
import argparse
import asyncio
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import threading
from urllib.parse import quote

from playwright.async_api import async_playwright


class Quiet(SimpleHTTPRequestHandler):
    def log_message(self,*args):
        pass


async def run(args):
    with ThreadingHTTPServer(("127.0.0.1",0),partial(Quiet,directory=str(args.path.parent))) as server:
        threading.Thread(target=server.serve_forever,daemon=True).start()
        try:
            async with async_playwright() as pw:
                browser=await pw.chromium.launch(executable_path=args.chromium,
                    args=["--no-sandbox","--disable-dev-shm-usage","--disable-background-networking"])
                page=await browser.new_page()
                await page.goto(f"http://127.0.0.1:{server.server_port}/{quote(args.path.name)}")
                video=page.locator("video")
                info=await video.evaluate("""async v=>{
                    if(!Number.isFinite(v.duration))await new Promise(r=>v.addEventListener('loadedmetadata',r,{once:true}));
                    v.pause();v.currentTime=0;
                    const first=performance.now(),frames=[];
                    const result=new Promise(resolve=>{
                      function sample(_, m){frames.push(m.mediaTime);v.requestVideoFrameCallback(sample);}
                      v.requestVideoFrameCallback(sample);
                      v.addEventListener('ended',()=>{
                         const q=v.getVideoPlaybackQuality();
                         resolve({width:v.videoWidth,height:v.videoHeight,media_seconds:v.duration,
                           callbacks:frames.length,dropped:q.droppedVideoFrames,
                           total_frames:q.totalVideoFrames,elapsed_ms:performance.now()-first});
                      },{once:true});
                    });
                    await v.play();return Promise.race([result,new Promise((_,reject)=>
                         setTimeout(()=>reject(Error("proxy did not end")),5000))]);
                }""")
                assert info["callbacks"]>=20 and info["dropped"]<=2,info
                print(json.dumps(info,indent=2))
                await browser.close()
        finally:
            server.shutdown()


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("path",type=Path)
    p.add_argument("--chromium",default="/usr/bin/chromium")
    asyncio.run(run(p.parse_args()))
