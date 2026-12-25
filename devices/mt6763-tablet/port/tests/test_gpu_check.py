import struct
import sys
from pathlib import Path
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import gpu_check
import core_preview
import gpu_effects_check
import scanout_check
import scanout_irq_check
from gpu_descriptors import load_v6


class GpuAccessAudit(unittest.TestCase):
    def test_diagnostic_marker_is_explicit_and_never_accepted_as_default(self):
        marker=b'OGEN_NATIVE_GPU_DEPENDENCIES_READ_V1'
        core_preview.require_gpu_mode(marker,True)
        core_preview.require_gpu_mode(b'permanent-ogen',False)
        for raw,flag in [(marker,False),(marker*2,True),(b'',True),(marker,1)]:
            with self.assertRaises(ValueError):core_preview.require_gpu_mode(raw,flag)
        identity=b'OGEN_NATIVE_GPU_ID_POWER_LEASE_V1'
        core_preview.require_gpu_identity_mode(identity,True)
        core_preview.require_gpu_identity_mode(marker,False)
        for raw,flag in [(identity,False),(identity*2,True),(marker,True),(identity,1)]:
            with self.assertRaises(ValueError):core_preview.require_gpu_identity_mode(raw,flag)
        reset=b'OGEN_NATIVE_GPU_RESET_PROBE_V1'
        core_preview.require_gpu_reset_mode(reset,True)
        core_preview.require_gpu_reset_mode(identity,False)
        for raw,flag in [(reset,False),(reset*2,True),(identity,True),(reset,1)]:
            with self.assertRaises(ValueError):core_preview.require_gpu_reset_mode(raw,flag)
        irq=b'OGEN_NATIVE_GPU_IRQ_PROBE_V1'
        core_preview.require_gpu_irq_mode(irq,True)
        core_preview.require_gpu_irq_mode(reset,False)
        for raw,flag in [(irq,False),(irq*2,True),(reset,True),(irq,1)]:
            with self.assertRaises(ValueError):core_preview.require_gpu_irq_mode(raw,flag)
        memory=b'OGEN_NATIVE_GPU_EMPTY_AS_PROBE_V1'
        core_preview.require_gpu_memory_mode(memory,True)
        core_preview.require_gpu_memory_mode(irq,False)
        for raw,flag in [(memory,False),(memory*2,True),(irq,True),(memory,1)]:
            with self.assertRaises(ValueError):core_preview.require_gpu_memory_mode(raw,flag)
        dma=b'OGEN_NATIVE_GPU_PRIVATE_DMA_PROBE_V1'
        core_preview.require_gpu_dma_mode(dma,True)
        core_preview.require_gpu_dma_mode(memory,False)
        for raw,flag in [(dma,False),(dma*2,True),(memory,True),(dma,1)]:
            with self.assertRaises(ValueError):core_preview.require_gpu_dma_mode(raw,flag)
        pixels=b'OGEN_NATIVE_GPU_TILE_CLEAR_PROBE_V2'
        old_pixels=b'OGEN_NATIVE_GPU_TILE_CLEAR_PROBE_V1'
        core_preview.require_gpu_clear_mode(pixels,True)
        core_preview.require_gpu_clear_mode(dma,False)
        for raw,flag in [(pixels,False),(pixels*2,True),(dma,True),(pixels,1),
                         (old_pixels,False),(old_pixels,True),(pixels+old_pixels,True)]:
            with self.assertRaises(ValueError):core_preview.require_gpu_clear_mode(raw,flag)
    def test_fault_diagnostic_cannot_be_enabled_by_metadata_or_enter_permanent_image(self):
        marker=b'OGEN_NATIVE_GPU_MMU_FAULT_PROBE_V1'
        core_preview.require_gpu_fault_mode(marker,True)
        core_preview.require_gpu_fault_mode(b'permanent-ogen',False)
        for raw,flag in [(marker,False),(marker*2,True),(b'',True),(marker,1)]:
            with self.assertRaises(ValueError):core_preview.require_gpu_fault_mode(raw,flag)

    def test_shader_diagnostic_has_no_implicit_enable_path(self):
        marker=b'OGEN_NATIVE_GPU_FLAT_SHADER_PROBE_V1'
        core_preview.require_gpu_shader_mode(marker,True)
        core_preview.require_gpu_shader_mode(b'permanent-ogen',False)
        for raw,flag in [(marker,False),(marker*2,True),(b'',True),(marker,1)]:
            with self.assertRaises(ValueError):core_preview.require_gpu_shader_mode(raw,flag)

    def test_unknown_code_cannot_authorize_register_access(self):
        with self.assertRaisesRegex(ValueError, 'Exact original'):
            gpu_check.inspect(bytes(4096), [])

    def test_display_oracle_refuses_foreign_code_before_loading_an_emulator(self):
        for raw in (b'', bytes(4096), b'OGEN' * 1024):
            with self.subTest(bytes=len(raw)), self.assertRaisesRegex(ValueError, 'Exact original'):
                scanout_check.inspect(raw, [])
            with self.subTest(irq_bytes=len(raw)), self.assertRaisesRegex(ValueError, 'Exact original'):
                scanout_irq_check.inspect(raw, [])

    def test_sampled_shader_requires_its_exact_declared_mode(self):
        marker=b'OGEN_NATIVE_GPU_SAMPLED_SHADER_PROBE_V1'
        flat=b'OGEN_NATIVE_GPU_FLAT_SHADER_PROBE_V1'
        core_preview.require_gpu_shader_mode(marker,True,True)
        for raw,shader,sampled in [(marker,True,False),(flat,True,True),(marker,False,True),
                (marker*2,True,True),(marker+flat,True,True),(marker,True,1),(marker,False,False)]:
            with self.assertRaises(ValueError):core_preview.require_gpu_shader_mode(raw,shader,sampled)

    def test_system_effects_cannot_be_mixed_with_another_shader_mode(self):
        markers=[b'OGEN_NATIVE_GPU_FLAT_SHADER_PROBE_V1',
                 b'OGEN_NATIVE_GPU_SAMPLED_SHADER_PROBE_V1',
                 b'OGEN_NATIVE_GPU_COMPOSITOR_EFFECTS_PROBE_V1',
                 b'OGEN_NATIVE_GPU_COMPOSITOR_MATERIALS_PROBE_V1']
        for i,marker in enumerate(markers):
            core_preview.require_gpu_shader_mode(marker,True,i==1,i==2,i==3)
            for j in range(4):
                if i!=j:
                    with self.assertRaises(ValueError):
                        core_preview.require_gpu_shader_mode(marker,True,j==1,j==2,j==3)
                with self.assertRaises(ValueError):
                    core_preview.require_gpu_shader_mode(marker+markers[j],True,i==1,i==2,i==3)
            for flags in [(False,False,False,False),(True,True,True,False),
                    (True,True,False,True),(True,False,True,True),
                    (False,False,True,False),(False,False,False,True),
                    (True,False,1,False),(True,False,False,1)]:
                with self.assertRaises(ValueError):core_preview.require_gpu_shader_mode(marker,*flags)

    def test_static_call_reader_is_bounded_and_resolves_signed_branches(self):
        raw = struct.pack('<4I', 0, 0x94000002, 0x97fffffe, 0xd65f03c0)
        calls = gpu_check.direct_calls(raw, 4, {12: 'forward', 0: 'backward'})
        self.assertEqual([call['symbol'] for call in calls], ['forward', 'backward'])
        with self.assertRaisesRegex(ValueError, 'bounded return'):
            gpu_check.direct_calls(bytes(4096), 0, {})

    def test_vertex_marker_never_grants_an_implicit_or_mixed_shader_scope(self):
        marker=b'OGEN_NATIVE_GPU_COMPOSITOR_VERTEX_PROBE_V1'
        core_preview.require_gpu_shader_mode(marker,True,vertex=True)
        for flags in ((False,False,False,False,True),(True,False,False,False,False),
                      (True,True,False,False,True),(True,False,True,False,True),
                      (True,False,False,True,True),(True,False,False,False,1)):
            with self.assertRaises(ValueError):core_preview.require_gpu_shader_mode(marker,*flags)
        with self.assertRaises(ValueError):core_preview.require_gpu_shader_mode(marker*2,True,vertex=True)

    def test_vertex_fixture_is_pinned_to_system_program_inputs_and_exact_outputs(self):
        import gpu_vertex_check
        result=gpu_vertex_check.run()
        self.assertEqual(result['vertex_count'],12)
        self.assertFalse(result['native_hardware_tested'])

    def test_native_binding_includes_vertex_code_and_input_fixture(self):
        import installation_image as image
        original=image.native_binding()
        read=image.read
        for name in ('ui.vert.bin','compositor-vertex.inputs','compositor-raster.bindings',
                     'compositor-raster.inputs','compositor-raster.outputs','compositor-raster.rgba'):
            path=image.port.BOARD/'port/src/gpu/shaders'/name
            def changed(candidate,maximum):
                data=read(candidate,maximum)
                return data+b'changed' if candidate==path else data
            with patch.object(image,'read',side_effect=changed):
                self.assertNotEqual(image.native_binding(),original)

    def test_raster_has_a_distinct_unmixed_marker_and_pinned_fixture(self):
        import gpu_raster_check,gpu_raster_probe_check
        marker=b'OGEN_NATIVE_GPU_COMPOSITOR_RASTER_PROBE_V2'
        core_preview.require_gpu_shader_mode(marker,True,raster=True)
        old=b'OGEN_NATIVE_GPU_COMPOSITOR_RASTER_PROBE_V1'
        for raw,declared in ((old,False),(old,True),(old+marker,True)):
            with self.assertRaises(ValueError):
                core_preview.require_gpu_shader_mode(raw,declared,raster=declared)
        for flags in ({'raster':False},{'raster':1},{'raster':True,'vertex':True},
                      {'raster':True,'materials':True},{'raster':True,'sampled':True},
                      {'raster':True,'effects':True}):
            with self.assertRaises(ValueError):core_preview.require_gpu_shader_mode(marker,True,**flags)
        with self.assertRaises(ValueError):core_preview.require_gpu_shader_mode(marker,False,raster=True)
        with self.assertRaises(ValueError):core_preview.require_gpu_shader_mode(marker*2,True,raster=True)
        self.assertTrue(gpu_raster_check.run()['passed'])
        result=gpu_raster_probe_check.run()
        self.assertEqual((result['checked_vertices'],result['checked_pixels']),(4,323))
        self.assertFalse(result['accelerated_ready'])

    def test_raster_layout_and_independent_clipped_pixel_reference(self):
        import gpu_raster_probe_check as raster
        original=raster.COMMAND_REGIONS
        for region in ((192,64,64),(191,64,64),(4096,8,8),(2048,0,8)):
            with patch.object(raster,'COMMAND_REGIONS',original+(region,)):
                with self.assertRaises(ValueError):raster.bindings()
        for field,value in (('WIDTH',33),('HEIGHT',40),('STRIDE',80),('PIXEL_OFFSET',257)):
            with patch.object(raster,field,value):
                with self.assertRaises(ValueError):raster.bindings()
        rgba=raster.pixels()
        for y in range(17):
            for x in range(19):
                expected=bytes((255,0,0,255) if 4<=x<14 and 6<=y<13 else (0,255,0,255))
                self.assertEqual(rgba[(y*19+x)*4:(y*19+x+1)*4],expected,(x,y))

    def test_effects_layout_reserves_alignment_prefetch_and_draw_boundaries(self):
        tree=load_v6()[0]
        gpu_effects_check.validate_layout(tree)
        for field,value in [('STATES',(2048,2784)),('STATES',(2048,1664)),
                ('VERTICES',(2944,3457)),('VERTICES',(2944,3648)),
                ('BUFFERS',(2720,2744)),('UNIFORMS',2896)]:
            with patch.object(gpu_effects_check,field,value):
                with self.assertRaisesRegex(ValueError,'descriptor'):
                    gpu_effects_check.validate_layout(tree)


if __name__ == '__main__': unittest.main()
