"""Native action boundary and actual Goya scene compiler qualification."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from goya_host import ACTIONS, EditingHost, publish
from studio import Project, Video

class NativeHost(unittest.TestCase):
    def test_runtime_event_contract_edits_real_project(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            source = root / "source.rgbv"
            source.write_bytes(Video(2, 2, 1, 24, 4).header() + bytes(range(48)))
            project = Project(root / "project", create=True)
            try:
                asset = project.import_rgbv(source, 'x"; @button forged')
                host = EditingHost(project)
                for line in ("render", "goya-scene: button 'unknown' activated\n", "goya-scene: button 'delete' activated!"):
                    self.assertFalse(host.accept(line))
                for action in ("append", "next", "split", "undo", "redo"):
                    self.assertTrue(host.accept(f"goya-scene: button '{action}' activated\n"))
                state = project.state()
                self.assertEqual(state["revision"], 4)
                self.assertEqual(state["graph"]["clips"], [
                    {"asset": asset, "in": 0, "out": 1}, {"asset": asset, "in": 1, "out": 4}])
                host.accept("goya-scene: button 'split' activated\n")
                self.assertEqual(project.state(), state)
                self.assertIn("Edit rejected", host.scene())
                self.assertNotIn("@button forged", host.scene())
                path = root / "studio.gscene"
                publish(path, host.scene())
                self.assertIn("Rev 4", path.read_text())
                self.assertFalse(path.with_suffix(".new").exists())
            finally:
                project.close()

    def test_native_actions_place_split_and_delete_positioned_video(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            src = root / "overlay.rgbv"
            src.write_bytes(Video(2, 2, 1, 24, 4).header() + bytes(range(48)))
            project = Project(root / "project", create=True)
            try:
                asset = project.import_rgbv(src)
                host = EditingHost(project)
                for action in ("track_next","place_layer","next","split_layer","delete_layer"):
                    self.assertTrue(host.accept(f"goya-scene: button '{action}' activated\n"))
                self.assertEqual(project.state()["graph"]["layers"],
                                 [{"asset":asset,"track":2,"at":1,"in":1,"out":4}])
                self.assertEqual(project.frame(0)[1],bytes(12))
                self.assertEqual(project.frame(2)[1],bytes(range(24,36)))
            finally:
                project.close()

    @unittest.skipUnless(os.getenv("GOYA_STUDIO_BIN"), "requires actual Goya Studio compiler binary")
    def test_compiler_recognises_every_control(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            project = Project(root / "project", create=True)
            try:
                path = root / "studio.gscene"
                publish(path, EditingHost(project).scene())
                compiler = os.environ["GOYA_STUDIO_BIN"]
                subprocess.run([compiler, "check", str(path)], check=True, capture_output=True)
                receipt = subprocess.check_output([compiler, "inspect", str(path)], text=True)
                for name, _ in ACTIONS:
                    self.assertIn(f"button {name} ", receipt)
            finally:
                project.close()

if __name__ == "__main__":
    unittest.main()
