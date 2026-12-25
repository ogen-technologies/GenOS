from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import gpu_result


class GpuResult(unittest.TestCase):
    def fixture(self):
        words = [0x60a00002, 0x07120206, 0, 0x809, 1, 0x2830, 0xff, 7]
        return {**{0x210+i:(word,0) for i,word in enumerate(words)}, 0x220:(0,3), 0x221:(3,2)}

    def test_fresh_complete_identity_does_not_grant_acceleration(self):
        self.assertIsNone(gpu_result.summarize(self.fixture(),False))
        self.assertIsNone(gpu_result.summarize({},True))
        r=gpu_result.summarize(self.fixture(),True)
        self.assertTrue(r['identity_complete'])
        self.assertTrue(r['power_close_confirmed'])
        self.assertTrue(r['rail_restored_confirmed'])
        self.assertFalse(r['accelerated_ready'])
        self.assertEqual(r['gpu_properties']['gpu_id'],0x60a00002)

    def test_legacy_failed_close_and_v2_error_preserve_identity_only(self):
        legacy=self.fixture();del legacy[0x221];legacy[0x220]=(0,0)
        r=gpu_result.summarize(legacy,True)
        self.assertTrue(r['identity_complete']);self.assertFalse(r['power_close_confirmed'])
        r=gpu_result.summarize({**legacy,0x221:(3<<16,2),0x222:(0x1020e000,0x4000)},True)
        self.assertTrue(r['identity_complete']);self.assertEqual(r['close_error'],3)
        self.assertEqual(r['close_value'],0x4000);self.assertFalse(r['rail_restored_confirmed'])

    def test_partial_corrupt_or_contradictory_receipts_never_confirm_success(self):
        for change in [{0x210:(0,0)}, {0x211:(1<<40,0)}, {0x210:(1,1)},
                       {0x220:(0,2)}, {0x221:(0,2)}, {0x221:(3,3)},
                       {0x221:((3<<16)|3,2)}, {0x220:(True,3)},
                       {0x220:(0,4)}, {0x220:(None,None)}]:
            r=gpu_result.summarize({**self.fixture(),**change},True)
            self.assertFalse(r['identity_complete'],change)
        for tag in (0x210,0x217,0x220):
            data=self.fixture();del data[tag]
            self.assertFalse(gpu_result.summarize(data,True)['identity_complete'])

    def test_partial_power_success_uses_native_v2_bit_order(self):
        # Trace flags are closed=1/restored=2; the visible v2 code uses 2/1.
        data={**self.fixture(),0x220:(0,1),0x221:((3<<8)|2,2)}
        r=gpu_result.summarize(data,True)
        self.assertTrue(r['identity_complete']);self.assertTrue(r['power_close_confirmed'])
        self.assertFalse(r['rail_restored_confirmed']);self.assertEqual(r['rail_error'],3)
        r=gpu_result.summarize({**data,0x221:((3<<8)|1,2)},True)
        self.assertFalse(r['status_consistent']);self.assertFalse(r['power_close_confirmed'])

    def test_reset_topology_needs_complete_matched_evidence_and_does_not_grant_dma(self):
        data=self.fixture();words=[data[0x210+i][0] for i in range(8)]+[0]*33
        words[33]=3;words[35]=1;words[37]=1
        data.update({0x230:(3,1),**{0x240+i//2:(words[i],words[i+1] if i+1<len(words) else 0) for i in range(0,41,2)}})
        r=gpu_result.summarize(data,True)['control_probe']
        self.assertTrue(r['closed_control_cycle']);self.assertEqual(r['properties'],words)
        self.assertFalse(r['accelerated_ready']);self.assertFalse(r['irq_delivery_verified'])
        for changes in [{0x230:(3,2)},{0x230:(0x04040000,1)},{0x240:(0,words[1])},
                        {0x254:(0,1)},{0x250:(True,0)}, {0x220:(0,0),0x221:(3<<16,2)}]:
            self.assertFalse(gpu_result.summarize({**data,**changes},True)['control_probe']['closed_control_cycle'])
        del data[0x250]
        self.assertFalse(gpu_result.summarize(data,True)['control_probe']['properties_complete'])

    def test_control_irq_needs_its_own_delivery_and_cleanup_evidence(self):
        data=self.fixture();words=[data[0x210+i][0] for i in range(8)]+[0]*33
        words[33]=3;words[35]=1;words[37]=1
        data.update({0x230:(3,1),0x260:(0x203,2),0x262:(290,0x100),
            0x266:(0x100,0x104),0x267:(0x0c530690,1),
            **{0x240+i//2:(words[i],words[i+1] if i+1<41 else 0) for i in range(0,41,2)}})
        r=gpu_result.summarize(data,True)['interrupt_probe']
        self.assertTrue(r['control_irq_delivery_and_restore_verified'])
        self.assertEqual(r['interrupts'],2);self.assertFalse(r['job_irq_verified']);self.assertFalse(r['dma_verified'])
        self.assertTrue(r['polarity_configure_and_restore_verified'])
        for changes in [{0x260:(0x103,2)},{0x260:(0x203,1)},{0x260:(0x203,True)},
                        {0x262:(291,0x100)},{0x262:(290,0)},{0x230:(0x04040000,1)},
                        {0x266:(0x100,0x100)},{0x266:(0x100,0x204)},
                        {0x267:(0x0c530640,1)},{0x267:(0x0c530690,0)},
                        {0x267:(0x0c530690,True)},
                        {0x221:(3<<16,2),0x220:(0,0)}]:
            self.assertFalse(gpu_result.summarize({**data,**changes},True)['interrupt_probe']['control_irq_delivery_and_restore_verified'])


    def test_empty_mmu_result_never_claims_dma_or_page_walk_and_needs_full_cleanup(self):
        data=self.fixture();words=[data[0x210+i][0] for i in range(8)]+[0]*33
        words[33]=3;words[35]=1;words[37]=1
        data.update({0x230:(3,1),0x260:(0x203,2),0x262:(290,0x100),0x266:(0,4),0x267:(0x0c530690,1),
            0x270:(0x207,1),0x272:(0x48001000,16384),0x273:(1,31),0x274:(7,5),0x275:(0,0),
            **{0x240+i//2:(words[i],words[i+1] if i+1<41 else 0) for i in range(0,41,2)}})
        result=gpu_result.summarize(data,True)['memory_probe']
        self.assertTrue(result['empty_address_space_and_revocation_verified'])
        self.assertFalse(result['gpu_page_walk_verified']);self.assertFalse(result['dma_verified'])
        for changes in [{0x270:(0x107,1)},{0x270:(0x207,True)},{0x272:(0x48002000,16384)},
            {0x272:(0x48001000,65536)},{0x273:(0xffffffff,31)},{0x274:(1,5)},
            {0x275:(0,6)},{0x260:(0x103,2)},{0x221:(0x30000,2),0x220:(0,0)}]:
            self.assertFalse(gpu_result.summarize({**data,**changes},True)['memory_probe']['empty_address_space_and_revocation_verified'])
        for key in range(0x272,0x276):
            changed={k:v for k,v in data.items() if k!=key}
            self.assertFalse(gpu_result.summarize(changed,True)['memory_probe']['empty_address_space_and_revocation_verified'])


    def dma_fixture(self):
        data=self.fixture();words=[data[0x210+i][0] for i in range(8)]+[0]*33
        words[33]=3;words[35]=1;words[37]=1
        nonce=0x0123456789abcdef
        values=[nonce^0x4f47454e47505531, (((nonce<<29)|(nonce>>35))&((1<<64)-1))^0xb8aabacc1f2e3d4c]
        data.update({1:(nonce,0),0x230:(3,1),0x260:(0x203,2),0x262:(290,0x100),0x266:(0,4),0x267:(0x0c530690,1),
            0x270:(0x207,1),0x272:(0x48001000,16384),0x273:(0,0),0x274:(7,5),0x275:(0,0),
            0x280:(0x30f,2),0x282:(0x48011000,32768),0x283:(values[0],values[0]),0x284:(values[1],values[1]),
            0x285:((9<<32)|3,0),0x286:(0,0),0x287:((1<<64)-1,0),0x288:(0,0),
            **{0x240+i//2:(words[i],words[i+1] if i+1<41 else 0) for i in range(0,41,2)}})
        return data,nonce,values

    def test_dma_needs_session_values_full_cleanup_and_never_qualifies_rendering(self):
        data,nonce,values=self.dma_fixture()
        r=gpu_result.summarize(data,True)['dma_probe'];self.assertTrue(r['dma_verified'])
        for flag in ('accelerated_ready','job_irq_verified','mmu_irq_verified','permission_fault_verified','shader_execution_verified'):
            self.assertFalse(r[flag])
        for changes in [{1:(nonce+1,0)},{0x280:(0x30f,True)},{0x280:(0x30f,1)},{0x282:(0x48011000,16384)},
            {0x283:(values[0]^1,values[0])},{0x284:(0,0)},{0x285:((9<<32)|2,0)},
            {0x285:((9<<32)|3,1)},{0x285:((9<<32)|3,True)},
            {0x287:(0,0)},{0x288:(1,1)},{0x288:(0,True)},
            {0x286:(1,0)},{0x270:(0x207,True)},{0x273:(1,0)}, {0x221:(0x30000,2),0x220:(0,0)}]:
            self.assertFalse(gpu_result.summarize({**data,**changes},True)['dma_probe']['dma_verified'])
        for key in (1,0x282,0x283,0x284,0x285,0x286,0x287,0x288):
            self.assertFalse(gpu_result.summarize({k:v for k,v in data.items() if k!=key},True)['dma_probe']['dma_verified'])


    def test_tile_clear_requires_prior_dma_and_complete_session_bound_pixel_proof(self):
        data,nonce,values=self.dma_fixture()
        data.update({tag+16:value for tag,value in list(data.items()) if 0x280<=tag<=0x288})
        rgb=((values[0]>>32)^values[0])&0xffffff
        colors=[c|(c<<32) for c in (rgb|0xff000000,(rgb^0xffffff)|0xff000000)]
        data.update({0x290:(0x30f,1),0x293:(colors[0],colors[0]),0x294:(colors[1],colors[1])})
        report=gpu_result.summarize(data,True)['tile_clear_probe']
        self.assertTrue(report['tile_clear_verified'])
        self.assertEqual(report['checked_pixels'],512)
        self.assertFalse(report['raster_boundaries_verified'])
        self.assertFalse(report['shader_execution_verified'])
        self.assertFalse(report['accelerated_ready'])
        for changes in [{0x280:(0,2)},{0x290:(0x30f,2)},{0x293:(colors[0]^1,colors[0])},
            {0x297:(24576,0)},{0x298:(1,1)},{1:(nonce+1,0)},{0x295:((9<<32)|2,0)}]:
            self.assertFalse(gpu_result.summarize({**data,**changes},True)['tile_clear_probe']['tile_clear_verified'])
        for tag in (0x280,0x293,0x294,0x297,0x298):
            changed={k:v for k,v in data.items() if k!=tag}
            self.assertFalse(gpu_result.summarize(changed,True)['tile_clear_probe']['tile_clear_verified'])


    def test_multitile_clear_requires_exact_versioned_geometry_and_preserved_guards(self):
        data,nonce,values=self.dma_fixture()
        data.update({tag+16:value for tag,value in list(data.items()) if 0x280<=tag<=0x288})
        rgb=((values[0]>>32)^values[0])&0xffffff
        colors=[c|(c<<32) for c in (rgb|0xff000000,(rgb^0xffffff)|0xff000000)]
        geometry=(0x0011001100800100,0x000d0013004009c0)
        data.update({0x290:(0x30f,2),0x293:(colors[0],colors[0]),0x294:(colors[1],colors[1]),
                     0x299:geometry})
        report=gpu_result.summarize(data,True)['tile_clear_probe']
        self.assertTrue(report['raster_boundaries_verified'])
        self.assertTrue(report['tile_clear_verified'])
        self.assertEqual(report['checked_pixels'],536)
        self.assertFalse(report['accelerated_ready'])
        for changes in ({0x290:(0x30f,1)}, {0x299:(0x0010001000800100,geometry[1])},
                        {0x299:(geometry[0],0x000d001300400900)},
                        {0x299:(float(geometry[0]),geometry[1])}, {0x29a:(0,0)},
                        {0x298:(0x1234,1)}, {0x280:(0,2)}):
            invalid=gpu_result.summarize({**data,**changes},True)['tile_clear_probe']
            self.assertFalse(invalid['raster_boundaries_verified'])
            self.assertFalse(invalid['tile_clear_verified'])
        invalid=gpu_result.summarize({k:v for k,v in data.items() if k!=0x299},True)['tile_clear_probe']
        self.assertFalse(invalid['tile_clear_verified'])

    def test_job_irq_needs_six_events_pixels_and_complete_line_restoration(self):
        data,nonce,values=self.dma_fixture()
        data.update({tag+16:value for tag,value in list(data.items()) if 0x280<=tag<=0x288})
        rgb=((values[0]>>32)^values[0])&0xffffff
        colors=[c|(c<<32) for c in (rgb|0xff000000,(rgb^0xffffff)|0xff000000)]
        data.update({0x290:(0x30f,2),0x293:(colors[0],colors[0]),0x294:(colors[1],colors[1]),
            0x299:(0x0011001100800100,0x000d0013004009c0),
            0x2a0:(0x603,1),0x2a1:(292,1),0x2a2:(0x0c000124,0),
            0x2a3:(0,16),0x2a4:(0x0c530690,1),0x2a5:(0,1)})
        r=gpu_result.summarize(data,True)['job_interrupt_probe']
        self.assertTrue(r['job_irq_delivery_and_restore_verified'])
        self.assertEqual(r['interrupts'],6)
        for flag in ('mmu_irq_verified','permission_fault_verified','shader_execution_verified','accelerated_ready'):
            self.assertFalse(r[flag])
        for changes in ({0x2a0:(0x503,1)},{0x2a0:(0x603,True)},{0x2a1:(290,1)},
            {0x2a1:(292,0x10001)},{0x2a3:(0,4)},{0x2a4:(0x0c530690,0)},
            {0x2a5:(True,1)},{0x2a5:(0,True)},{0x2a5:(1,1)},
            {0x2a2:(-1,0)},{0x2a2:(0,None)},{0x290:(0x30e,2)},{0x2a0:(0x41000603,1)},
            {0x221:(0x30000,2),0x220:(0,0)}):
            self.assertFalse(gpu_result.summarize({**data,**changes},True)['job_interrupt_probe']['job_irq_delivery_and_restore_verified'])
        for tag in range(0x2a1,0x2a6):
            incomplete={k:v for k,v in data.items() if k!=tag}
            self.assertFalse(gpu_result.summarize(incomplete,True)['job_interrupt_probe']['job_irq_delivery_and_restore_verified'])

    def test_mmu_negative_cases_need_exact_write_faults_retirement_and_positive_control(self):
        data,_,_=self.dma_fixture()
        data[0x281]=(0,0)
        data.update({tag+0x40:value for tag,value in list(data.items()) if 0x280<=tag<=0x288})
        data.update({0x2d0:(0x203,1),0x2d1:(291,1),0x2d2:(0x0c000124,0),
            0x2d3:(0,8),0x2d4:(0x0c530690,1),0x2d5:(0,1)})
        for base,status,address in ((0x2b0,0x7c0003c3,0x101000),(0x2b8,0x7c0003c8,0x102000)):
            data.update({base:(0x30f,1),base+1:(0,0),base+2:((status<<32)|4,address),
                base+3:(4,0),base+4:(9,1),base+5:((1<<64)-1,0),base+6:(0,0)})
        r=gpu_result.summarize(data,True)['mmu_fault_probe']
        self.assertTrue(r['recovery_after_faults_verified'])
        for header in ((0,0),(4,0),(0x43,0x102000)):
            r=gpu_result.summarize({**data,0x2bb:header},True)['mmu_fault_probe']
            self.assertTrue(r['recovery_after_faults_verified'])
            self.assertTrue(r['cases'][1]['header_memory_observed'])
            self.assertEqual(r['cases'][1]['header_writeback_observed'],header[0]!=0)
        for code,header in ((0x06010300,(0,0)),(0x0700030e,((1<<64)-1,(1<<64)-1))):
            r=gpu_result.summarize({**data,0x2b8:(code,1),0x2bb:header},True)['mmu_fault_probe']
            self.assertFalse(r['cases'][1]['header_memory_observed'])
            self.assertIsNone(r['cases'][1]['header_writeback_observed'])
            self.assertFalse(r['recovery_after_faults_verified'])
        for flag in ('accelerated_ready','shader_execution_verified','execute_permission_fault_verified','read_permission_fault_verified'):
            self.assertFalse(r[flag])
        for change in ({0x2d0:(0x103,1)},{0x2d1:(292,1)},{0x2d3:(0,16)},
            {0x2b0:(0x30f,True)},{0x2b2:((0x1c3<<32)|4,0x101000)},
            {0x2b2:((0x2c3<<32)|4,0x101000)},
            {0x2ba:((0x3c8<<32)|4,0x102008)},{0x2bb:(0,0x102000)},
            {0x2bb:(8,0)},{0x2bb:(True,0)},{0x2bb:(0,True)},
            {0x2bb:(4,0x101000)},{0x2bb:(1,0)},
            {0x2b6:(1,1)},{0x2c3:(1,1)},{0x221:(0,2)},
            {0x2d5:(False,1)},{0x2bc:(True,1)}):
            self.assertFalse(gpu_result.summarize({**data,**change},True)['mmu_fault_probe']['recovery_after_faults_verified'])
        required=[*range(0x2b0,0x2b7),*range(0x2b8,0x2bf),*range(0x2d0,0x2d6),
            0x2c0,0x2c2,0x2c3,0x2c4,0x2c5,0x2c6,0x2c7,0x2c8]
        for tag in required:
            partial={k:v for k,v in data.items() if k!=tag}
            self.assertFalse(gpu_result.summarize(partial,True)['mmu_fault_probe']['recovery_after_faults_verified'],hex(tag))
            partial.update({0x2b3:(0,0),0x2bb:(0,0)})
            if tag not in (0x2b3,0x2bb):
                self.assertFalse(gpu_result.summarize(partial,True)['mmu_fault_probe']['recovery_after_faults_verified'],hex(tag))

    def test_dma_and_pixel_failures_keep_phase_registers_and_exact_memory_difference(self):
        for base,name,version in ((0x280,'dma_probe',2),(0x290,'tile_clear_probe',1)):
            data,_,_=self.dma_fixture()
            data.update({base:(0x0700030e,version),base+1:(0x1304241c,0xc3),
                base+5:((8<<32)|3,(0xc3<<32)|0x58),base+6:(0x102100,0),
                base+7:(32760,0x1122334455667788),base+8:(0x1122334455667789,1)})
            report=gpu_result.summarize(data,True)[name]
            self.assertFalse(report['dma_verified'])
            self.assertFalse(report['accelerated_ready'])
            d=report['diagnostics']
            self.assertEqual(d['phase'],'verify')
            self.assertEqual((d['submitted_jobs'],d['completed_jobs']),(3,3))
            self.assertEqual(d['error'],'memory')
            self.assertEqual(d['cleanup_error'],'none')
            self.assertEqual((d['last_register'],d['last_value']),(0x1304241c,0xc3))
            self.assertEqual((d['mmu_fault'],d['job_status'],d['fault_address']),(0xc3,0x58,0x102100))
            self.assertEqual(d['memory_mismatch'],{'byte_offset':32760,
                'expected':0x1122334455667788,'observed':0x1122334455667789})

    def test_partial_diagnostics_do_not_invent_reads_or_interpret_unknown_versions(self):
        data,_,_=self.dma_fixture()
        for tag in range(0x281,0x289):data.pop(tag,None)
        data[0x280]=(0x04010000,2)
        report=gpu_result.summarize(data,True)['dma_probe']
        self.assertFalse(report['dma_verified'])
        d=report['diagnostics']
        self.assertEqual((d['error'],d['cleanup_error']),('timeout','precondition'))
        for field in ('phase','phase_code','submitted_jobs','last_register','last_value',
                      'job_status','mmu_fault','fault_address','memory_mismatch'):
            self.assertIsNone(d[field],field)
        for version in (1,True,3,None):
            data[0x280]=(0x30f,version)
            self.assertIsNone(gpu_result.summarize(data,True)['dma_probe']['diagnostics'])

    def test_malformed_failure_words_remain_unknown_and_do_not_grant_success(self):
        data,_,_=self.dma_fixture()
        data.update({0x280:(0xffff0400,2),0x281:(True,0),
            0x285:((99<<32)|4,True),0x286:(1<<64,0),0x287:(32768,1),0x288:(2,1)})
        report=gpu_result.summarize(data,True)['dma_probe']
        self.assertFalse(report['dma_verified'])
        self.assertEqual(report['diagnostics']['phase_code'],99)
        for field in ('phase','submitted_jobs','completed_jobs','error','cleanup_error',
                      'last_register','last_value','job_status','mmu_fault','fault_address','memory_mismatch'):
            self.assertIsNone(report['diagnostics'][field],field)
        for offset,expected,observed,present in ((7,1,2,1),(32768,1,2,1),(0,1,1,1),
                (0,True,2,1),(0,1,2,True),(0,1,1<<64,1)):
            data.update({0x287:(offset,expected),0x288:(observed,present)})
            self.assertIsNone(gpu_result.summarize(data,True)['dma_probe']['diagnostics']['memory_mismatch'])

    def test_unavailable_native_error_reads_are_not_presented_as_measured_faults(self):
        data,_,_=self.dma_fixture()
        data.update({0x280:(0x03010000,2),0x281:(0x1304241c,0xffffffff),
                     0x285:((5<<32)|1,(1<<64)-1)})
        for address in ((1<<64)-1,0xffffffff,0xffffffff00000000):
            data[0x286]=(address,0)
            d=gpu_result.summarize(data,True)['dma_probe']['diagnostics']
            self.assertEqual(d['phase'],'complete-job')
            self.assertEqual(d['error'],'transport')
            self.assertEqual(d['last_register'],0x1304241c)
            for field in ('last_value','job_status','mmu_fault','fault_address'):
                self.assertIsNone(d[field],field)


    def fragment_fixture(self):
        data,_,_=self.dma_fixture()
        for tag in range(0x280,0x289):data[tag+0x60]=data.get(tag,(0,0))
        data.update({0x2e0:(0x30f,1),0x2e3:(0xffff00ffffff00ff,)*2,0x2e4:(0xffff00ffffff00ff,)*2,
            0x2e9:(0x48021000,0x103000),0x2ea:(12288,1),0x2eb:(192,536),
            0x2ec:((17<<48)|(17<<32)|(128<<16)|256,(13<<48)|(19<<32)|(64<<16)|2496),
            0x2a0:(0x603,1),0x2a1:(292,1),0x2a2:(0,0),0x2a3:(0,16),0x2a4:(0x0c530690,1),0x2a5:(0,1)})
        return data

    def test_fragment_needs_exact_pixels_code_guard_and_independent_job_irqs(self):
        data=self.fragment_fixture()
        r=gpu_result.summarize(data,True)['shader_probe']
        self.assertTrue(r['shader_execution_verified']);self.assertEqual(r['checked_pixels'],536)
        self.assertFalse(r['accelerated_ready']);self.assertFalse(r['scanout_verified'])
        for tag in (*range(0x2e0,0x2ed),*range(0x2a0,0x2a6),0x280,1):
            if tag==0x2e1:continue # last register is diagnostic, not a completion proof
            d={k:v for k,v in data.items() if k!=tag}
            self.assertFalse(gpu_result.summarize(d,True)['shader_probe']['shader_execution_verified'],hex(tag))
        for tag,values in ((0x2e0,(0x30f,True)),(0x2e9,(0x48021000,0x104000)),
                (0x2ea,(12288,True)),(0x2ea,(12288,0)),(0x2ea,(12288,2**64-1)),
                (0x2eb,(192,535)),(0x2e3,(0xff00ff00ff00ff00,)*2),(0x2a0,(0x503,1)),
                (0x2e7,(100,42)),(0x2e8,(43,1))):
            r=gpu_result.summarize({**data,tag:values},True)['shader_probe']
            self.assertFalse(r['shader_execution_verified'],(tag,values))


    def test_sampled_pixels_source_mapping_and_schema_cannot_be_inferred_from_flat(self):
        flat=self.fragment_fixture()
        self.assertFalse(gpu_result.summarize(flat,True)['shader_probe']['texture_sampling_verified'])
        data={**flat,0x2e0:(0x30f,2),0x2e3:(0xff58002cff47001f,)*2,
            0x2e4:(0xff875900ff765400,)*2,0x2ea:(16384,1),0x2ed:(0x48022000,0x101000)}
        result=gpu_result.summarize(data,True)['shader_probe']
        self.assertTrue(result['texture_sampling_verified'])
        self.assertTrue(result['varyings_and_ubo_verified'])
        self.assertEqual(result['batch']['mapped_leaf_pages'],4)
        self.assertEqual(result['checked_pixels'],536)
        self.assertFalse(result['accelerated_ready'])
        for tag in (*range(0x2e0,0x2ee),*range(0x2a0,0x2a6),0x280,1):
            if tag==0x2e1:continue
            altered={k:v for k,v in data.items() if k!=tag}
            self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['texture_sampling_verified'],hex(tag))
        for tag,values in [(0x2e0,(0x30f,1)),(0x2e0,(0x30f,3)),(0x2ea,(12288,1)),
                (0x2ed,(0x48021000,0x101000)),(0x2ed,(0x48022000,0x104000)),
                (0x2e3,(0xffff00ffffff00ff,)*2),(0x2ea,(16384,False)),(0x2a0,(0x503,1))]:
            altered={**data,tag:values}
            self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['texture_sampling_verified'],(tag,values))
        self.assertFalse(gpu_result.summarize({**flat,0x2ed:data[0x2ed]},True)['shader_probe']['shader_execution_verified'])

    def effects_fixture(self):
        return {**self.fragment_fixture(),0x2e0:(0x30f,3),
            0x2e3:(0xff00ff00ff00ff00,)*2,0x2e4:(0xff856467ff856261,)*2,
            0x2ea:(16384,1),0x2eb:(2144,536),0x2ed:(0x48022000,0x101000),0x2ee:(1,247)}

    def test_effects_require_both_programs_complete_pixels_and_a_scoped_error_receipt(self):
        data=self.effects_fixture()
        r=gpu_result.summarize(data,True)['shader_probe']
        for name in ('compositor_effects_verified','clipping_opacity_verified','horizontal_blur_verified',
                     'shader_execution_verified','texture_sampling_verified','varyings_and_ubo_verified'):
            self.assertTrue(r[name],name)
        self.assertEqual(r['blur_max_rgb_error'],0)
        self.assertEqual(r['checked_pixels'],536)
        self.assertEqual(r['batch']['mapped_leaf_pages'],4)
        self.assertFalse(r['accelerated_ready']);self.assertFalse(r['scanout_verified'])
        for tag in (*range(0x2e0,0x2ef),*range(0x2a0,0x2a6),0x280,1):
            if tag==0x2e1:continue
            altered={k:v for k,v in data.items() if k!=tag}
            self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['compositor_effects_verified'],hex(tag))
        changes=[(0x2e0,(0x30f,2)),(0x2e0,(0x30f,4)),(0x2eb,(192,536)),(0x2eb,(2144,535)),
            (0x2ea,(12288,1)),(0x2ea,(16384,0)),(0x2ed,(0x48021000,0x101000)),
            (0x2ee,(True,247)),(0x2ee,(0,247)),(0x2ee,(2,247)),(0x2ee,(1,248)),
            (0x2ee,(1,(2<<32)|247)),(0x2ee,(1,-1)),(0x2ee,(1,1<<64)),
            (0x2e4,(0xff856467ff856262,0xff856467ff856261)), # error missing from receipt
            (0x2e3,(0xff00ff00ff00ff01,0xff00ff00ff00ff00)), # layer remains exact
            (0x2e4,(0xfe856467ff856261,0xff856467ff856261)), # alpha remains exact
            (0x2e4,(0xff856467ff856261,0xff856467ff856262)), # reference cannot change
            (0x2e7,(24576,1)),(0x2e8,(2,1))]
        for tag,values in changes:
            altered={**data,tag:values}
            self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['shader_execution_verified'],(tag,values))

    def test_blur_tolerance_is_limited_to_one_rgb_unit_with_exact_alpha(self):
        data=self.effects_fixture();data[0x2ee]=(1,(1<<32)|247)
        expected=data[0x2e4][1]
        for shift in (0,8,16,32,40,48):
            for delta in (-1,1):
                altered={**data,0x2e4:(expected+delta*(1<<shift),expected)}
                self.assertTrue(gpu_result.summarize(altered,True)['shader_probe']['compositor_effects_verified'])
                altered[0x2e4]=(expected+delta*(2<<shift),expected)
                self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['shader_execution_verified'])
        for shift in (24,56):
            altered={**data,0x2e4:(expected-(1<<shift),expected)}
            self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['shader_execution_verified'])
        flat=self.fragment_fixture()
        self.assertFalse(gpu_result.summarize({**flat,0x2ee:(1,247)},True)['shader_probe']['shader_execution_verified'])
        sampled={**flat,0x2e0:(0x30f,2),0x2e3:(0xff58002cff47001f,)*2,
            0x2e4:(0xff875900ff765400,)*2,0x2ea:(16384,1),0x2ed:(0x48022000,0x101000)}
        self.assertFalse(gpu_result.summarize({**sampled,0x2ee:(1,247)},True)['shader_probe']['shader_execution_verified'])
        sampled[0x2e4]=(sampled[0x2e4][0]+1,sampled[0x2e4][1])
        self.assertFalse(gpu_result.summarize(sampled,True)['shader_probe']['shader_execution_verified'])

    def materials_fixture(self):
        return {**self.fragment_fixture(),0x2e0:(0x30f,4),
            0x2e3:(0x267d4225007d4225,)*2,0x2e4:(0xff00ff00ff00ff00,)*2,
            0x2ea:(16384,1),0x2eb:(4048,536),0x2ed:(0x48022000,0x101000),0x2ef:(1,536)}

    def test_materials_need_their_own_complete_versioned_receipt(self):
        data=self.materials_fixture()
        r=gpu_result.summarize(data,True)['shader_probe']
        for name in ('rounded_gradient_verified','glass_refraction_verified',
                     'shader_execution_verified','texture_sampling_verified','varyings_and_ubo_verified'):
            self.assertTrue(r[name],name)
        self.assertEqual(r['material_max_rgba_error'],0)
        self.assertEqual(r['material_rgba_tolerance'],1)
        self.assertEqual(r['checked_pixels'],536)
        self.assertEqual(r['batch']['mapped_leaf_pages'],4)
        self.assertIsNone(r['blur_max_rgb_error'])
        for name in ('horizontal_blur_verified','clipping_opacity_verified','accelerated_ready','scanout_verified'):
            self.assertFalse(r[name],name)
        for tag in (*range(0x2e0,0x2ee),0x2ef,*range(0x2a0,0x2a6),0x280,1):
            if tag==0x2e1:continue
            altered={k:v for k,v in data.items() if k!=tag}
            self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['shader_execution_verified'],hex(tag))
        for tag,values in [(0x2e0,(0x30f,3)),(0x2e0,(0x30f,5)),(0x2eb,(2144,536)),
                (0x2ea,(12288,1)),(0x2eb,(4048,535)),(0x2ef,(True,536)),(0x2ef,(1,True)),
                (0x2ef,(2,536)),(0x2ef,(0,536)),(0x2ef,(1,535)),(0x2ef,(1,(2<<32)|536)),
                (0x2ef,(1,-1)),(0x2ef,(1,1<<64)),(0x2ee,(1,247)),
                (0x2e3,(data[0x2e3][0]+1,data[0x2e3][1])), # missing error in receipt
                (0x2e3,(data[0x2e3][0]+1,data[0x2e3][1]+1)), # changed reference
                (0x2ed,(0x48022000,0x102000)),(0x2e7,(24576,1)),(0x2e8,(2,1))]:
            self.assertFalse(gpu_result.summarize({**data,tag:values},True)['shader_probe']['shader_execution_verified'],(tag,values))

    def test_material_error_is_scoped_to_active_channels_and_not_older_modes(self):
        data=self.materials_fixture();data[0x2ef]=(1,(1<<32)|536)
        for tag,shifts in ((0x2e3,range(0,64,8)),):
            expected=data[tag][1]
            for shift in shifts:
                # Each selected byte has room for +2, including UI alpha=0.
                altered={**data,tag:(expected+(1<<shift),expected)}
                self.assertTrue(gpu_result.summarize(altered,True)['shader_probe']['shader_execution_verified'],(tag,shift))
                altered[tag]=(expected+(2<<shift),expected)
                self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['shader_execution_verified'],(tag,shift))
        # Neither first-word glass pixel is covered by the widened fixture.
        for shift in range(0,64,8):
            expected=data[0x2e4][1]
            altered={**data,0x2e4:(expected^(1<<shift),expected)}
            self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['shader_execution_verified'])
        flat=self.fragment_fixture()
        sampled={**flat,0x2e0:(0x30f,2),0x2e3:(0xff58002cff47001f,)*2,
            0x2e4:(0xff875900ff765400,)*2,0x2ea:(16384,1),0x2ed:(0x48022000,0x101000)}
        for old in (flat,sampled,self.effects_fixture()):
            self.assertTrue(gpu_result.summarize(old,True)['shader_probe']['shader_execution_verified'])
            self.assertFalse(gpu_result.summarize({**old,0x2ef:(1,536)},True)['shader_probe']['shader_execution_verified'])

    def test_vertex_batch_has_distinct_geometry_slot_and_exact_completion_receipt(self):
        data=self.fragment_fixture()
        data.update({0x2e0:(0x30f,5),0x2a0:(0x603,2),0x2a1:(292,2),
            0x2e3:(0x41000000c0800000,)*2,0x2e4:(0x4210000041a00000,)*2,
            0x2ea:(16384,1),0x2eb:(1520,12),0x2ed:(0x48022000,0x101000),
            0x2ec:((4<<48)|(9<<32)|(144<<16)|256,(8<<48)|(9<<32)|(144<<16)|1024),
            0x2f0:(1,432)})
        result=gpu_result.summarize(data,True)['shader_probe']
        self.assertTrue(result['instanced_vertex_execution_verified'])
        self.assertEqual(result['checked_vertices'],12)
        self.assertEqual(result['vertex_components_verified'],432)
        for key in ('texture_sampling_verified','tiler_verified','scanout_verified','accelerated_ready'):
            self.assertFalse(result[key])
        self.assertEqual(result['checked_pixels'],0)
        for tag in range(0x2e0,0x2ee):
            if tag in data:
                altered={k:v for k,v in data.items() if k!=tag}
                self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['shader_execution_verified'],tag)
        for tag,values in [(0x2f0,(True,432)),(0x2f0,(1,431)),(0x2f0,(2,432)),
                (0x2a0,(0x603,1)),(0x2a1,(292,1)),(0x2eb,(1520,536)),
                (0x2e3,(0x41000000c0800001,0x41000000c0800000)),(0x2ee,(1,247)),(0x2ef,(1,536)),
                (0x2e0,(0x30f,4)),(0x2ec,((17<<48)|(17<<32)|(128<<16)|256,(13<<48)|(19<<32)|(64<<16)|2496))]:
            self.assertFalse(gpu_result.summarize({**data,tag:values},True)['shader_probe']['shader_execution_verified'],(tag,values))
        for old in (self.fragment_fixture(),self.effects_fixture(),self.materials_fixture()):
            self.assertFalse(gpu_result.summarize({**old,0x2f0:(1,432)},True)['shader_probe']['shader_execution_verified'])

    def raster_fixture(self):
        return {**self.fragment_fixture(),0x2e0:(0x30f,6),0x2a0:(0x603,3),0x2a1:(292,1),
            0x2e3:(0xff00ff00ff00ff00,)*2,0x2e4:(0xff0000ffff0000ff,)*2,
            0x2ea:(49152,1),0x2eb:(3456,323),0x2ed:(0x48022000,0x101000),
            0x2ec:((19<<48)|(17<<32)|(128<<16)|256,(4<<48)|(9<<32)|(144<<16)),
            0x2f1:(1,(16384<<32)|144)}

    def test_raster_requires_full_vertex_pixel_workspace_and_lifecycle_receipts(self):
        data=self.raster_fixture()
        result=gpu_result.summarize(data,True)['shader_probe']
        for key in ('shader_execution_verified','tiler_verified','tiler_workspace_bounds_verified',
                    'varyings_and_ubo_verified','job_irq_verified'):
            self.assertTrue(result[key],key)
        self.assertEqual(result['checked_pixels'],323)
        self.assertEqual(result['checked_vertices'],4)
        self.assertEqual(result['vertex_components_verified'],144)
        self.assertEqual(result['tiler_heap_bytes'],16384)
        self.assertEqual(result['batch']['mapped_leaf_pages'],10)
        for key in ('texture_sampling_verified','instanced_vertex_execution_verified',
                    'scanout_verified','accelerated_ready','glass_refraction_verified'):
            self.assertFalse(result[key],key)
        for tag in (*range(0x2e0,0x2ee),*range(0x2a0,0x2a6),0x2f1,0x280,0x270,0x220,1):
            altered={k:v for k,v in data.items() if k!=tag}
            self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['tiler_verified'],hex(tag))
        changes=[(0x2e0,(0x30f,5)),(0x2a0,(0x603,1)),(0x2a0,(0x603,2)),(0x2a1,(292,2)),
            (0x2a5,(1,1)),(0x2ea,(16384,1)),(0x2ea,(49152,0)),(0x2ea,(49152,True)),
            (0x2eb,(3456,322)),(0x2eb,(3423,323)),(0x2ed,(0x48022000,0x102000)),
            (0x2e3,(data[0x2e3][0]+1,data[0x2e3][1])),
            (0x2e4,(data[0x2e4][0]+1,data[0x2e4][1])),
            (0x2e4,(data[0x2e4][0]+1,data[0x2e4][1]+1)),
            (0x2ee,(1,247)),(0x2ef,(1,536)),(0x2f0,(1,432)),
            (0x2f1,(True,(16384<<32)|144)),(0x2f1,(1,(16384<<32)|143)),
            (0x2f1,(1,(32768<<32)|144)),(0x2f1,(0,(16384<<32)|144)),
            (0x2e7,(24576,1)),(0x2e8,(2,1)),(0x2e5,((9<<32)|2,0)),
            (0x220,(0,0)),(0x221,((3<<16),2))]
        for tag,values in changes:
            self.assertFalse(gpu_result.summarize({**data,tag:values},True)['shader_probe']['shader_execution_verified'],(tag,values))
        for old in (self.fragment_fixture(),self.effects_fixture(),self.materials_fixture()):
            altered={**old,0x2f1:(1,(16384<<32)|144)}
            self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['shader_execution_verified'])

    def test_raster_v2_budget_and_retired_cursors_are_versioned_and_bounded(self):
        old=self.raster_fixture()
        data={**old,0x2e0:(0x30f,7),0x2ea:(557056,1),
              0x2f1:(2,(524288<<32)|144),0x2f2:(0x106100,0x185f00)}
        result=gpu_result.summarize(data,True)['shader_probe']
        self.assertTrue(result['tiler_verified'])
        self.assertEqual(result['tiler_heap_bytes'],524288)
        self.assertEqual(result['tiler_heap_used_after_retirement'],512)
        self.assertEqual(result['batch']['mapped_leaf_pages'],134)
        self.assertIsNone(gpu_result.summarize(old,True)['shader_probe']['tiler_heap_used_after_retirement'])
        for tag in (0x2f1,0x2f2,0x2ea):
            altered={k:v for k,v in data.items() if k!=tag}
            self.assertFalse(gpu_result.summarize(altered,True)['shader_probe']['tiler_verified'])
        for tag,values in [(0x2e0,(0x30f,6)),(0x2e0,(0x30f,8)),
            (0x2ea,(49152,1)),(0x2f1,(1,(524288<<32)|144)),
            (0x2f1,(2,(16384<<32)|144)),(0x2f2,(True,0x186000)),
            (0x2f2,(0x105fff,0x186000)),(0x2f2,(0x106000,0x186001)),
            (0x2f2,(0x186000,0x106000)),(0x2f2,((1<<64)-1,)*2)]:
            result=gpu_result.summarize({**data,tag:values},True)['shader_probe']
            self.assertFalse(result['tiler_verified'],(tag,values))
            self.assertIsNone(result['tiler_heap_used_after_retirement'])
        self.assertFalse(gpu_result.summarize({**old,0x2f2:data[0x2f2]},True)['shader_probe']['tiler_verified'])

    def test_tiler_oom_preserves_failure_and_unknown_usage(self):
        data={**self.raster_fixture(),0x2e0:(0x05010100,6),
              0x2e5:((5<<32)|2,0x60),0x2ea:(49152,(1<<64)-1)}
        result=gpu_result.summarize(data,True)['shader_probe']
        self.assertEqual(result['batch']['diagnostics']['job_exception'],'out-of-memory')
        self.assertFalse(result['tiler_verified'])
        self.assertIsNone(result['tiler_heap_used_after_retirement'])
        for status in (0,0x41,0xffffffff):
            r=gpu_result.summarize({**data,0x2e5:((5<<32)|2,status)},True)['shader_probe']
            self.assertIsNone(r['batch']['diagnostics']['job_exception'])

if __name__ == '__main__': unittest.main()
