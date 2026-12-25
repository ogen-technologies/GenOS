import sys
from pathlib import Path
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import gpu_materials_check as materials
from gpu_fragment_reference import Fragment
import port


class PairedGlass(unittest.TestCase):
    def test_composed_content_keeps_filtered_transmission_and_refracts_that_source(self):
        shader = Fragment((port.ROOT / 'kernel/src/drivers/shaders/glass.frag.tgsi').read_text())
        inputs = materials.inputs(1, 6, 9)
        inputs[0] = (.5, .5, 0., 1.)
        inputs[1] = (0., 0., 128., 128.)
        inputs[2] = (0., 0., 0., 1.)
        inputs[4] = (32., 6963 / 256, 16., .85)
        inputs[5] = (56 / 255, 1., 0., 0.)
        inputs[6] = (0., 0., 128., 128.)
        reads = [[], []]

        def sharp(u, v):
            reads[0].append((u, v))
            return (1., 1., 1., 1.)

        def filtered(u, v):
            reads[1].append((u, v))
            return (u, v, .5, 1.)

        center = shader.evaluate(inputs, [(1., 0., 0., 0.)], (sharp, filtered))
        self.assertEqual(reads[0], [])
        self.assertEqual(reads[1], [(.5, .5)])
        self.assertEqual(center[:3], (.5 * (1 - 56 / 255),) * 3)
        inputs[0] = (.5, 12.5 / 128, 0., 1.)
        reads[0].clear()
        reads[1].clear()
        rim = shader.evaluate(inputs, [(1., 0., 0., 0.)], (sharp, filtered))
        self.assertEqual(len(reads[0]), 1, 'sharp source is only a rim reflection')
        self.assertEqual(len(reads[1]), 1)
        self.assertGreater(reads[1][0][1], 12.5 / 128, 'filtered transmission is refracted')
        inputs[4] = (32., 0., 16., 0.)
        flat = shader.evaluate(inputs, [(1., 0., 0., 0.)], (sharp, filtered))
        self.assertNotEqual(flat, rim)

    def test_wider_crown_refracts_beyond_twelve_pixels_and_keeps_the_center_flat(self):
        shader=Fragment((port.ROOT/'kernel/src/drivers/shaders/glass.frag.tgsi').read_text())
        sample=lambda u,v:(u,v,.5,1.)
        inputs=materials.inputs(1,6,9)
        inputs[0]=(.5,12.5/64,0.,1.)
        inputs[1]=(0.,0.,64.,64.)
        inputs[2]=(0.,0.,0.,1.)
        inputs[4]=(32.,6963/256,16.,.85)
        inputs[5]=(0.,0.,0.,0.)
        inputs[6]=(0.,0.,64.,64.)
        refracted=shader.evaluate(inputs,[(1.,0.,0.,0.)],(sample,sample))
        self.assertGreater(refracted[1],12.5/64)
        inputs[0]=(.5,.5,0.,1.)
        self.assertEqual(shader.evaluate(inputs,[(1.,0.,0.,0.)],(sample,sample)),(.5,.5,.5,1.))
        inputs[0]=(.5,12.5/64,0.,1.)
        inputs[4]=(32.,0.,16.,0.)
        self.assertEqual(shader.evaluate(inputs,[(1.,0.,0.,0.)],(sample,sample)),(.5,12.5/64,.5,1.))

    def test_transmission_endpoints_mix_and_rim_reads_have_fixed_bounds(self):
        shader=Fragment((port.ROOT/'kernel/src/drivers/shaders/glass.frag.tgsi').read_text())
        for roughness in (0.,24/255,96/255,160/255,1.):
            counts=[0,0]
            def sharp(u,v):
                counts[0]+=1
                return (1.,0.,0.,1.)
            def filtered(u,v):
                counts[1]+=1
                return (0.,0.,1.,1.)
            inputs=materials.inputs(1,6,9)
            inputs[2]=(0.,0.,0.,1.)
            inputs[5]=(0.,roughness,0.,0.)
            center=shader.evaluate(inputs,[(1.,0.,0.,0.)],(sharp,filtered))
            self.assertEqual(center,(1.-roughness,0.,roughness,1.))
            self.assertEqual(counts,[int(roughness<1.),int(roughness>0.)])
            counts[:]=[0,0]
            inputs[0]=(0.5/13,9.5/19,0.,1.)
            shader.evaluate(inputs,[(1.,0.,0.,0.)],(sharp,filtered))
            self.assertLessEqual(sum(counts),3)
            self.assertGreater(counts[0],int(roughness<1.))
            counts[:]=[0,0]
            inputs[4]=(4.,0.,2.,0.)
            flat=shader.evaluate(inputs,[(1.,0.,0.,0.)],(sharp,filtered))
            self.assertEqual(flat,(1.-roughness,0.,roughness,1.))
            self.assertEqual(sum(counts),1+int(0.<roughness<1.))

    def test_second_texture_is_required_and_fixture_is_reproducible(self):
        shader=Fragment((port.ROOT/'kernel/src/drivers/shaders/glass.frag.tgsi').read_text())
        with self.assertRaisesRegex(ValueError,'Missing fragment sampler'):
            shader.evaluate(materials.inputs(1,6,9),[(1.,0.,0.,0.)],lambda u,v:(0.,0.,0.,1.))
        report=materials.run()
        self.assertTrue(report['passed'])
        self.assertFalse(report['device_mutations'])
        self.assertFalse(report['native_hardware_tested'])


if __name__=='__main__':unittest.main()
