from pathlib import Path
import hashlib
import json
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import core_preview as preview
import core_check
from test_observations import record


class CorePreviewContracts(unittest.TestCase):
    def test_native_scene_binary_requires_its_explicit_offline_path(self):
        marker = b"OGEN_NATIVE_SCENE_PREVIEW_V1" + b"OGEN_PUBLIC_SCENE_PIXEL_READBACK_V1"
        preview.require_native_scene_mode(marker, True)
        preview.require_native_scene_mode(b"OGEN_NATIVE_SCENE_DISABLED_V1", False)
        for raw, declared in ((marker, False), (b"unrelated", True), (marker, 1)):
            with self.assertRaises(ValueError):
                preview.require_native_scene_mode(raw, declared)

    def fixture(self):
        return [record(1,0x0101010101010101,0x0101010101010101),
            record(0x90,preview.CORE,preview.HEAP_END),record(0x91,0x30d8181d,preview.CORE),
            record(0x95,800,1280),record(0x94,3,13000000),record(0x97,585000000,1400)]

    def layout_fixture(self):
        data=bytearray(512);data[192]=8;data[185]=1;data[179]=0x48;data[212:216]=(61071360).to_bytes(4,'little')
        values=self.fixture()+[record(0x120,0x81,0),record(0x121,0,0),record(0x122,0,0),
            record(0x130,5,0),record(0x131,0x900,0x1100),record(0x132,512,1<<32),
            record(0x133,61071360,8|(1<<16)),record(0x134,1,512)]
        values += [record(0x150+i,int.from_bytes(data[i*16:i*16+8],'little'),int.from_bytes(data[i*16+8:i*16+16],'little')) for i in range(32)]
        crc=0xce949110
        return values+[record(0x140,6,0),record(0x141,0,0xeab86569|(1<<32)),
            record(0x142,1,0xa458e979|(1<<32)),record(0x143,61071359,0x1af51221|(1<<32)),
            record(0x144,crc|(crc<<32),0x12345678),record(0x145,34,61071326),record(0x146,2,61071327),
            record(0x147,128|(128<<32),crc|(crc<<32)),record(0x148,35|(35<<32),32|(32<<32)),record(0x149,67,67),
            record(0x14a,5|(512<<16)|(1<<32),0x900|(0x1100<<32)),record(0x14b,61071358,0)]

    def test_first_frame_is_distinguished_from_a_running_core_and_completed_preview(self):
        values=self.fixture();result=preview.summarize([],values,"01"*16)
        self.assertTrue(result["shared_core_main_loop"])
        self.assertTrue(result["preview_duration_completed"])
        self.assertFalse(result["production_installed"])
        self.assertFalse(result["input_available"])
        for missing in (0x90,0x91,0x94,0x95):
            changed=[line for line in values if f"stage={missing:08x}" not in line]
            self.assertFalse(preview.summarize([],changed,"01"*16)["shared_core_main_loop"])
        frame_only=values[:4]
        result=preview.summarize([],frame_only,"01"*16)
        self.assertTrue(result["shared_core_first_frame"])
        self.assertFalse(result["shared_core_main_loop"])

    def test_nonce_cpu_protection_and_full_duration_are_required(self):
        values=self.fixture()
        for changed in (record(0x91,0x1005,preview.CORE),record(0x90,preview.CORE,preview.HEAP_END+4096),record(0x95,480,800)):
            self.assertFalse(preview.summarize([],values+[changed],"01"*16)["shared_core_main_loop"])
        self.assertFalse(preview.summarize(values,values,"01"*16)["shared_core_main_loop"])
        self.assertFalse(preview.summarize([],values,"02"*16)["shared_core_main_loop"])
        self.assertFalse(preview.summarize([],values+[record(0x97,584999999,1400)],"01"*16)["preview_duration_completed"])

    def test_arm64_trampoline_keeps_firmware_pointer_and_kernel_span_separate(self):
        profile=preview.contract();raw=preview.wrapped(bytes(4096),profile)
        self.assertEqual(raw[56:60],b"ARMd")
        self.assertEqual(struct.unpack_from("<Q",raw,8)[0],0x80000)
        self.assertEqual(struct.unpack_from("<Q",raw,16)[0],preview.HEAP_END-profile.load_address)
        # Decode MOVZ's Rd/shift/immediate, then BR's Rn. Only x1 is written;
        # x0 remains the incoming DTB pointer when reaching the real Rust core.
        mov,branch=struct.unpack_from("<2I",raw,64)
        self.assertEqual(mov&31,1)
        self.assertEqual(((mov>>5)&0xffff) << (((mov>>21)&3)*16),preview.CORE)
        self.assertEqual((branch>>5)&31,1)
        self.assertFalse(any(raw[72:preview.CORE-profile.load_address]))
        from device_support.probe_profile import ProbeProfile
        from device_support.catalog import load
        self.assertEqual(ProbeProfile.load(load("mt6763-tablet")).maximum_memory_bytes,0x180000)

    def test_handoff_model_requires_fresh_nonce_and_every_pre_hardware_contract(self):
        values=[record(1,0x0101010101010101,0x0101010101010101),
                record(0x8a,0x54000000,151962),record(0x8b,13000000,0x30d00800),
                record(0x8c,0x7f140000,0xdb0000),record(0x90,preview.CORE,preview.HEAP_END)]
        self.assertTrue(core_check.accepted(values,"01"*16))
        self.assertFalse(core_check.accepted(values,"02"*16))
        for index in range(len(values)):
            self.assertFalse(core_check.accepted(values[:index]+values[index+1:],"01"*16))
        for invalid in (record(0x8b,62500000,0x30d00800),record(0x8b,13000000,0x30d00805),
                        record(0x8a,0x54000000,0x80001),record(0x8c,0x7f000000,0x1000000)):
            self.assertFalse(core_check.accepted(values+[invalid],"01"*16))
        elf=core_check.loader()
        self.assertGreaterEqual(core_check.LOADER,preview.HEAP_END)
        self.assertEqual(struct.unpack_from("<Q",elf,24)[0],core_check.LOADER)

    def test_fault_evidence_is_nonce_bound_and_invalidates_a_completed_preview(self):
        values=self.fixture()+[record(0xe1,0x9600000f,0x40200100),record(0xe2,0x7fef0000,0)]
        result=preview.summarize([],values,"01"*16)
        self.assertEqual(result["exception"],{"syndrome":0x9600000f,"pc":0x40200100,"address":0x7fef0000})
        self.assertEqual(result["fault_stage"],0xe1)
        self.assertFalse(result["preview_duration_completed"])
        unrelated=preview.summarize([],values,"02"*16)
        self.assertIsNone(unrelated["exception"])
        self.assertIsNone(unrelated["fault_stage"])

    def test_usb_gate_rejects_other_image_dtb_missing_level_and_false_hardware_claims(self):
        checksum="ab"*32
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);snapshot=root/"snapshot";snapshot.mkdir()
            (snapshot/"runtime.dtb").write_bytes(b"fixture")
            path=root/"artifacts/devices/mt6763-tablet"/("native-core-"+checksum[:16]+"-handoff-qemu.json")
            path.parent.mkdir(parents=True)
            report={"schema":1,"kind":"qemu-only-native-core-handoff","image_sha256":checksum,
                    "runtime_dtb_sha256":hashlib.sha256(b"fixture").hexdigest(),"device_mutations":False,
                    "native_tablet_execution_confirmed":False,"physical_controller_emulation":False,
                    "full_core_boot_confirmed":False,"results":[{"entry_el":1,"early_contract_passed":True},
                                                                {"entry_el":2,"early_contract_passed":True}]}
            with patch.object(preview.port,"ROOT",root):
                path.write_text(json.dumps(report))
                preview.require_handoff_check({"sha256":checksum},snapshot)
                for field,invalid in (("image_sha256","cd"*32),("runtime_dtb_sha256","ef"*32),
                        ("results",report["results"][:1]),("full_core_boot_confirmed",True),
                        ("native_tablet_execution_confirmed",True)):
                    path.write_text(json.dumps(dict(report,**{field:invalid})))
                    with self.assertRaises(ValueError):
                        preview.require_handoff_check({"sha256":checksum},snapshot)

    def test_i2c_survey_does_not_masquerade_as_working_calibrated_touch(self):
        values=self.fixture()+[record(0xa0,0x800,0),record(0xa2,0x5a5a5a5a,0),
                record(0xa3,0x1234,8),record(0xa4,0,0),record(0xa6,0x800,0)]
        survey=preview.summarize([],values,"01"*16)["touch_transport_survey"]
        self.assertTrue(survey["clock_restored"])
        self.assertTrue(survey["firmware_ready"])
        self.assertTrue(survey["frame_read_ok"])
        self.assertFalse(survey["native_ui_input_available"])
        self.assertIsNone(preview.summarize([],values,"02"*16)["touch_transport_survey"])
        error=preview.summarize([],self.fixture()+[record(0xa0,0x800,0),record(0xa2,0,6)],"01"*16)["touch_transport_survey"]
        self.assertFalse(error["firmware_ready"])
        self.assertFalse(error["frame_read_ok"])
        self.assertEqual(error["transport_error"],6)

    def test_native_dependency_fields_are_nonce_bound_and_never_guessed_when_missing(self):
        values=self.fixture()+[record(0xb1,0, (3<<18)),record(0xb2,0x1100,0),record(0xb3,0,0x1100),
                record(0xb8,0x5630,0),record(0xb9,0,0),record(0xba,0,0),record(0xbb,9<<8,0),
                record(0xa0,0,0),record(0xa2,0,6),record(0xac,2,0)]
        report=preview.summarize([],values,"01"*16)
        dependency=report['touch_dependency_survey']
        self.assertEqual(dependency['mode_prepared'],{'sda':1,'scl':1})
        self.assertTrue(dependency['mode_restored'])
        self.assertFalse(dependency['rail_actual_enabled'])
        self.assertEqual(dependency['rail_voltage_uv'],2800000)
        self.assertFalse(dependency['pmic_register_writes'])
        self.assertEqual(report['touch_transport_survey']['controller_status_raw'],2)
        self.assertIsNone(preview.summarize([],values,"02"*16)['touch_dependency_survey'])
        partial=preview.summarize([],self.fixture()+[record(0xb1,0,0)],"01"*16)['touch_dependency_survey']
        self.assertIsNone(partial['rail_actual_enabled'])
        self.assertIsNone(partial['mode_restored'])

    def test_qmp_empty_timeout_and_oversize_response_are_distinguishable(self):
        monitor=core_check.Monitor.__new__(core_check.Monitor)
        monitor.buffer=b''
        with patch.object(core_check.time,'monotonic',side_effect=[0,9]):
            with self.assertRaisesRegex(RuntimeError,'timeout'):monitor.receive()
        monitor.buffer=b'x'*65537+b'\n'
        with self.assertRaisesRegex(RuntimeError,'65536 bytes'):monitor.receive()

    def test_loader_error_preserves_first_transaction_and_power_context(self):
        values=self.fixture()+[record(0xc1,8,(1<<63)|(0xf0<<32)|4),
                record(0xc2,0x28|(2<<16)|(5<<32)|(1<<48),0x80|(0x31f<<32)|(0xdf<<48)),
                record(0xc9,1,0),record(0xca,0x8000,0),record(0xcb,0x900,0)]
        failure=preview.summarize([],values,'01'*16)['first_touch_transfer_failure']
        self.assertEqual((failure['write_index'],failure['register'],failure['payload_bytes']),(8,0xf0,4))
        self.assertEqual(failure['delay_len'],2)
        self.assertEqual(failure['rail_at_error']['actual']['value'],0x8000)
        self.assertIsNone(preview.summarize([],values,'02'*16)['first_touch_transfer_failure'])

    def test_later_bus_errors_and_actual_rail_state_override_successful_entry_read(self):
        values=self.fixture()+[record(0xb1,0x1100,3<<18),record(0xb2,0x1100,0),
                record(0xbc,1,0),record(0xa0,0,0),record(0xa2,0,0),record(0xab,0,6),
                record(0xc1,1,(1<<63)|(0xe0<<32)|1),record(0xca,0x8000,0)]
        result=preview.summarize([],values,'01'*16)
        self.assertEqual(result['peripheral_observations'][0]['bus_error'],6)
        self.assertTrue(result['peripheral_observations'][0]['power_ready'])
        self.assertIn('peripheral-bus-error',{f['code'] for f in result['device_lab_findings']})
        for value,error,expected in [(0,0,False),(0,5,None)]:
            result=preview.summarize([],values+[record(0xca,value,error)],'01'*16)
            self.assertIs(result['peripheral_observations'][0]['power_ready'],expected)

    def test_grouped_transfer_cases_do_not_become_a_selected_or_working_touch_by_default(self):
        values=self.fixture()+[record(0xd0,2|(6<<8),2|(1<<16)|(0x28<<48)),
                record(0xd1,0,1|(0x28<<48)),record(0xd4,1,2)]
        result=preview.summarize([],values,'01'*16)
        failed,passed=result['touch_register_self_tests']
        self.assertEqual((failed['phase'],failed['error'],failed['start']),(2,6,1))
        self.assertTrue(passed['write_readback_verified'])
        self.assertTrue(passed['reset_acknowledged'])
        self.assertEqual(result['selected_touch_transport_case'],1)
        self.assertFalse(result['input_available'])
        self.assertIsNone(preview.summarize([],values+[record(0xd4,1,0)],'01'*16)['selected_touch_transport_case'])
        self.assertEqual(preview.summarize([],values,'02'*16)['touch_register_self_tests'],[])

    def test_calibration_requires_five_anchors_and_independent_checks_before_hal_success(self):
        from device_support.lab_calibration import targets
        values=self.fixture()+[record(0x100,5,0),record(0x101,(800<<32)|1280,0),record(0x103,(3<<32)|2,(10<<32)|1)]
        for i,(x,y) in enumerate(targets(800,1280)):
            values.append(record(0x110+i,((y+100)<<32)|(1800-x),(x<<32)|y))
        result=preview.summarize([],values,'01'*16)
        self.assertTrue(result['touch_calibration']['complete']);self.assertTrue(result['input_available'])
        self.assertEqual(result['touch_calibration']['source'],'guided-native')
        self.assertEqual(result['touch_calibration']['hal_delivered']['move'],10)
        self.assertFalse(preview.summarize([],values[:-1],'01'*16)['input_available'])
        self.assertFalse(preview.summarize([],values+[record(0x101,(800<<32)|1280,1025)],'01'*16)['input_available'])
        self.assertEqual(preview.summarize([],values+[record(0x105,1,0)],'01'*16)['touch_calibration']['source'],'build-profile')
        self.assertIsNone(preview.summarize([],values,'02'*16)['touch_calibration'])

    def test_msdc_register_survey_never_claims_a_working_card_or_block_driver(self):
        values=self.fixture()+[record(0x120,0x81,0),record(0x121,0,0),record(0x122,0x1234<<32,7)]
        result=preview.summarize([],values,'01'*16)['storage_controller_survey']
        self.assertTrue(result['clock_stable']);self.assertTrue(result['idle'])
        self.assertFalse(result['register_writes']);self.assertFalse(result['card_commands'])
        self.assertFalse(result['block_reads']);self.assertFalse(result['native_block_available'])
        self.assertIsNone(preview.summarize([],values,'02'*16)['storage_controller_survey'])
        incomplete=values[:-1];self.assertIsNone(preview.summarize([],incomplete,'01'*16)['storage_controller_survey'])
        gated=preview.summarize([],self.fixture()+[record(0x123,0x44,0),record(0x124,1,0)],'01'*16)
        self.assertTrue(gated['storage_controller_survey']['skipped_unclocked_host'])
        self.assertFalse(gated['storage_controller_survey']['snapshot_collected'])
        self.assertIsNone(gated['storage_controller_survey']['clock_stable'])
        self.assertIn('storage-host-clock-gated',{f['code'] for f in gated['device_lab_findings']})

    def test_card_info_requires_complete_crc_checked_transfer_and_never_grants_a_volume(self):
        values=self.fixture()+[record(0x130,5,0),record(0x131,0x900,0x1100),
                record(0x132,512,1<<32),record(0x133,61071360,8|(2<<8)|(1<<16))]
        result=preview.summarize([],values,'01'*16)['storage_card_info']
        self.assertTrue(result['complete']);self.assertTrue(result['configuration_restored'])
        self.assertEqual(result['capacity_bytes'],61071360*512)
        self.assertFalse(result['flash_writes']);self.assertFalse(result['block_reads'])
        self.assertFalse(result['native_block_available'])
        self.assertIsNone(preview.summarize([],values,'02'*16)['storage_card_info'])
        for changed in (record(0x130,4,0),record(0x130,5,9),record(0x131,0x400900,0x1100),
                        record(0x131,0x900,0x9100),record(0x132,508,1<<32),record(0x132,512,0),
                        record(0x133,0,8|(2<<8)),record(0x133,61071360,255)):
            rejected=preview.summarize([],values+[changed],'01'*16)
            self.assertFalse(rejected['storage_card_info']['complete'])
            self.assertIn('storage-card-info-incomplete',{f['code'] for f in rejected['device_lab_findings']})
        for tag in (0x131,0x132,0x133):
            self.assertFalse(preview.summarize([], [v for v in values if f'stage={tag:08x}' not in v],'01'*16)['storage_card_info']['complete'])

    def test_full_card_configuration_is_private_complete_and_independently_matched(self):
        data=bytearray(512);data[192]=8;data[185]=1;data[179]=0x48;data[33]=1
        data[212:216]=(61071360).to_bytes(4,'little')
        values=self.fixture()+[record(0x130,5,0),record(0x131,0x900,0x1100),record(0x132,512,1<<32),
                record(0x133,61071360,8|(1<<16)),record(0x134,1,512)]
        values += [record(0x150+i,int.from_bytes(data[i*16:i*16+8],'little'),
                                     int.from_bytes(data[i*16+8:i*16+16],'little')) for i in range(32)]
        result=preview.summarize([],values,'01'*16);info=result['storage_card_info']
        self.assertTrue(info['complete']);self.assertTrue(info['transfer_complete'])
        self.assertTrue(info['payload_captured']);self.assertTrue(info['payload_fields_match'])
        self.assertEqual(info['payload_sha256'],hashlib.sha256(data).hexdigest())
        self.assertEqual(result['storage_configuration_hex'],data.hex())
        self.assertEqual(info['configuration']['cache_control'],1)
        self.assertEqual(info['bus_width_code'],0) # Not proof of a one-bit host.
        for changed in (record(0x133,61071360,8|(2<<8)|(1<<16)),record(0x134,2,512),record(0x130,5,11)):
            self.assertFalse(preview.summarize([],values+[changed],'01'*16)['storage_card_info']['complete'])
        for tag in (0x150,0x16f):
            missing=preview.summarize([], [v for v in values if f'stage={tag:08x}' not in v],'01'*16)
            self.assertIsNone(missing['storage_configuration_hex']);self.assertFalse(missing['storage_card_info']['complete'])
        legacy=self.fixture()+[record(0x130,5,11),record(0x131,0x900,0x1100),record(0x132,512,1<<32)]
        info=preview.summarize([],legacy,'01'*16)['storage_card_info']
        self.assertTrue(info['transfer_complete']);self.assertFalse(info['complete'])
        self.assertIsNone(info['revision']);self.assertIsNone(info['bus_width_code'])

    def test_complete_layout_needs_both_full_tables_bounds_exact_reads_and_restored_driver(self):
        values=self.layout_fixture();result=preview.summarize([],values,'01'*16)
        self.assertTrue(result['storage_layout']['complete']);self.assertEqual(result['storage_layout']['used_partitions'],35)
        self.assertTrue(result['storage_controller_survey']['block_reads'])
        self.assertFalse(result['storage_layout']['flash_writes']);self.assertFalse(result['storage_layout']['native_block_available'])
        self.assertIsNone(preview.summarize([],values,'02'*16)['storage_layout'])
        for changed in (record(0x140,5,0),record(0x140,6,9),record(0x149,66,66),record(0x149,67,66),
            record(0x148,35|(34<<32),32|(32<<32)),record(0x147,128|(128<<32),0),
            record(0x146,61000000,61071327),record(0x14a,5|(508<<16)|(1<<32),0x900|(0x1100<<32)),
            record(0x142,1,0xa458e979),record(0x14b,61071358,4)):
            self.assertFalse(preview.summarize([],values+[changed],'01'*16)['storage_layout']['complete'])
        self.assertFalse(preview.summarize([], [v for v in values if 'stage=00000143' not in v],'01'*16)['storage_layout']['complete'])

    def write_fixture(self):
        return self.layout_fixture()+[record(0x170,5,0),record(0x171,16000000,16000001),
            record(0x172,0x1234|(0x5678<<32),0x789a|(0xabcd<<32)),record(0x173,63,3),
            record(0x174,3,3),record(0x175,6|(512<<16)|(1<<32)|(1<<33)|(1<<34),0x900|(0x900<<32)),
            record(0x176,0x1100,2),record(0x177,6,3)]

    def test_volume_needs_full_transfer_commit_barriers_crypto_suite_and_fresh_session(self):
        values=self.layout_fixture()+[record(0x180,4,0),record(0x181,16000000,2048),
            record(0x182,513,259),record(0x183,5,13000000),record(0x184,0x0309,1048576+8192)]
        result=preview.summarize([],values,'01'*16)['storage_volume']
        self.assertTrue(result['complete']);self.assertTrue(result['factory_block_available'])
        self.assertFalse(result['native_block_available']);self.assertFalse(result['system_volume_owned'])
        findings={f['code'] for f in preview.summarize([],values,'01'*16)['device_lab_findings']}
        self.assertIn('storage-volume-ownership-required',findings)
        self.assertNotIn('storage-volume-driver-required',findings)
        self.assertIsNone(preview.summarize([],values,'02'*16)['storage_volume'])
        for changed in (record(0x180,3,0),record(0x180,4,1),record(0x181,16000000,4096),
                        record(0x182,512,259),record(0x182,513,513),record(0x183,4,13000000),
                        record(0x184,0x0209,1048576+8192)):
            self.assertFalse(preview.summarize([],values+[changed],'01'*16)['storage_volume']['complete'])

    def test_write_measurement_requires_exact_scope_all_programming_acknowledgments_and_restoration(self):
        values=self.write_fixture();result=preview.summarize([],values,'01'*16)
        self.assertTrue(result['storage_write']['complete'])
        self.assertTrue(result['storage_controller_survey']['flash_write_attempted'])
        self.assertFalse(result['storage_write']['system_volume_owned'])
        self.assertFalse(result['storage_write']['native_block_available'])
        self.assertFalse(result['storage_write']['power_loss_tested'])
        for tag in range(0x170,0x178):
            changed=[line for line in values if f'stage={tag:08x}' not in line]
            self.assertFalse((preview.summarize([],changed,'01'*16)['storage_write'] or {}).get('complete',False))
        for changed in [record(0x170,5,1),record(0x171,16000001,16000002),record(0x173,31,3),
                        record(0x174,2,3),record(0x175,6|(512<<16)|(1<<32)|(1<<33)|(1<<34),0x900|(0xe00<<32)),
                        record(0x176,0x9100,2),record(0x177,5,3)]:
            self.assertFalse(preview.summarize([],values+[changed],'01'*16)['storage_write']['complete'])

    def test_image_metadata_cannot_downgrade_embedded_native_write_capabilities(self):
        enabled=b'prefix OGEN_NATIVE_WRITE_ENABLED_V1 suffix'
        preview.require_write_mode(enabled,True);preview.require_write_mode(b'legacy read-only image',False)
        for data,flag in [(enabled,False),(enabled+enabled,False),(enabled+enabled,True),(b'no marker',True),(enabled,1)]:
            with self.assertRaises(ValueError):preview.require_write_mode(data,flag)

    def test_lab_usb_is_explicit_and_cannot_hide_in_an_ordinary_or_permanent_image(self):
        enabled=b'prefix OGEN_NATIVE_LAB_USB_REPORT_V1 suffix'
        disabled=b'prefix OGEN_NATIVE_LAB_USB_DISABLED_V1 suffix'
        preview.require_lab_usb_mode(enabled,True)
        preview.require_lab_usb_mode(disabled,False)
        short=b'OGEN_NATIVE_LAB_USB_REPORT_SHORT_V1'
        preview.require_lab_usb_mode(short,True,True)
        for data,enabled_flag,short_flag in ((short,False,False),(short,True,False),
                (enabled,True,True),(short,False,True),(short,True,1),
                (short+enabled,True,True),(short*2,True,True)):
            with self.assertRaises(ValueError):preview.require_lab_usb_mode(data,enabled_flag,short_flag)
        for data,flag in ((enabled,False),(enabled,1),(disabled,True),(enabled*2,True),(enabled*2,False)):
            with self.assertRaises(ValueError):preview.require_lab_usb_mode(data,flag)

    def test_isolated_usb_has_no_touch_payload_ordinary_image_has_exactly_one(self):
        blob=b'exact-controller-firmware'
        preview.require_touch_payload(b'boot '+blob,blob,False)
        preview.require_touch_payload(b'public USB only',blob,True)
        for raw,firmware,mode in ((blob,blob,True),(b'boot',blob,False),
                (blob+blob,blob,False),(b'boot',b'',True),(blob,blob,0)):
            with self.assertRaises(ValueError):preview.require_touch_payload(raw,firmware,mode)

    def test_layout_reference_is_unit_bound_and_compared_independently_from_native_success(self):
        import storage_reference
        result=preview.summarize([],self.layout_fixture(),'01'*16)
        ref={'kind':'ogen-gpt-read-reference','device':'mt6763-tablet','source':'installed-os','flash_writes':False,
            'unit_selector_sha256':'ab'*32,'sectors':61071360,'entry_count':128,'entry_size':128,'used_partitions':35,
            'sector_crc32':[0xeab86569,0xa458e979,0x1af51221],'table_crc32':[0xce949110]*2}
        self.assertTrue(storage_reference.matches(result,ref,'ab'*32))
        self.assertFalse(storage_reference.matches(result,ref,'cd'*32))
        ref['sector_crc32'][0]^=1;self.assertFalse(storage_reference.matches(result,ref,'ab'*32))
        self.assertFalse(storage_reference.matches(result,None,'ab'*32))


if __name__=="__main__":
    unittest.main()
