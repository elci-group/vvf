#!/usr/bin/env python3
"""Local working presenter for the Astra-authored VVF Studio GScene collection."""
import argparse
import contextlib
from collections import deque
from http.cookies import SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import struct
import subprocess
import tempfile
import threading
from urllib.parse import parse_qs, unquote, urlsplit
import zlib

from studio import (Codec, HEADER, MAX_ASSET, Project, StudioError, Video,
                    require)
from studio_media import ALLOWED, ingest
from studio_audio import audio_path
from studio_range import RangeError

ROOT = Path(__file__).resolve().parent
FILENAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9 ._-]{0,95}\.(vvf|mp4|zip)\Z")
ID = r'[a-z][a-z0-9_]*'
SCENE = re.compile(r'(@ontology|@cell|@button|@input)|("(?:[^"\\]|\\.)*")|(#\w+)|([{}])|([^\s{}"]+)')
POS = r'\(([-\d.]+),\s*([-\d.]+),\s*[-\d.]+\s*\)'
MUTATIONS = {"undo", "redo", "append", "place", "move-layer", "trim-layer",
             "delete-layer", "split-layer", "split", "delete", "trim", "insert-range", "overwrite-range"}


def parse_scene(src):
    """Restricted GScene projection adapter. Compiler check remains mandatory."""
    # Match strings before comments to preserve literal URL-like text.
    src = re.sub(r'("(?:[^"\\]|\\.)*")|//[^\n]*', lambda m: m[1] or "", src)
    tokens = [m.group() for m in SCENE.finditer(src)]
    idx, nodes, seen = 0, [], set()

    def take():
        nonlocal idx
        value = tokens[idx]
        idx += 1
        return value

    def walk(px=0, py=0, depth=0):
        kind, ident, start = take(), take(), take()
        assert re.fullmatch(ID, ident) and start == "{"
        assert ident not in seen and kind in {"@ontology","@cell","@button","@input"}
        seen.add(ident)
        props = []
        while tokens[idx] not in {"@cell","@button","@input","}"}:
            props.append(take())
        raw = " ".join(props)

        def get(prop, pattern, default=None):
            m = re.search(r'(?:^|[ ;])'+prop+r'\s*:\s*('+pattern+')', raw)
            return m[1] if m else default

        def pair(prop):
            v = get(prop, POS)
            return [float(a) for a in re.findall(r"[-\d.]+", v)[:2]] if v else [0,0]

        x, y = pair("position")
        x, y = px+x, py+y
        width, height = pair("extent")
        color = r'#[A-Fa-f0-9]{6}'
        own = dict(kind=kind[1:], id=ident, x=x, y=y, w=width, h=height, depth=depth,
                   text=json.loads(get("text", r'"(?:[^"\\]|\\.)*"', '""')),
                   size=float(get("text-size",r'[\d.]+','14')),
                   fill=get("fill",color), ink=get("text-color",color), stroke=get("stroke",color),
                   align=get("text-anchor",r'[a-z]+','start'))
        if kind!="@ontology":
            assert width>0 and height>0, f"{ident}: layout must have nonzero extent"
            nodes.append(own)
        while tokens[idx]!="}":
            walk(x,y,depth+1)
        take()

    walk()
    assert idx==len(tokens)
    return nodes


def load_collection(root=ROOT, goya=None):
    config=json.loads((root/"collection.ggm.json").read_text())
    assert config["schema"]=="goya.studio.ggm/1"
    names={}
    for key,path in config["scenes"].items():
        assert key in ("library","edit","deliver","operations")
        file=root/path
        if goya:
            compiled=subprocess.run([goya,"check",str(file)],capture_output=True,text=True,timeout=15)
            require(compiled.returncode==0, f"Goya rejected {path}: {compiled.stderr.strip()}")
        nodes=parse_scene(file.read_text())
        by_id={n["id"]:n for n in nodes}
        for nav in config["scenes"]:
            assert by_id[f"nav_{nav}"]["kind"]=="button", f"{key}: missing workspace navigation"
        for slot in config["required"][key]:
            assert slot in by_id, f"{key}: required slot {slot} missing"
        for n in nodes:
            assert n["x"]>=0 and n["y"]>=0 and n["x"]+n["w"]<=config["width"]+.01 and n["y"]+n["h"]<=config["height"]+.01, n
            if n["kind"]=="button":
                assert n["id"] in config["actions"], f"{key}: unbound action {n['id']}"
        names[key]=nodes
    return {**config,"nodes":names}


