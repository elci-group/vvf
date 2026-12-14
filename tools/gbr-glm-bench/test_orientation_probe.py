import unittest

from orientation_probe import region_task, stitch_pixels


class OrientationTests(unittest.TestCase):
    def parent(self):
        return {"id":"full","width":4,"height":4,"frames":1,"gates":list(range(16))}

    def test_vertical_crop_preserves_global_columns(self):
        task,x0,y0=region_task(self.parent(),"vertical",2,1)
        self.assertEqual((task['width'],task['height'],x0,y0),(2,4,2,0))
        self.assertEqual(task['gates'],[2,3,6,7,10,11,14,15])

    def test_both_orientations_stitch_to_identical_global_row_order(self):
        for orientation in ('horizontal','vertical'):
            regions=[]
            for part in range(2):
                task,x0,y0=region_task(self.parent(),orientation,2,part)
                expanded={k:task[k] for k in ('width','height','frames')}
                expanded['result']={'type':'r0','pixels':[[v,0,0] for v in task['gates']]}
                regions.append({'x0':x0,'y0':y0,'expanded':expanded})
            joined=stitch_pixels(self.parent(),list(reversed(regions)))
            self.assertEqual(joined['result']['pixels'],[[v,0,0] for v in range(16)])

    def test_incomplete_overlap_and_out_of_bounds_are_rejected(self):
        block={'x0':0,'y0':0,'expanded':{'width':2,'height':4,'frames':1,
               'result':{'type':'r0','pixels':[[0,0,0]]*8}}}
        for regions in ([block],[block,block],[dict(block,x0=-1)]):
            with self.assertRaises(ValueError):
                stitch_pixels(self.parent(),regions)
