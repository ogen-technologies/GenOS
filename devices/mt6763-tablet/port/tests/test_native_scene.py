import sys
import unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import core_preview
import native_scene_result
import owned_probe
import installation_check
from device_support import lab_adapters


class NativeScene(unittest.TestCase):
    def mesh_fixture(self):
        stages={**self.fixture(),0x383:(3,108),0x530:(5,36),0x531:(36,0),
                0x532:(100,512),0x533:(128,384),0x534:(128,384),
                0x5b0:(1,2),0x5b1:(2,0),0x5c0:(1,2),0x5c1:(2,0)}
        stages.update({0x500+i:(256 if i<12 else 512,0xffff<<32) for i in range(36)})
        for case,batches,base,workspace in ((34,2,0x5c8,0x5f0),(35,256,0x5d8,0x600)):
            stages[base]=((case<<32)|batches,1536)
            stages[base+1]=(0xffffffff<<32,0)
            for i in range(2,6):stages[base+i]=(0,0)
            for i in range(14):stages[workspace+i]=(i,i+1)
        for i in range(4):stages[0x5e0+i]=((1<<64)-1,(1<<64)-1)
        return stages

    def test_mesh_requires_every_record_and_preserves_failed_vertices(self):
        stages=self.mesh_fixture()
        result=native_scene_result.summarize(stages,True)
        self.assertTrue(result['pixel_conformance_verified'])
        mesh=result['pixel_comparison']['public_mesh']
        self.assertTrue(mesh['all_positions_match'])
        self.assertEqual(mesh['matching_samples'],512)
        self.assertEqual(mesh['records'][1]['workspace_u64'][-2:],[13,14])
        for tag in stages:
            partial=dict(stages);partial.pop(tag)
            self.assertFalse(native_scene_result.summarize(partial,True)['pixel_conformance_verified']
                             if 0x380 in partial else native_scene_result.summarize(partial,True))
        for tag,value in ((0x5c0,(True,2)),(0x5c1,(1,0)),(0x5d8,((34<<32)|256,1536)),
                          (0x5d8,((35<<32)|255,1536)),(0x5d9,(0,0)),(0x5da,(True,0)),
                          (0x5dd,(1<<32,0)),(0x5dd,(0x7f800000,0)),(0x600,(-1,0)),
                          (0x5e0,((1<<64)-2,(1<<64)-1))):
            result=native_scene_result.summarize({**stages,tag:value},True)
            self.assertFalse(result['pixel_conformance_verified'])
        failed={**stages,0x5d9:((1<<32)|1,0),0x5da:(0x7fc00001,0),0x5dd:(0,1)}
        result=native_scene_result.summarize(failed,True)
        self.assertTrue(result['scene_campaign_verified'])
        self.assertFalse(result['pixel_conformance_verified'])
        mesh=result['pixel_comparison']['public_mesh']
        self.assertTrue(mesh['complete_consistent'])
        self.assertEqual(mesh['records'][1]['first_bad_vertex'],1)
        self.assertEqual(mesh['records'][1]['actual_bits'][0],0x7fc00001)

    def test_mesh_mask_must_match_independent_pixel_mismatch_count(self):
        stages=self.mesh_fixture()
        failed={**stages,0x523:((1<<32)|512,(239<<56)|(4<<32)|0x102030),
                0x5e0:(((1<<64)-1)^(1<<4),(1<<64)-1)}
        result=native_scene_result.summarize(failed,True)
        self.assertTrue(result['scene_campaign_verified'])
        self.assertTrue(result['pixel_comparison']['complete_consistent'])
        self.assertFalse(result['pixel_conformance_verified'])
        self.assertEqual(result['pixel_comparison']['public_mesh']['matching_samples'],511)
        self.assertFalse(native_scene_result.summarize({**failed,0x5e0:stages[0x5e0]},True)
                         ['pixel_comparison']['complete_consistent'])

    def test_public_varyings_rejects_partial_foreign_payloads_without_hiding_nan(self):
        stages={0x578:(1,4),0x579:(4,0)}
        for n,(case,batch) in enumerate(((18,0),(18,1),(19,1),(19,2))):
            tag=0x580+n*9
            stages[tag]=((case<<32)|batch,32)
            for i in range(1,9):stages[tag+i]=(0x3f800000<<32,0x4000000040400000)
        result=native_scene_result.public_varyings(stages)
        self.assertTrue(result['complete_consistent'])
        self.assertEqual(result['records'][0]['float4'][0],[0,1,3,2])
        nan=native_scene_result.public_varyings({**stages,0x581:(0x7fc00001,0)})
        self.assertTrue(nan['complete_consistent'])
        self.assertFalse(nan['records'][0]['all_finite'])
        self.assertEqual(nan['records'][0]['bits'][0],0x7fc00001)
        self.assertIsNone(nan['records'][0]['float4'][0][0])
        for tag in stages:
            partial=dict(stages);partial.pop(tag)
            self.assertFalse(native_scene_result.public_varyings(partial)['complete_consistent'])
        for tag,pair in ((0x578,(1,3)),(0x579,(3,0)),(0x580,(19<<32,32)),
                         (0x580,(18<<32,31)),(0x581,(-1,0)),(0x581,(True,0))):
            self.assertFalse(native_scene_result.public_varyings({**stages,tag:pair})['complete_consistent'])

    def test_public_geometry_retains_failed_jobs_and_rejects_incomplete_or_foreign_pairs(self):
        stages={0x538:(1,8),0x539:(8,0)}
        expected=[(18,0),(18,1),(19,0),(19,1),(19,2),(19,3),(19,254),(19,255)]
        for n,(case,batch) in enumerate(expected):
            tag=0x540+n*5
            stages[tag]=((case<<32)|batch,(1<<32)|1)
            for i in range(1,4):stages[tag+i]=(0x3f800000<<32,0x3f800000)
            stages[tag+4]=((40<<32)|20,0)
        value=native_scene_result.public_geometry(stages)
        self.assertTrue(value['complete_consistent'])
        self.assertTrue(value['all_jobs_completed'])
        self.assertEqual(value['records'][0]['first_input_xy'],[20,40])
        self.assertEqual(value['records'][0]['position_and_local_floats'][:4],[0,1,1,0])
        failed=native_scene_result.public_geometry({**stages,0x540:(18<<32,1<<32)})
        self.assertTrue(failed['complete_consistent'])
        self.assertFalse(failed['all_jobs_completed'])
        self.assertEqual(failed['records'][0]['vertex_status'],0)
        for tag in stages:
            partial=dict(stages);partial.pop(tag)
            self.assertFalse(native_scene_result.public_geometry(partial)['complete_consistent'])
        for tag,pair in ((0x538,(1,7)),(0x539,(7,0)),(0x540,(19<<32,1<<32)),
                         (0x544,(0,1)),(0x541,(True,0)),(0x541,(-1,0))):
            self.assertFalse(native_scene_result.public_geometry({**stages,tag:pair})['complete_consistent'])

    def test_pixel_readback_never_borrows_system_or_runtime_privileges(self):
        scene=b'OGEN_NATIVE_SCENE_PREVIEW_V1'
        pixels=b'OGEN_PUBLIC_SCENE_PIXEL_READBACK_V1'
        core_preview.require_native_scene_mode(scene+pixels,True)
        core_preview.require_native_scene_mode(b'permanent system',False)
        for raw,declared in ((pixels,False),(scene,True),(scene+pixels*2,True),(scene+pixels,False)):
            with self.assertRaises(ValueError):core_preview.require_native_scene_mode(raw,declared)

    def test_pixel_evidence_catches_incomplete_text_even_with_all_jobs_accepted(self):
        stages=self.fixture()
        stages.update({0x383:(3,88),0x530:(1,16),0x531:(16,0),0x532:(100,512)})
        stages.update({0x500+i:(256 if i<12 else 512,0xffff<<32) for i in range(16)})
        result=native_scene_result.summarize(stages,True)
        self.assertTrue(result['scene_campaign_verified'])
        self.assertTrue(result['pixel_conformance_verified'])
        failed={**stages,0x50d:((400<<32)|512,(255<<56)|(3<<32)|0x102030)}
        result=native_scene_result.summarize(failed,True)
        self.assertTrue(result['scene_campaign_verified'])
        self.assertFalse(result['pixel_conformance_verified'])
        self.assertEqual(result['pixel_comparison']['cases'][13]['mismatches'],400)
        for tag in (0x500,0x50f,0x530,0x531,0x532):
            partial=dict(stages);partial.pop(tag)
            self.assertFalse(native_scene_result.summarize(partial,True)['pixel_conformance_verified'])
        for value in ((True,512),(0,512),(513,512),(100,511)):
            self.assertFalse(native_scene_result.summarize({**stages,0x532:value},True)['pixel_conformance_verified'])
        self.assertFalse(native_scene_result.summarize(self.fixture(),True)['pixel_conformance_verified'])

    def fixture(self):
        return {0x380:(1,72),0x381:(2,72),0x382:(72,7),0x383:(3,72),
                0x384:(1,1),0x385:(71,0),0x386:(50000,3_000_000),0x387:(500000,0)}

    def test_dynamic_pixel_evidence_requires_all_pairs_and_independent_references(self):
        stages={**self.fixture(),0x383:(3,106),0x530:(2,34),0x531:(34,0),
                0x532:(100,512),0x533:(128,384),0x534:(128,384)}
        stages.update({0x500+i:(256 if i<12 else 512,0xffff<<32) for i in range(34)})
        result=native_scene_result.summarize(stages,True)
        self.assertTrue(result['pixel_conformance_verified'])
        self.assertEqual(result['pixel_comparison']['expected_frames'],34)
        for tag in (0x513,0x517,0x51b,0x521,0x533,0x534):
            partial=dict(stages);partial.pop(tag)
            self.assertFalse(native_scene_result.summarize(partial,True)['pixel_conformance_verified'])
        for tag in (0x513,0x517,0x51b,0x521):
            failed={**stages,tag:((30<<32)|512,(240<<56)|(4<<32)|0x102030)}
            result=native_scene_result.summarize(failed,True)
            self.assertTrue(result['scene_campaign_verified'])
            self.assertFalse(result['pixel_conformance_verified'])
        for tag,value in ((0x530,(3,34)),(0x530,(2,35)),(0x531,(33,0)),
                          (0x533,(0,384)),(0x534,(128,512)),(0x521,(256,0xffff<<32))):
            self.assertFalse(native_scene_result.summarize({**stages,tag:value},True)['pixel_conformance_verified'])

    def test_scene_evidence_does_not_claim_a_permanent_driver_or_fps(self):
        result=native_scene_result.summarize(self.fixture(),True)
        self.assertTrue(result['scene_campaign_verified'])
        self.assertEqual(result['presented_frames'],72)
        self.assertEqual(result['inflight_revocations'],3)
        self.assertFalse(result['accelerated_ready'])
        self.assertFalse(result['user_volume_available'])
        self.assertIsNone(result['physical_fps'])
        self.assertIsNone(native_scene_result.summarize(self.fixture(),False))

    def test_flat_intervention_keeps_original_failures_and_requires_both_pairs(self):
        stages={**self.fixture(),0x383:(3,108),0x530:(3,36),0x531:(36,0),
                0x532:(100,512),0x533:(128,384),0x534:(128,384),
                0x5b0:(1,2),0x5b1:(2,0)}
        stages.update({0x500+i:(256 if i<12 else 512,0xffff<<32) for i in range(36)})
        result=native_scene_result.summarize(stages,True)
        self.assertTrue(result['pixel_conformance_verified'])
        self.assertEqual(result['pixel_comparison']['flat_fragment']['case_indices'],[34,35])
        for tag in (0x522,0x523,0x5b0,0x5b1,0x533,0x534):
            partial=dict(stages);partial.pop(tag)
            self.assertFalse(native_scene_result.summarize(partial,True)['pixel_conformance_verified'])
        for tag in (0x513,0x522,0x523):
            failed={**stages,tag:((30<<32)|512,(240<<56)|(4<<32)|0x102030)}
            result=native_scene_result.summarize(failed,True)
            self.assertTrue(result['scene_campaign_verified'])
            self.assertFalse(result['pixel_conformance_verified'])
        for value in ((True,2),(1,True),(1,3),(-1,2)):
            self.assertFalse(native_scene_result.summarize({**stages,0x5b0:value},True)['pixel_conformance_verified'])

    def test_chain_interventions_require_exact_modes_and_preserve_baseline_failure(self):
        stages={**self.fixture(),0x383:(3,114),0x530:(4,42),0x531:(42,0),
                0x532:(100,512),0x533:(128,384),0x534:(128,384),
                0x5b0:(1,2),0x5b1:(2,0),0x5b2:(1,3),0x5b3:(3,0),
                0x5b4:(1,36),0x5b5:(2,38),0x5b6:(3,40)}
        stages.update({0x500+i:(256 if i<12 else 512,0xffff<<32) for i in range(42)})
        result=native_scene_result.summarize(stages,True)
        self.assertTrue(result['pixel_conformance_verified'])
        self.assertEqual(result['pixel_comparison']['public_chain']['pairs'],
                         {'serial':[36,37],'prefetch':[38,39],'serial_prefetch':[40,41]})
        for tag in (0x513,0x523,0x524,0x525,0x526,0x527,0x528,0x529,0x5b2,0x5b3,0x5b4,0x5b5,0x5b6):
            partial=dict(stages);partial.pop(tag)
            self.assertFalse(native_scene_result.summarize(partial,True)['pixel_conformance_verified'])
        for tag,value in ((0x5b2,(True,3)),(0x5b3,(3,1)),(0x5b4,(1,38)),
                          (0x5b5,(1,38)),(0x5b6,(3,-1)),(0x530,(4,41))):
            self.assertFalse(native_scene_result.summarize({**stages,tag:value},True)['pixel_conformance_verified'])
        for tag in (0x513,0x523,0x525,0x527,0x529):
            failed={**stages,tag:((30<<32)|512,(240<<56)|(4<<32)|0x102030)}
            result=native_scene_result.summarize(failed,True)
            self.assertTrue(result['scene_campaign_verified'])
            self.assertFalse(result['pixel_conformance_verified'])

    def test_raster_interventions_require_both_controls_and_do_not_mask_baseline(self):
        stages={**self.fixture(),0x383:(3,120),0x530:(6,48),0x531:(48,0),
                0x532:(100,512),0x533:(128,384),0x534:(128,384),
                0x5b0:(1,2),0x5b1:(2,0),0x620:(1,3),0x621:(3,0),
                0x622:(1,36),0x623:(2,40),0x624:(3,44),
                0x625:(128,384),0x626:(128,384),0x627:(128,384)}
        stages.update({0x500+i:(256 if i<12 else 512,0xffff<<32) for i in range(48)})
        result=native_scene_result.summarize(stages,True)
        self.assertTrue(result['pixel_conformance_verified'])
        self.assertEqual(result['pixel_comparison']['public_raster']['pairs'],
                         {'invalidate_tiler':[36,37,38,39],'late_fragments':[40,41,42,43],
                          'invalidate_late_fragments':[44,45,46,47]})
        for tag in stages:
            partial=dict(stages);partial.pop(tag)
            self.assertFalse((native_scene_result.summarize(partial,True) or {}).get('pixel_conformance_verified',False))
        for tag,value in ((0x620,(True,3)),(0x621,(3,1)),(0x622,(1,38)),
                          (0x623,(1,38)),(0x624,(3,-1)),(0x530,(6,47)),(0x625,(0,384)),(0x627,(128,512))):
            self.assertFalse(native_scene_result.summarize({**stages,tag:value},True)['pixel_conformance_verified'])
        for tag in (0x513,0x523,0x525,0x527,0x529,0x52b,0x52d,0x52f):
            failed={**stages,tag:((361<<32)|512,(239<<56)|(4<<32)|0x102030)}
            result=native_scene_result.summarize(failed,True)
            self.assertTrue(result['scene_campaign_verified'])
            self.assertTrue(result['pixel_comparison']['public_raster']['complete_consistent'])
            self.assertFalse(result['pixel_conformance_verified'])
        # Earlier campaign markers cannot satisfy this new interpretation.
        wrong={k:v for k,v in stages.items() if not 0x620<=k<=0x627}
        wrong.update({0x5b2:(1,3),0x5b3:(3,0),0x5b4:(1,36),0x5b5:(2,38),0x5b6:(3,40)})
        self.assertFalse(native_scene_result.summarize(wrong,True)['pixel_comparison']['complete_consistent'])

    def test_incomplete_forged_and_partial_lifecycles_never_pass(self):
        for tag in self.fixture():
            for value in (None,(True,0),(0,True),(-1,0),(0,1<<64),(0,)):
                stages=self.fixture()
                if value is None: del stages[tag]
                else: stages[tag]=value
                self.assertFalse((native_scene_result.summarize(stages,True) or {}).get('scene_campaign_verified',False))
        for tag,value in ((0x382,(71,7)),(0x382,(72,3)),(0x383,(2,72)),
                          (0x383,(3,75)),(0x384,(1,0)),(0x385,(71,1)),
                          (0x386,(0,1)),(0x387,(0,0))):
            self.assertFalse(native_scene_result.summarize({**self.fixture(),tag:value},True)['scene_campaign_verified'])
        partial=self.fixture();del partial[0x381]
        partial.update({0x382:(0,0),0x383:(0,0),0x385:(0,5)})
        result=native_scene_result.summarize(partial,True)
        self.assertTrue(result['status_consistent'])
        self.assertEqual(result['error'],5)

    def test_usb_tail_is_distinct_from_old_diagnostic_and_short_lifetime(self):
        marker=b'OGEN_NATIVE_LAB_USB_SCENE_REPORT_V1'
        core_preview.require_lab_usb_mode(marker,True,False,True)
        core_preview.require_lab_usb_mode(b'OGEN_NATIVE_LAB_USB_SCENE_REPORT_SHORT_V1',True,True,True)
        for args in ((True,False,False),(True,True,True),(False,False,True),(True,False,1)):
            with self.assertRaises(ValueError): core_preview.require_lab_usb_mode(marker,*args)
        for raw in (marker*2,marker+b'OGEN_NATIVE_LAB_USB_REPORT_V1',b''):
            with self.assertRaises(ValueError): core_preview.require_lab_usb_mode(raw,True,False,True)

    def test_scene_capability_is_separate_from_legacy_diagnostic_privileges(self):
        scope=owned_probe.capabilities('native-scene')
        self.assertEqual({key for key,value in scope.items() if value},{'native_scene'})
        for kind in set(owned_probe.KINDS)-{'native-scene'}:
            self.assertIs(owned_probe.capabilities(kind)['native_scene'],False)
        adapter=lab_adapters.ADAPTERS['mt6763-tablet']
        self.assertIn('native-scene',adapter.owned_probe_kinds)
        self.assertIn('public-ogen-scene-campaign',adapter.native_scene_offline_checks)

    def test_system_compositor_has_a_distinct_exact_marker_and_never_borrows_a_preview(self):
        marker=b'OGEN_NATIVE_SYSTEM_COMPOSITOR_V1'
        core_preview.require_system_graphics_mode(marker,True)
        core_preview.require_system_graphics_mode(b'cpu',False)
        for raw,enabled in ((b'',True),(marker*2,True),(marker,False),(marker,1),
                            (marker+b'OGEN_NATIVE_SCENE_PREVIEW_V1',True)):
            with self.assertRaises(ValueError):core_preview.require_system_graphics_mode(raw,enabled)
        cpu=installation_check.expected({'installation_mode':'standalone'})
        native=installation_check.expected({'installation_mode':'standalone','native_graphics_enabled':True})
        self.assertTrue(native>cpu)
        self.assertIn('display-stream-lifecycle',native)
        self.assertNotIn('public-ogen-scene-campaign',native)

    def test_resident_charge_authority_and_checks_are_bound_to_the_image(self):
        marker=b'OGEN_NATIVE_RESIDENT_CHARGE_SERVICE_V1'+b'OGEN_NATIVE_CHARGE_ONLY_V1'
        core_preview.require_resident_charge_mode(marker,True)
        core_preview.require_resident_charge_mode(b'old CPU image',False)
        for raw,flag in ((marker,False),(b'',True),(marker,1),(marker*2,True),
                (b'OGEN_NATIVE_RESIDENT_CHARGE_SERVICE_V1',True),
                (b'OGEN_NATIVE_CHARGE_ONLY_V1',True),
                (marker+b'OGEN_NATIVE_CHARGE_ONLY_DISABLED_V1',True),
                (marker+b'OGEN_NATIVE_RESIDENT_CHARGE_SERVICE_DISABLED_V1',True)):
            with self.assertRaises(ValueError):core_preview.require_resident_charge_mode(raw,flag)
        complete=installation_check.expected({'installation_mode':'standalone',
            'native_graphics_enabled':True,'resident_charge_enabled':True})
        for check in ('bounded-charge-control-models','original-thermistor-abi',
                'original-charger-bus-topology','original-rtc-fastboot-flag','bounded-charge-only-lifecycle'):
            self.assertIn(check,complete)