def filename(value):
    require(isinstance(value,str) and value==value.strip() and FILENAME.fullmatch(value)
            and ".." not in value, "Choose a local filename ending in .vvf, .mp4 or .zip")
    return value


def png_preview(video,rgb,limit=768):
    divisor=max(1, (max(video.width,video.height)+limit-1)//limit)
    w=(video.width+divisor-1)//divisor
    h=(video.height+divisor-1)//divisor
    x_stop=video.width*3
    src=memoryview(rgb)
    rows=bytearray()
    for y in range(0,video.height,divisor):
        row=src[y*x_stop:(y+1)*x_stop]
        rows.append(0)
        if divisor==1:
            rows.extend(row)
        else:
            packed=bytearray(w*3)
            for c in range(3):
                packed[c::3]=row[c::divisor*3].tobytes()
            rows.extend(packed)
    def chunk(kind,payload):
        return struct.pack(">I",len(payload))+kind+payload+struct.pack(">I",zlib.crc32(kind+payload))
    return b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">2I5B",w,h,8,2,0,0,0))+chunk(b"IDAT",zlib.compress(rows,2))+chunk(b"IEND",b"")


class Workspace:
    def __init__(self, root, codec=None):
        self.root=Path(root).resolve()
        self.codec=Codec(codec) if codec else None
        self.output=self.root/"deliverables"
        self.output.mkdir(mode=0o700,exist_ok=True)
        require(self.output.is_dir() and not self.output.is_symlink(),"Unsafe output directory")
        self.lock=threading.RLock()
        self.decode_slots=threading.BoundedSemaphore(1)
        self.source_slot=threading.BoundedSemaphore(1)
        self.source_cache=None
        self.jobs={}
        self.recent=deque(maxlen=16)
        self.cache=None
        self.ingesting=False
        self.proxy_store=None
        self.proxy_thread=None
        self.proxy=None
        self.proxy_running=False

    def close(self):
        if self.proxy_thread: self.proxy_thread.join()
        if self.proxy_store: self.proxy_store.cleanup()


    @contextlib.contextmanager
    def project(self):
        p=Project(self.root,vvf=self.codec.executable if self.codec else None)
        try: yield p
        finally: p.close()

    def state(self):
        with self.lock, self.project() as p:
            p.db.execute("BEGIN")
            state=p.state()
            fmt,total=p.validate(state["graph"])
            assets=p.list_assets()
            for a in assets:
                try: a["representation"]=p.asset_path(a["id"]).suffix[1:].upper()
                except StudioError: a["representation"]="OFFLINE"
                a["audio"]=audio_path(p,a["id"]) is not None
            undo=state["cursor"]>0
            redo=p.db.execute("SELECT 1 FROM states WHERE pos>?",(state["cursor"],)).fetchone() is not None
            jobs=[dict(j) for j in self.jobs.values()]
            p.db.execute("COMMIT")
            return {**state,"frames":total,"format":fmt,"assets":assets,"undo":undo,"redo":redo,
                    "project":self.root.name,"jobs":jobs,"recent":list(self.recent),
                    "codec":self.codec is not None,"ingesting":self.ingesting,
                    "proxy":dict(self.proxy) if self.proxy and self.proxy["revision"]==state["revision"]
                    else None,"proxy_running":self.proxy_running}

    def edit(self, body):
        require(set(body)=={"command","revision","id"}, "Unsupported command envelope")
        cmd=body["command"]
        require(isinstance(cmd,dict) and isinstance(cmd.get("op"),str)
                and cmd["op"] in MUTATIONS,"Unsupported operation")
        with self.lock, self.project() as p:
            receipt=p.command(cmd,body["revision"],body["id"])
            if not receipt["replayed"]:
                self.recent.appendleft(f"r{receipt['revision']} · {cmd['op']}")
            return receipt

    def frame(self,revision,tick):
        key=revision,tick
        with self.lock,self.project() as p:
            require(p.state()["revision"]==revision,"stale revision")
            if self.cache and self.cache[0]==key:
                return self.cache[1]
        require(self.decode_slots.acquire(blocking=False),"Preview worker busy; retry")
        try:
            with self.project() as p:
                p.db.execute("BEGIN")
                require(p.state()["revision"]==revision,"stale revision")
                video,rgb=p.frame(tick)
                p.db.execute("COMMIT")
            png=png_preview(video,rgb)
            with self.lock:
                self.cache=key,png
            return png
        finally: self.decode_slots.release()

    def source_frame(self, asset, tick):
        # Keyed by immutable source, not by program revision. A cache hit
        # still verifies identity so an out-of-band change never looks healthy.
        require(self.source_slot.acquire(blocking=False),"Source preview worker busy; retry")
        try:
            with self.project() as p:
                key=asset,tick
                if self.source_cache and self.source_cache[0]==key:
                    p.checked_path(asset)
                    return self.source_cache[1]
                video,rgb=p.source_frame(asset,tick)
            png=png_preview(video,rgb)
            self.source_cache=key,png
            return png
        finally:
            self.source_slot.release()

    def import_file(self, path, label, fps, discard):
        with self.project() as p:
            suff=path.suffix.lower()
            if suff in ALLOWED:
                ident=ingest(p,path,fps,discard,Video,require,MAX_ASSET,HEADER.size)["asset"]
            elif suff==".vvf":
                require(self.codec is not None,"VVF codec unavailable")
                ident=self.codec.import_vvf(p,path)
            elif suff==".rgbv":
                ident=p.import_rgbv(path,label)
            else: raise StudioError("Unsupported media extension")
        with self.lock:
            self.recent.appendleft(f"Imported {label}")
        return ident

    def reserve_ingest(self):
        with self.lock:
            require(not self.ingesting,"Import already running")
            self.ingesting=True

    def release_ingest(self):
        with self.lock: self.ingesting=False

    def start_proxy(self,revision):
        from studio_delivery import MAX_PROXY_WORK, export_mp4
        with self.lock,self.project() as p:
            snap=p.state()
            require(type(revision) is int and snap["revision"]==revision,"stale revision")
            fmt,count=p.validate(snap["graph"])
            require(fmt is not None and 0<count and count*fmt[2] <= 30*fmt[3],
                    "Audible preview currently supports up to 30 seconds; trim the sequence first")
            require(count*fmt[0]*fmt[1]*3<=MAX_PROXY_WORK,
                    "Preview source budget exceeded: use a shorter or smaller sequence")
            if self.proxy and self.proxy["revision"]==revision and self.proxy["status"] in {"ready","running"}:
                return dict(self.proxy)
            require(not self.proxy_running,"Preview worker busy; retry")
            self.proxy_running=True
            if self.proxy_store is None:
                self.proxy_store=tempfile.TemporaryDirectory(dir=self.root,prefix=".studio-preview-")
            directory=Path(self.proxy_store.name)
            for stale in directory.glob("r*.mp4"):
                stale.unlink()
            target=directory/f"r{revision}.mp4"
            self.proxy={"revision":revision,"status":"running"}
        def build():
            try:
                from time import monotonic
                started=monotonic()
                with self.project() as p:
                    result=export_mp4(p,target,snapshot=snap,proxy=True,
                                      cancelled=lambda: p.state()["revision"]!=revision)
                update={"revision":revision,"status":"ready","frames":result["frames"],
                        "bytes":result["bytes"],"prepare_seconds":monotonic()-started}
            except (ValueError,OSError,subprocess.SubprocessError) as e:
                target.unlink(missing_ok=True)
                update={"revision":revision,"status":"failed","error":str(e)[:400]}
            with self.lock:
                self.proxy=update
                self.proxy_running=False
        self.proxy_thread=threading.Thread(target=build,daemon=False)
        self.proxy_thread.start()
        return dict(self.proxy)

    @contextlib.contextmanager
    def open_proxy(self,revision):
        with self.lock,self.project() as p:
            require(p.state()["revision"]==revision,"stale revision")
            require(self.proxy and self.proxy["revision"]==revision and self.proxy["status"]=="ready",
                    "Preview not ready")
            target=Path(self.proxy_store.name)/f"r{revision}.mp4"
            require(target.is_file() and not target.is_symlink(),"Preview unavailable")
            media=target.open("rb")
        try: yield media
        finally: media.close()

    def export(self,value,revision):
        name=filename(value)
        kind=Path(name).suffix.lower()
        require(kind==".mp4" or self.codec is not None,"VVF codec unavailable")
        with self.lock,self.project() as p:
            snap=p.state()
            require(type(revision) is int and snap["revision"]==revision,"stale revision")
            require(p.validate(snap["graph"])[1]>0,"Add clips before exporting")
            require(not any(j["status"]=="running" for j in self.jobs.values()),"Another export is running")
            require(len(self.jobs)<64,"Session job limit (64) reached")
            target=self.output/name
            require(not os.path.lexists(target),"That output already exists")
            job_id=secrets.token_hex(8)
            self.jobs[job_id]={"id":job_id,"status":"running","name":name,"revision":revision}
            self.recent.appendleft(f"r{revision} · export started")
        def render():
            try:
                with self.project() as p:
                    if kind==".vvf":
                        receipt=self.codec.export(p,target,snapshot=snap)
                    else:
                        from studio_delivery import export_master, export_mp4
                        receipt=(export_mp4(p,target,snapshot=snap) if kind==".mp4"
                                 else export_master(p,self.codec,target,snapshot=snap))
                update={"status":"verified","receipt":receipt}
            except (StudioError,RangeError,ValueError,OSError,subprocess.SubprocessError) as e:
                update={"status":"failed","error":str(e)[:400]}
            with self.lock:
                self.jobs[job_id].update(update)
                self.recent.appendleft(f"r{revision} · export {update['status']}")
        threading.Thread(target=render,daemon=False).start()
        return job_id


