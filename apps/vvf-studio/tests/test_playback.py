from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from studio import Project, StudioError, Video
from studio_playback import TimelinePlayback


class PlaybackTests(unittest.TestCase):
    def test_revision_composite_gaps_and_mutation(self):
        with TemporaryDirectory() as d:
            path = Path(d)
            p = Project(path/"edit", create=True)
            try:
                a = path/"a.rgbv"
                a.write_bytes(Video(2,2,1,24,6).header()+bytes(range(72)))
                src=p.import_rgbv(a)
                p.command({"op":"append","asset":src,"in":1,"out":4},0,"base")
                p.command({"op":"place","asset":src,"in":0,"out":2,"track":1,"at":2},1,"overlay")
                p.command({"op":"place","asset":src,"in":3,"out":4,"track":1,"at":5},2,"gap")
                snapshot = TimelinePlayback(p)
                expected = [p.frame(i)[1] for i in range(6)]
                self.assertEqual(expected[4],bytes(12))
                p.command({"op":"undo"},3,"later-revision")
                self.assertEqual(snapshot.revision,3)
                self.assertEqual([f for _,g in snapshot.batches(1,6,2) for f in g],expected[1:])
                with p.asset_path(src).open("r+b") as changed:
                    changed.seek(25)
                    changed.write(b"!")
                with self.assertRaisesRegex(StudioError,"source changed"):
                    list(snapshot.batches())
            finally:
                p.close()


if __name__ == "__main__":
    unittest.main()
