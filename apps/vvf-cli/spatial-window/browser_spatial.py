"""Reproduce the neutral projection and resident atlas checks on a running loopback demo."""
import argparse,json,math
from pathlib import Path
from playwright.sync_api import sync_playwright

def main():
    q=argparse.ArgumentParser(description=__doc__);q.add_argument("url");q.add_argument("--chromium",required=True);q.add_argument("--output",type=Path);q.add_argument("--expect-depth",type=int,default=22000);q.add_argument("--skip-mobile",action="store_true");a=q.parse_args()
    with sync_playwright() as p:
        browser=p.chromium.launch(executable_path=a.chromium,args=["--no-sandbox","--disable-dev-shm-usage","--enable-webgl","--use-angle=swiftshader","--enable-unsafe-swiftshader"])
        page=browser.new_page(viewport={"width":1440,"height":920},device_scale_factor=1,reduced_motion="reduce")
        errors=[];page.on("pageerror",lambda e: errors.append(str(e)))
        page.goto(a.url)
        page.wait_for_function("window.spatialP && spatialP.getMetrics().externalAtlasUploads===1 && spatialP.getMetrics().drawnComparisons>0",timeout=12000)
        page.wait_for_function("window.spatialP && spatialP.getMetrics().boardDepthMm === " + str(a.expect_depth))
        page.locator("#centre").click()
        page.wait_for_timeout(300)
        metrics=page.evaluate("spatialP.getMetrics()")
        assert metrics["pose"]=={"x":0,"y":0,"z":0}
        neutral=page.evaluate("""()=>{const c=document.querySelector("#surface"),g=c.getContext("webgl2"),w=c.width>>1,h=c.height;
          const l=new Uint8Array(w*h*4),r=new Uint8Array(w*h*4);
          g.readPixels(0,0,w,h,g.RGBA,g.UNSIGNED_BYTE,l);g.readPixels(w,0,w,h,g.RGBA,g.UNSIGNED_BYTE,r);
          let changed=0, maximum=0;
          for(let i=0;i<l.length;i++){const d=Math.abs(l[i]-r[i]);if(d){changed++;maximum=Math.max(maximum,d);}}
          return {pixels_per_panel:w*h,channel_count:l.length,differing_channels:changed,max_channel_delta:maximum};
        }""")
        assert neutral["differing_channels"]<neutral["channel_count"]*.001 and neutral["max_channel_delta"]<=12,neutral
        page.evaluate("spatialP.setPose({x:.44,y:0,z:0})")
        page.wait_for_timeout(650)
        rays=page.evaluate("""()=>[[-.82,1.73,-1.35],[0,1.9,31.62]].map(p=>Math.abs(spatialP.projectSample(p).rayX-
                                  spatialP.projectSample(p,{x:0,y:0,z:0}).rayX))""")
        degrees=[math.degrees(x) for x in rays];assert rays[0]>3*rays[1],degrees
        after=page.evaluate("spatialP.getMetrics()")
        assert after["textureUploads"]==metrics["textureUploads"] and after["externalAtlasUploads"]==1
        assert after["geometryUploads"]==metrics["geometryUploads"]
        assert after["drawnComparisons"]>metrics["drawnComparisons"]
        if a.output:page.screenshot(path=str(a.output),full_page=True)
        page.close()
        if not a.skip_mobile:
            mobile=browser.new_page(viewport={"width":390,"height":844},reduced_motion="reduce")
            mobile.goto(a.url)
            mobile.wait_for_function("window.spatialP && spatialP.getMetrics().externalAtlasUploads===1",timeout=12000)
            assert mobile.evaluate("document.documentElement.scrollWidth===innerWidth")
            assert mobile.locator("#pointer").is_disabled() and mobile.locator("#camera").is_disabled()
        assert not errors,errors
        print(json.dumps({"neutral":neutral,"viewer_offset_demo_units":.44,"verified_board_depth_mm":after["boardDepthMm"],
                          "near_and_far_angular_change_degrees":degrees,
                          "scene_geometry_uploads_before_after":[metrics["geometryUploads"],after["geometryUploads"]],
                          "atlas_uploads_before_after":[metrics["externalAtlasUploads"],after["externalAtlasUploads"]],
                          "comparison_draws_before_after":[metrics["drawnComparisons"],after["drawnComparisons"]],
                          "observed_raf_interval_ms":after["frameIntervalMs"],
                          "renderer":"headless Chromium forced SwiftShader; not a TV or display-latency measurement",
                          "render_pixels":[after["renderWidth"],after["renderHeight"]],
                          "mobile_390_reduced_motion":not a.skip_mobile},indent=2))
        browser.close()

if __name__=="__main__":main()
