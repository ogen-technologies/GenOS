import sys
from pathlib import Path
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import gpu_effects_check as effects
from gpu_fragment_reference import Fragment,texture,unorm
import port


class FragmentReference(unittest.TestCase):
    def evaluate(self,body,inputs=None):
        inputs=inputs or [(0.25,0.5,0.75,1.)]*8
        return Fragment('FRAG\n'+body+'\nEND').evaluate(inputs,[(1.,0.,0.,0.)],lambda u,v:(u,v,0.,1.))

    def test_masks_swizzles_and_self_reads_commit_together(self):
        color=self.evaluate('MOV TEMP[0], IN[0]\nMOV TEMP[0].xy, TEMP[0].yxzw\nMOV OUT[0], TEMP[0]')
        self.assertEqual(color,(.5,.25,.75,1.))

    def test_inactive_branches_do_not_evaluate_undefined_components(self):
        color=self.evaluate('IF CONST[0].yyyy\nMOV OUT[0], TEMP[15]\nELSE\n'
                            'IF CONST[0].xxxx\nMOV OUT[0], IN[0]\nENDIF\nENDIF')
        self.assertEqual(color,(.25,.5,.75,1.))
        self.assertIsNone(self.evaluate('KILL_IF -IN[0]\nMOV OUT[0], IN[0]'))
        with self.assertRaisesRegex(ValueError,'undefined'):
            self.evaluate('MOV OUT[0], TEMP[0]')
        with self.assertRaisesRegex(ValueError,'Incomplete'):
            self.evaluate('MOV OUT[0].xy, IN[0]')

    def test_arithmetic_saturation_and_sampling(self):
        self.assertEqual(self.evaluate('MAD_SAT OUT[0], IN[0], IN[0], IN[0]'),(.3125,.75,1.,1.))
        self.assertEqual(self.evaluate('DP2 OUT[0], IN[0], IN[0]'),(.3125,)*4)
        self.assertEqual(self.evaluate('LRP OUT[0], IN[0], CONST[0], -IN[0]'),(.0625,-.25,-.1875,0.))
        sample=texture(2,1,lambda x,y:(x*255,0,0,255),linear=True)
        self.assertEqual(sample(.5,.5),(.5,0.,0.,1.))
        self.assertEqual(sample(-10.,10.),(0.,0.,0.,1.))
        self.assertEqual(sample(10.,-10.),(1.,0.,0.,1.))
        self.assertEqual(unorm((.5,-1.,2.,1.)),bytes((128,0,255,255)))

    def test_reference_language_is_finite_and_rejects_unsupported_control(self):
        for body in ('BGNLOOP\nENDLOOP','ELSE','IF IN[0]\nELSE\nELSE\nENDIF',
                     'IF IN[0]','MOV TEMP[16], IN[0]','MOV IN[0], IN[0]',
                     'MOV OUT[0].xx, IN[0]','TEX OUT[0], IN[0], SAMP[1], 2D',
                     'MOV OUT[0], IN[0].xy','MOV OUT[0], IN[0]\n'*513):
            with self.subTest(body=body[:80]),self.assertRaises(ValueError):Fragment('FRAG\n'+body+'\nEND')

    def test_actual_system_effects_agree_with_the_independent_qualified_reference(self):
        result=bytearray()
        for i,(w,h,_,_) in enumerate(effects.LAYOUTS):
            path=port.ROOT/'kernel/src/drivers/shaders'/('layer.frag.tgsi' if i==0 else 'blur.frag.tgsi')
            shader=Fragment(path.read_text())
            sample=texture(w,h,lambda x,y:effects.source_pixel(i,x,y),linear=i==1)
            for y in range(h):
                for x in range(w):
                    inputs=[((x+.5)/w,(y+.5)/h,0.,1.),(0.,0.,float(w),float(h)),
                            (0.,0.,0.,.5),(0.,)*4,(0.,)*4,(0.,)*4,
                            (2.,3.,15.,14.),(0.,0.,1.,1.)]
                    color=shader.evaluate(inputs,[(1./w,0.,0.,0.)],sample)
                    result.extend(unorm(color) if color is not None else bytes((0,255,0,255)))
        self.assertEqual(bytes(result),effects.pixels())


if __name__=='__main__':unittest.main()
