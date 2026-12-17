#!/usr/bin/env python3
"""Loopback-only Spatial P0. Optionally reconstruct its canonical texture with VVF at startup."""
import argparse,hashlib,io,json,struct,subprocess,tempfile
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

ROOT=Path(__file__).resolve().parent

def canonical_texture(cli):
    from PIL import Image
    asset=ROOT/"assets/vvf-board.vvf"
    info=json.loads((ROOT/"evidence/board.json").read_text())
    if hashlib.sha256(asset.read_bytes()).hexdigest()!=info["vvf_sha256"]:
        raise ValueError("Board asset hash changed")
    with tempfile.TemporaryDirectory() as work:
        rgbv=Path(work)/"board.rgbv"
        subprocess.run([cli,"decode",asset,"-o",rgbv,"--decode-n","0","--no-afro","--workers","2","--window-frames","4"],
                       check=True,timeout=60,stdout=subprocess.DEVNULL)
        source=rgbv.read_bytes()
    if hashlib.sha256(source).hexdigest()!=info["rgbv_sha256"] or len(source)!=442392:
        raise ValueError("Canonical board does not match the admitted exact RGB8 samples")
    if struct.unpack_from("<4s5I",source)!=(b"RGBV",128,72,1,12,16):
        raise ValueError("Unexpected RGBV header")
    atlas=Image.new("RGB",(512,288))
    for k in range(16):
        at=24+k*128*72*3
        atlas.paste(Image.frombytes("RGB",(128,72),source[at:at+128*72*3]),(k%4*128,k//4*72))
    pixels=io.BytesIO()
    atlas.save(pixels,format="PNG",compress_level=9)
    return pixels.getvalue()

def board_depth(cli, sidecar):
    with tempfile.TemporaryDirectory() as work:
        target=Path(work)/"board.u16"
        subprocess.run([cli,"spatial-extract",ROOT/"assets/vvf-board.vvf",sidecar,target],
                       check=True,timeout=60,stdout=subprocess.DEVNULL)
        data=target.read_bytes()
    if len(data)!=128*72*16*2:
        raise ValueError("Unexpected board depth shape")
    result=[]
    samples=128*72
    for i in range(16):
        frame=data[i*samples*2:(i+1)*samples*2]
        distance=struct.unpack_from("<H",frame)[0]
        if not 12000<=distance<=32000 or frame != frame[:2]*samples:
            raise ValueError("This demo requires one uniform 12–32 m board plane in each frame")
        result.append(distance)
    return json.dumps({"unit":"mm","frames":result},separators=(",",":")).encode()


def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--vvf");p.add_argument("--depth",type=Path);p.add_argument("--port",default=8766,type=int);a=p.parse_args()
    html=(ROOT/"index.html").read_bytes()
    atlas=canonical_texture(a.vvf) if a.vvf else (ROOT/"assets/vvf-board.png").read_bytes()
    routes={"/":("text/html; charset=utf-8",html),"/index.html":("text/html; charset=utf-8",html),
            "/assets/vvf-board.png":("image/png",atlas)}
    if a.depth and not a.vvf:
        p.error("--depth requires the native --vvf tool")
    if a.vvf:
        depth_path=a.depth or (ROOT/"assets/vvf-board.vvfs")
        routes["/assets/vvf-board-depth.json"]=("application/json",board_depth(a.vvf,depth_path))
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.headers.get("Host") not in {f"127.0.0.1:{self.server.server_port}",
                                                 f"localhost:{self.server.server_port}"}:
                self.send_error(403)
                return
            found=routes.get(urlsplit(self.path).path)
            if not found:
                self.send_error(404)
                return
            mime,data=found
            self.send_response(200);self.send_header("Content-Type",mime)
            self.send_header("Content-Length",str(len(data)));self.send_header("Cache-Control","no-store")
            self.send_header("X-Content-Type-Options","nosniff")
            self.end_headers();self.wfile.write(data)
    with ThreadingHTTPServer(("127.0.0.1",a.port),Handler) as server:
        print(f"http://127.0.0.1:{server.server_port}/ • "+("VVF decoded and verified at startup" if a.vvf else "verified pre-decoded board fixture"),flush=True)
        try:server.serve_forever()
        except KeyboardInterrupt:pass

if __name__=="__main__":main()
