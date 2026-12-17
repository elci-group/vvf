"""Three-point editorial oracle and runtime boundary regression."""
import os
from pathlib import Path
import random
import subprocess
import tempfile
import unittest

from professional import Workspace
from studio import Codec, Project, StudioError, Video

class EditorialTests(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name)
        self.p=Project(self.root/"p",create=True)
        self.addCleanup(self.p.close)
        self.n=0
        self.a=self.asset("Base",list(range(1,11)))
        self.b=self.asset("Source",list(range(20,28)))
        self.c=self.asset("Layer",list(range(50,58)))

    def asset(self,label,values,w=1):
        f=self.root/(label+".rgbv")
        f.write_bytes(Video(w,1,1,24,len(values)).header()+bytes(v for x in values for v in [x]*3*w))
        return self.p.import_rgbv(f)

    def edit(self,op,**kw):
        self.n+=1
        return self.p.command({"op":op,**kw},self.p.state()["revision"],str(self.n))

    def append(self,a,i,o):
        return self.edit("append",asset=a,**{"in":i,"out":o})

    def place(self,a,i,o,track,at):
        return self.edit("place",asset=a,track=track,at=at,**{"in":i,"out":o})

    def selection(self,op,point,i,o,asset=None):
        return self.edit(op,asset=asset or self.b,at=point,**{"in":i,"out":o})

    def pixels(self):
        _,n=self.p.validate(self.p.state()["graph"])
        return [self.p.frame(i)[1][0] for i in range(n)]

    def test_ripple_preserves_composite_before_and_after_insert(self):
        self.append(self.a,0,3);self.append(self.a,3,10)
        self.place(self.c,1,7,1,1)
        self.place(self.c,3,7,2,7)
        before=self.p.state()
        old=self.pixels()
        self.selection("insert-range",3,2,5)
        self.assertEqual(self.pixels(),old[:3]+[22,23,24]+old[3:])
        self.assertEqual(self.p.state()["revision"],before["revision"]+1)
        self.edit("undo")
        self.assertEqual(self.p.state()["graph"],before["graph"])
        self.edit("redo")
        self.assertEqual(self.pixels(),old[:3]+[22,23,24]+old[3:])

    def test_overwrite_unchanged_layers_and_end_extension(self):
        self.append(self.a,0,10)
        self.place(self.c,0,2,1,4)
        layers=self.p.state()["graph"]["layers"]
        self.selection("overwrite-range",3,0,4)
        self.assertEqual(self.pixels(),[1,2,3,20,50,51,23,8,9,10])
        self.assertEqual(self.p.state()["graph"]["layers"],layers)
        self.selection("overwrite-range",9,0,3)
        self.assertEqual(self.pixels()[-4:],[9,20,21,22])

    def test_insertion_empty_end_boundaries_and_invalid_without_revision(self):
        self.selection("insert-range",0,7,8)
        self.selection("insert-range",1,6,7)
        self.assertEqual(self.pixels(),[27,26])
        bad=self.asset("Bad dimensions",[100],w=2)
        snap=self.p.state()
        for args in ((3,0,1,None),(0,2,2,None),(0,7,9,None),(0,0,1,bad)):
            with self.assertRaises(StudioError):
                self.selection("insert-range",*args)
            self.assertEqual(snap,self.p.state())

    def test_property_oracle_for_repeated_base_operations(self):
        rng=random.Random(480)
        expected=[]
        for _ in range(150):
            at=rng.randint(0,len(expected))
            i=rng.randrange(8); j=rng.randint(i+1,8)
            src=list(range(20+i,20+j))
            op=rng.choice(["insert-range","overwrite-range"])
            self.selection(op,at,i,j)
            end=at if op=="insert-range" else at+len(src)
            expected=expected[:at]+src+expected[end:]
            g=self.p.state()["graph"]
            colors={self.a:list(range(1,11)),self.b:list(range(20,28))}
            self.assertEqual([x for c in g["clips"] for x in colors[c["asset"]][c["in"]:c["out"]]],expected)
        self.assertEqual(self.pixels(),expected)

    def test_source_frame_independent_and_asset_mutation_detected_on_cached_read(self):
        self.append(self.a,0,10)
        self.assertEqual(self.p.frame(0)[1],b"\1\1\1")
        self.assertEqual(self.p.source_frame(self.b,7)[1],bytes([27]*3))
        workspace=Workspace(self.p.root)
        self.assertTrue(workspace.source_frame(self.b,5).startswith(b"\x89PNG"))
        p=self.p.asset_path(self.b)
        b=bytearray(p.read_bytes());b[-1]^=1;p.write_bytes(b)
        with self.assertRaisesRegex(StudioError,"hash mismatch"):
            workspace.source_frame(self.b,5)

    @unittest.skipUnless(os.environ.get("VVF_STUDIO_TEST_VVF"),"native VVF required")
    def test_source_vvf_native_exact_range(self):
        cli=Codec(os.environ["VVF_STUDIO_TEST_VVF"])
        source=self.root/"native.rgbv"
        raw=b"".join(bytes([x])*12 for x in [9,52,95,31])
        source.write_bytes(Video(2,2,1,24,4).header()+raw)
        encoded=self.root/"native.vvf"
        subprocess.run([cli.executable,"encode",str(source),"-o",str(encoded),"--tiled",
                        "--max-error","0"],capture_output=True,check=True)
        a=cli.import_vvf(self.p,encoded)
        self.assertEqual(self.p.asset_path(a).suffix,".vvf")
        v,pixels=self.p.source_frame(a,2)
        self.assertEqual((v.count,pixels),(4,bytes([95]*12)))
        self.assertFalse((self.p.assets/(a+".rgbv")).exists())

if __name__=="__main__":unittest.main()
