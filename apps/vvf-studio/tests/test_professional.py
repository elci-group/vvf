"""Local projection, revision isolation, exact pixels, and delivery guardrails."""
import os
from pathlib import Path
import struct
import tempfile
import time
import unittest
import zlib

from professional import Workspace, filename, load_collection, png_preview, parse_scene
from studio import Project, StudioError, Video, digest


class ProTests(unittest.TestCase):
    def test_collection(self):
        v=load_collection(goya=os.environ.get("GOYA_STUDIO_BIN"))
        self.assertEqual(set(v["nodes"]),{"library","edit","deliver","operations"})
        self.assertTrue(all(len(nodes)>28 for nodes in v["nodes"].values()))

    def test_nested_layout_and_reject_duplicate(self):
        n=parse_scene('@ontology g { @cell root { extent: (10,10,0) @cell l { position: (2,2,0); extent: (4,4,0); text: "https://local" } } }')
        self.assertEqual((n[1]["x"],n[1]["text"]),(2,"https://local"))
        with self.assertRaises(AssertionError):
            parse_scene('@ontology g { @cell x { extent: (1,1,0) } @cell x { extent: (1,1,0) } }')

    def test_path_policy(self):
        for q in ('../../master.vvf','file:///v.vvf','/v.vvf','x.vvf\n','x..vvf','.bin','a/b.vvf'):
            with self.assertRaises(StudioError): filename(q)
        self.assertEqual(filename("Final Master-N0.vvf"),"Final Master-N0.vvf")

    def test_display_pixels_not_export_transform(self):
        v=Video(3,2,1,24,1)
        data=bytes(range(18))
        png=png_preview(v,data,limit=2)
        self.assertEqual(struct.unpack(">2I",png[16:24]),(2,1))
        n=int.from_bytes(png[33:37],"big")
        self.assertEqual(zlib.decompress(png[41:41+n]),b"\0"+data[:3]+data[6:9])

    def test_stale_revisions_and_retry(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            p=Project(root/"work",create=True)
            s=root/"f.rgbv"; s.write_bytes(Video(1,1,1,24,4).header()+bytes(range(12)))
            a=p.import_rgbv(s)
            p.close()
            w=Workspace(root/"work")
            cmd={"command":{"op":"append","asset":a,"in":0,"out":4},"revision":0,"id":"o"}
            self.assertEqual(w.edit(cmd)["revision"],1)
            self.assertTrue(w.edit(cmd)["replayed"])
            with self.assertRaisesRegex(StudioError,"stale"):
                w.edit(dict(cmd,id="different"))
            self.assertTrue(w.frame(1,0).startswith(b"\x89PNG"))
            self.assertEqual(w.state()["frames"],4)
            w.edit({"command":{"op":"undo"},"revision":1,"id":"u"})
            with self.assertRaisesRegex(StudioError,"stale"): w.frame(1,0)
            self.assertEqual(w.state()["frames"],0)
            self.assertTrue(w.state()["redo"])

    @unittest.skipUnless(os.getenv("VVF_STUDIO_TEST_VVF"),"real VVF encoder required")
    def test_export_pins_revision_and_refuses_collision(self):
        with tempfile.TemporaryDirectory() as d:
            root=Path(d); p=Project(root/"work",create=True)
            s=root/"f.rgbv"; s.write_bytes(Video(8,8,1,24,4).header()+bytes(8*8*3*4))
            a=p.import_rgbv(s)
            p.command({"op":"append","asset":a,"in":0,"out":4},0,"o");p.close()
            w=Workspace(root/"work",os.environ["VVF_STUDIO_TEST_VVF"])
            ident=w.export("Rendered.vvf",1)
            w.edit({"command":{"op":"undo"},"revision":1,"id":"u"})
            end=time.monotonic()+30
            while w.jobs[ident]["status"]=="running" and time.monotonic()<end: time.sleep(.05)
            j=w.jobs[ident]
            self.assertEqual(j["status"],"verified",j)
            self.assertEqual(j["receipt"]["revision"],1)
            self.assertEqual(j["receipt"]["frames"],4)
            self.assertEqual(j["receipt"]["output_sha256"],digest(w.output/"Rendered.vvf"))
            w.edit({"command":{"op":"redo"},"revision":2,"id":"r"})
            with self.assertRaisesRegex(StudioError,"already exists"):w.export("Rendered.vvf",3)

if __name__=="__main__":unittest.main()
