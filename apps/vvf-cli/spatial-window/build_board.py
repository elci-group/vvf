#!/usr/bin/env python3
"""Build a tiny original training-board texture through the unchanged VVF CLI."""
import argparse,hashlib,json,struct,subprocess,time,tempfile
from pathlib import Path
from PIL import Image,ImageDraw

W,H,N=128,72,16
ROOT=Path(__file__).resolve().parent

def frame(i):
    f=Image.new("RGB",(W,H),(9,17,26));d=ImageDraw.Draw(f)
    d.rectangle((0,0,127,71),outline=(93,206,168),width=2)
    d.rectangle((6,7,121,22),fill=(22,63,59))
    d.text((10,8),"VVF TRAINING",fill=(183,246,225))
    d.text((8,28),"LAB    01 : 00",fill=(241,245,230))
    d.line((8,45,119,45),fill=(83,128,127))
    d.text((8,50),f"REPLAY      {i+1:02d}/16",fill=(178,196,186))
    d.rectangle((8,65,8+round(111*(i+1)/N),67),fill=(255,190,103))
    return f

def sha(buf):return hashlib.sha256(buf).hexdigest()

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--vvf",required=True);a=p.parse_args()
    assets=ROOT/"assets";evidence=ROOT/"evidence"
    sidecar = assets/"vvf-board.vvfs"
    if any(p.exists() or p.is_symlink() for p in (sidecar,assets/"vvf-board.png",assets/"vvf-board.vvf",evidence/"board.json")):
        raise SystemExit("Move existing generated board files before rebuilding")
    assets.mkdir(exist_ok=True);evidence.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        d=Path(work);raw=d/"board.rgbv";dec=d/"decoded.rgbv";coded=d/"board.vvf"
        header=struct.pack("<4s5I",b"RGBV",W,H,1,12,N)
        source=header+b"".join(frame(i).tobytes() for i in range(N))
        raw.write_bytes(source)
        started=time.perf_counter()
        subprocess.run([a.vvf,"encode",raw,"-o",coded,"--tiled","--no-spill","--window-frames","4","--tile-edge","64","--max-error","0","--workers","2"],check=True,stdout=subprocess.DEVNULL)
        enc=time.perf_counter()-started
        started=time.perf_counter()
        subprocess.run([a.vvf,"decode",coded,"-o",dec,"--decode-n","0","--no-afro","--workers","2","--window-frames","4"],check=True,stdout=subprocess.DEVNULL)
        elapsed=time.perf_counter()-started
        restored=dec.read_bytes()
        if restored!=source:raise ValueError("canonical VVF reconstruction differs")
        atlas=Image.new("RGB",(W*4,H*4))
        for i in range(N):
            offset=24+i*W*H*3
            img=Image.frombytes("RGB",(W,H),restored[offset:offset+W*H*3])
            atlas.paste(img,((i%4)*W,(i//4)*H))
        atlas.save(assets/"vvf-board.png",compress_level=9)
        assert Image.open(assets/"vvf-board.png").tobytes()==atlas.tobytes()
        ev={"kind":"original generated stadium screen; not captured footage","canonical_profile":"N0",
            "source_headers":"RGBV u32 little endian, 128x72 RGB8, 12 fps","frames":N,
            "columns":4,"rows":4,"frame_width":W,"frame_height":H,"playback_fps":12,
            "source_rgbv_bytes":len(source),"vvf_bytes":coded.stat().st_size,"rgbv_sha256":sha(source),
            "decoded_rgbv_sha256":sha(restored),"vvf_sha256":sha(coded.read_bytes()),
            "atlas_png_bytes":(assets/"vvf-board.png").stat().st_size,"encode_seconds":enc,
            "decode_seconds":elapsed,"same_bytes":True,
            "boundary":"Browser uploads the decoded PNG atlas; it does not decode VVF live."}
        (assets/"vvf-board.vvf").write_bytes(coded.read_bytes())
        # Authored flat board, 22 metres behind the display plane. No depth
        # estimator is involved. The optional official decoder verifies it.
        depth = struct.pack("<H",22000)*(W*H*N)
        raw_depth = d/"board.u16"
        raw_depth.write_bytes(depth)
        subprocess.run([a.vvf,"spatial-pack",coded,raw_depth,sidecar],
                       check=True,stdout=subprocess.DEVNULL)
        ev["sidecar_bytes"]=sidecar.stat().st_size
        ev["depth_sha256"]=sha(depth)
        (evidence/"board.json").write_text(json.dumps(ev,indent=2)+"\n")
        print(json.dumps(ev,indent=2))

if __name__=="__main__":main()