def make_server(work, collection, port):
    token=secrets.token_urlsafe(32)
    class Handler(BaseHTTPRequestHandler):
        server_version="VVFStudioLocal"
        def reply(self,status,data,typ=None,extra=None):
            if not isinstance(data,bytes):
                data=json.dumps(data,ensure_ascii=False).encode()
                typ=typ or "application/json; charset=utf-8"
            self.send_response(status)
            for k,v in {"Content-Type":typ or "application/octet-stream","Content-Length":str(len(data)),
                        "Cache-Control":"no-store","X-Content-Type-Options":"nosniff",
                        "Referrer-Policy":"no-referrer","Cross-Origin-Resource-Policy":"same-origin",
                        "Content-Security-Policy":"default-src 'self'; base-uri 'none'; frame-ancestors 'none'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:",
                        **(extra or {})}.items(): self.send_header(k,v)
            self.end_headers()
            if data: self.wfile.write(data)
        def allowed(self,mutate=False):
            expected=f"127.0.0.1:{self.server.server_port}"
            require(self.headers.get("Host")==expected,"Unrecognised local host")
            origin=self.headers.get("Origin")
            require(not origin or origin==f"http://{expected}","Wrong Origin")
            if mutate:
                cookie=SimpleCookie(self.headers.get("Cookie","")).get("studio")
                require(cookie is not None and secrets.compare_digest(cookie.value,token)
                        and secrets.compare_digest(self.headers.get("X-Studio-Token",""),token),"Session token required")
        def send_proxy(self,revision):
            cookie=SimpleCookie(self.headers.get("Cookie","")).get("studio")
            require(cookie and secrets.compare_digest(cookie.value,token),"Session cookie required")
            with work.open_proxy(revision) as f:
                size=os.fstat(f.fileno()).st_size
                lo,hi,status=0,size-1,200
                value=self.headers.get("Range")
                if value:
                    q=re.fullmatch(r"bytes=(\d{0,16})-(\d{0,16})",value)
                    if q and (q[1] or q[2]):
                        if q[1]:
                            lo=int(q[1]); hi=min(size-1,int(q[2])) if q[2] else size-1
                        else:
                            lo=max(0,size-int(q[2]))
                    if not q or not (q[1] or q[2]) or not 0<=lo<=hi<size:
                        self.reply(416,b"",extra={"Content-Range":f"bytes */{size}"})
                        return
                    status=206
                self.send_response(status)
                self.send_header("Content-Type","video/mp4")
                self.send_header("Content-Length",str(hi-lo+1))
                self.send_header("Accept-Ranges","bytes")
                self.send_header("Cache-Control","no-store")
                self.send_header("X-Content-Type-Options","nosniff")
                self.send_header("Cross-Origin-Resource-Policy","same-origin")
                if status==206:
                    self.send_header("Content-Range",f"bytes {lo}-{hi}/{size}")
                self.end_headers()
                f.seek(lo)
                remain=hi-lo+1
                while remain:
                    b=f.read(min(1024*1024,remain))
                    if not b: break
                    self.wfile.write(b);remain-=len(b)

        def setup(self):
            super().setup()
            self.connection.settimeout(35)
        def read_json(self):
            length=int(self.headers.get("Content-Length",0))
            require(0<length<=16*1024 and self.headers.get("Content-Type","").split(";")[0]=="application/json","Invalid JSON request")
            v=json.loads(self.rfile.read(length))
            require(isinstance(v,dict),"Expected a JSON object")
            return v
        def do_GET(self):
            try:
                self.allowed()
                parsed=urlsplit(self.path)
                if parsed.path=="/":
                    html=(ROOT/"presenter.html").read_text().replace("STUDIO_SESSION_TOKEN",token)
                    self.reply(200,html.encode(),"text/html; charset=utf-8",
                               {"Set-Cookie":f"studio={token}; HttpOnly; SameSite=Strict; Path=/"})
                elif parsed.path in {"/presenter.js","/presenter.css"}:
                    self.reply(200,(ROOT/parsed.path[1:]).read_bytes(),
                               "text/javascript" if parsed.path.endswith(".js") else "text/css")
                elif parsed.path=="/collection": self.reply(200,collection)
                elif parsed.path=="/state": self.reply(200,work.state())
                elif parsed.path=="/frame":
                    q=parse_qs(parsed.query,max_num_fields=4)
                    require(set(q)=={"revision","tick"} and all(len(a)==1 for a in q.values()),"Invalid frame request")
                    self.reply(200,work.frame(int(q["revision"][0]),int(q["tick"][0])),"image/png")
                elif parsed.path=="/source-frame":
                    q=parse_qs(parsed.query,max_num_fields=4)
                    require(set(q)=={"asset","tick"} and all(len(a)==1 for a in q.values()),"Invalid source request")
                    self.reply(200,work.source_frame(q["asset"][0],int(q["tick"][0])),"image/png")
                elif parsed.path=="/proxy-media":
                    q=parse_qs(parsed.query,max_num_fields=1)
                    require(set(q)=={"revision"} and len(q["revision"])==1,"Invalid proxy request")
                    self.send_proxy(int(q["revision"][0]))
                elif parsed.path=="/download":
                    q=parse_qs(parsed.query,max_num_fields=1)
                    ident=q.get("job",[""])[0]
                    with work.lock:
                        job=work.jobs.get(ident)
                        require(job and job["status"]=="verified","Verified output unavailable")
                        name=filename(job["name"])
                    f=work.output/name
                    require(f.is_file() and not f.is_symlink(),"Output unavailable")
                    from studio import digest
                    require(digest(f)==job["receipt"]["output_sha256"],"Output changed after verification")
                    self.send_response(200)
                    self.send_header("Content-Type","application/octet-stream")
                    self.send_header("Content-Length",str(f.stat().st_size))
                    self.send_header("Content-Disposition",f'attachment; filename="{name}"')
                    self.send_header("Cache-Control","no-store")
                    self.end_headers()
                    with f.open("rb") as stream:
                        while block:=stream.read(1024*1024): self.wfile.write(block)
                else: self.reply(404,{"error":"Unknown route"})
            except (StudioError,RangeError,ValueError,KeyError,OSError,subprocess.SubprocessError) as e:
                if isinstance(e,(BrokenPipeError,ConnectionResetError)): return
                self.reply(409 if ("stale" in str(e) or "busy" in str(e)) else 400,{"error":str(e)[:400]})
        def do_POST(self):
            try:
                self.allowed(True)
                if self.path=="/edit": self.reply(200,work.edit(self.read_json()))
                elif self.path=="/proxy":
                    q=self.read_json()
                    require(set(q)=={"revision"},"Invalid proxy request")
                    self.reply(202,work.start_proxy(q["revision"]))
                elif self.path=="/export":
                    q=self.read_json()
                    self.reply(202,{"job":work.export(q["name"],q["revision"])})
                elif self.path=="/import":
                    label=unquote(self.headers.get("X-File-Name",""),errors="strict")
                    require(0<len(label)<=160 and label not in {".",".."} and
                            not any(c in label for c in "/\\\n\r\0"),"Invalid local file name")
                    length=int(self.headers.get("Content-Length",0))
                    require(0<length<=64*1024*1024,"Browser preview import limit: 64 MiB")
                    work.reserve_ingest()
                    try:
                        with tempfile.TemporaryDirectory(dir=work.root,prefix=".studio-ui-input-") as d:
                            file=Path(d)/label
                            with file.open("xb") as out:
                                while length:
                                    b=self.rfile.read(min(1024*1024,length))
                                    require(b,"Incomplete upload");out.write(b);length-=len(b)
                            result=work.import_file(file,label,self.headers.get("X-Frame-Rate","24"),
                                                    self.headers.get("X-Discard-Audio")=="yes")
                        self.reply(200,{"asset":result})
                    finally: work.release_ingest()
                else: self.reply(404,{"error":"Unknown route"})
            except (StudioError,RangeError,ValueError,KeyError,OSError,subprocess.SubprocessError) as e:
                if isinstance(e,(BrokenPipeError,ConnectionResetError)): return
                self.reply(409 if "stale" in str(e) else 400,{"error":str(e)[:400]})
        def log_message(self,*args):
            pass
    return ThreadingHTTPServer(("127.0.0.1",port),Handler)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("project",type=Path,nargs="?")
    p.add_argument("--create",action="store_true")
    p.add_argument("--codec")
    p.add_argument("--goya",required=True,help="goya-studio compiler executable")
    p.add_argument("--check",action="store_true")
    p.add_argument("--port",type=int,default=0)
    args=p.parse_args()
    scenes=load_collection(goya=args.goya)
    if args.check:
        print(f"Goya validated {len(scenes['nodes'])} scenes"); return
    if not args.project: p.error("project is required")
    if args.create: Project(args.project,create=True).close()
    work=Workspace(args.project,args.codec)
    s=make_server(work,scenes,args.port)
    print(f"http://127.0.0.1:{s.server_port}",flush=True)
    try: s.serve_forever()
    except KeyboardInterrupt: pass
    finally:
        s.server_close()
        work.close()

if __name__=="__main__":
    main()
