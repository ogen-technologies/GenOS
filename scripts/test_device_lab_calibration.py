import copy
import hashlib
import http.client
import json
from pathlib import Path
import sys
import tempfile
import threading
import unittest
from types import SimpleNamespace
from unittest.mock import Mock,patch
sys.path.insert(0,str(Path(__file__).resolve().parent))
from device_support import lab_calibration as calibration,lab_workbench as web,lab_probe
from http.server import ThreadingHTTPServer

def samples():
    return [{'index':i,'raw':[y+100,1800-x],'target':[x,y]}
            for i,(x,y) in enumerate(calibration.targets(800,1280))]
def native():
    return {'device':'mt6763-tablet','fresh_native_session':True,'diagnostic_image_readback_verified':True,
            'unit_selector_sha256':hashlib.sha256(b'selected-unit').hexdigest(),
            'restoration_verified':True,'diagnostic_sha256':'ab'*32,'observation':{'touch_calibration':{
            'source':'guided-native','complete':True,'width':800,'height':1280,'anchors':samples(),
            'validation_residual_sq':0,'hal_delivered':{'down':2,'up':2,'move':10,'cancel':0}}}}
def binding():
    return {'original_fdt_sha256':'cd'*32,'controller_firmware_sha256':'ef'*32,
            'unit_selector_sha256':hashlib.sha256(b'selected-unit').hexdigest(),'display':[800,1280]}

class CalibrationProfiles(unittest.TestCase):
    def test_rotation_inversion_and_independent_validation_match_native_integer_model(self):
        transform=calibration.fit(samples(),800,1280);d=transform['denominator']
        for x,y in [(0,0),(799,1279),(400,640)]:
            rx,ry=y+100,1800-x
            for key,expected in [('x',x),('y',y)]:
                a,b,c=transform[key];self.assertEqual((a*rx+b*ry+c+d//2)//d,expected)
        for mutation in ('extra','reordered','validation','boolean-index'):
            points=samples()
            if mutation=='extra':points.append(points[0])
            elif mutation=='reordered':points[0],points[1]=points[1],points[0]
            elif mutation=='validation':points[3]['raw'][0]+=200
            else:points[0]['index']=False
            with self.assertRaises(ValueError):calibration.fit(points,800,1280)

    def test_fresh_measurements_readback_and_restoration_are_required_to_export(self):
        for key in ['fresh_native_session','diagnostic_image_readback_verified','restoration_verified']:
            value=native();value[key]=False
            with self.assertRaises(ValueError):calibration.profile(value,device='mt6763-tablet',binding=binding())
        value=native();value['observation']['touch_calibration']['source']='build-profile'
        with self.assertRaises(ValueError):calibration.profile(value,device='mt6763-tablet',binding=binding())

    def test_profile_reuse_requires_exact_hardware_scope_and_recomputed_transform(self):
        value=calibration.profile(native(),device='mt6763-tablet',binding=binding())
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/'profile.json';path.write_text(json.dumps(value))
            args={'device':'mt6763-tablet','fdt_sha256':'cd'*32,'firmware_sha256':'ef'*32}
            encoded,decoded=calibration.encode(path,**args)
            self.assertEqual((len(encoded),encoded[:8]),(32,b'OGCAL01\0'))
            self.assertEqual(decoded['scope'],'coordinate-transform-only')
            for key in ('fdt_sha256','firmware_sha256'):
                with self.assertRaises(ValueError):calibration.encode(path,**{**args,key:'aa'*32})
            changed=copy.deepcopy(value);changed['transform']['x'][0]+=1;path.write_text(json.dumps(changed))
            with self.assertRaises(ValueError):calibration.encode(path,**args)

    def test_catalog_never_claims_unknown_hardware_is_calibratable(self):
        self.assertTrue(all(not t['implemented'] for t in calibration.catalog('unknown-board')))
        self.assertEqual([t['id'] for t in calibration.catalog('mt6763-tablet') if t['implemented']],['touch'])
        from device_support.discovery.coverage import DOMAINS
        contracts={domain+'.'+test for domain,_title,_probes,tests in DOMAINS for test in tests}
        for tool in calibration.catalog('mt6763-tablet'):self.assertTrue(set(tool['requires'])<=contracts)
        from dataclasses import replace
        from device_support.lab_adapters import ADAPTERS
        adapter=replace(ADAPTERS['mt6763-tablet'])
        with patch.dict(calibration.ADAPTERS,{'future-board':adapter}):
            self.assertEqual([t['id'] for t in calibration.catalog('future-board') if t['implemented']],['touch'])

    def test_reused_profile_requires_a_fresh_stable_boot_actual_hal_events_and_restoration(self):
        data=native();o=data['observation'];o.update(shared_core_main_loop=True,preview_duration_completed=True,
             fault_stage=None,input_available=True);o['touch_calibration']['source']='build-profile'
        self.assertTrue(calibration.verified_reuse(data))
        for key in ('fresh_native_session','diagnostic_image_readback_verified','restoration_verified'):
            changed=copy.deepcopy(data);changed[key]=False;self.assertFalse(calibration.verified_reuse(changed))
        for key in ('shared_core_main_loop','preview_duration_completed','input_available'):
            changed=copy.deepcopy(data);changed['observation'][key]=False;self.assertFalse(calibration.verified_reuse(changed))
        changed=copy.deepcopy(data);changed['observation']['fault_stage']=0xe1;self.assertFalse(calibration.verified_reuse(changed))

class WorkbenchHTTP(unittest.TestCase):
    def setUp(self):
        self.work=web.Workbench(web.Settings('mt6763-tablet','selected-unit'))
        self.server=ThreadingHTTPServer(('127.0.0.1',0),web.handler(self.work))
        self.thread=threading.Thread(target=self.server.serve_forever,kwargs={'poll_interval':0.02},daemon=True)
        self.thread.start();self.port=self.server.server_address[1]
    def tearDown(self):
        self.server.shutdown();self.server.server_close();self.thread.join(timeout=2)
    def request(self,path,method='GET',body=None,headers=None):
        connection=http.client.HTTPConnection('127.0.0.1',self.port,timeout=3)
        connection.request(method,path,body=body,headers=headers or {})
        response=connection.getresponse();data=response.read();code=response.status;connection.close()
        return code,data
    def auth(self):return {'X-OGEN-Lab':self.work.token,'Content-Type':'application/json'}
    def test_bootstrap_rejects_rebinding_cross_site_and_missing_tokens(self):
        self.assertEqual(self.request('/api/session')[0],200)
        self.assertEqual(self.request('/api/session',headers={'Host':'evil.example'})[0],403)
        self.assertEqual(self.request('/api/session',headers={'Origin':'https://evil.example'})[0],403)
        self.assertEqual(self.request('/api/session',headers={'Sec-Fetch-Site':'cross-site'})[0],403)
        self.assertEqual(self.request('/',headers={'Sec-Fetch-Site':'cross-site','Sec-Fetch-Mode':'navigate','Sec-Fetch-Dest':'document'})[0],200)
        self.assertEqual(self.request('/api/session',headers={'Sec-Fetch-Site':'cross-site','Sec-Fetch-Mode':'navigate','Sec-Fetch-Dest':'document'})[0],403)
        self.assertEqual(self.request('/api/state')[0],403)
        self.assertEqual(self.request('/../../etc/passwd',headers=self.auth())[0],404)
    def test_only_typed_actions_can_start_and_cannot_override_usb_or_commands(self):
        with patch.object(self.work,'start') as start:
            for body in [{'action':'inventory','serial':'another-unit'}, {'command':'flash boot'}, []]:
                self.assertEqual(self.request('/api/jobs','POST',json.dumps(body),self.auth())[0],400)
            self.assertEqual(self.request('/api/jobs','POST','{"action":"inventory"}')[0],403)
            start.assert_not_called()
            self.assertEqual(self.request('/api/jobs','POST','{"action":"inventory"}',self.auth())[0],202)
            start.assert_called_once_with('inventory')
        with patch.object(web,'select') as usb:
            self.assertEqual(self.request('/api/jobs','POST','{"action":"execute-shell"}',self.auth())[0],400)
            usb.assert_not_called()

class WorkbenchJobs(unittest.TestCase):
    def qualified_adapter(self):
        # This fixture exercises dispatch AFTER a reviewed verifier exists.
        from dataclasses import replace
        return patch.dict(web.ADAPTERS,{'mt6763-tablet':replace(web.ADAPTERS['mt6763-tablet'],
                          safety_evaluator=lambda *_args:None,
                          qualification_flows=frozenset({'probe','calibration'}))})

    def test_unqualified_board_blocks_native_dispatch_but_keeps_read_only_state(self):
        work=web.Workbench(web.Settings('mt6763-tablet','selected-unit'))
        with patch.object(web,'select') as select:
            for action in ('calibrate-touch','verify-touch','probe-storage-info'):
                with self.assertRaises(web.lab_safety.AdmissionError):work.command(action)
            select.assert_not_called()
        with tempfile.TemporaryDirectory() as directory,patch.object(web,'ROOT',Path(directory)), \
                patch.object(web,'usb_visible',return_value=False):
            state=work.state()
            self.assertFalse(state['safety']['installation_ready'])
            self.assertTrue(state['safety_adapter_available'])
            self.assertFalse(state['native_actions_available'])

    def test_reuse_action_uses_only_the_selected_units_verified_local_profile(self):
        with self.qualified_adapter(),tempfile.TemporaryDirectory() as directory,patch.object(web,'ROOT',Path(directory)):
            folder=Path(directory)/'state/device-lab/run';folder.mkdir(parents=True)
            path=folder/'touch-profile.json';value=calibration.profile(native(),device='mt6763-tablet',binding=binding())
            path.write_text(json.dumps(value));work=web.Workbench(web.Settings('mt6763-tablet','selected-unit'))
            with patch.object(web,'host_tools'),patch.object(web,'select',return_value=('adb-usb','selected-unit')):
                command,_serial=work.command('verify-touch')
                self.assertIn('--calibration-profile',command);self.assertIn(str(path),command)
                work.settings.serial='another-unit'
                with patch.object(web,'select',return_value=('adb-usb','another-unit')):
                    with self.assertRaises(ValueError):work.command('verify-touch')

    def test_storage_probe_uses_typed_dispatch_and_the_selected_units_measured_profile(self):
        with self.qualified_adapter(),tempfile.TemporaryDirectory() as directory,patch.object(web,'ROOT',Path(directory)):
            folder=Path(directory)/'state/device-lab/run';folder.mkdir(parents=True)
            path=folder/'touch-profile.json';value=calibration.profile(native(),device='mt6763-tablet',binding=binding())
            path.write_text(json.dumps(value));work=web.Workbench(web.Settings('mt6763-tablet','selected-unit'))
            with patch.object(web,'host_tools'),patch.object(web,'select',return_value=('adb-usb','selected-unit')):
                command,_serial=work.command('probe-storage-info')
                self.assertIn('probe',command);self.assertIn('storage-info',command)
                self.assertIn('--calibration-profile',command);self.assertIn(str(path),command)
                path.write_text(json.dumps({**value,'hardware_binding':{}}))
                with self.assertRaises(ValueError):work.command('probe-storage-info')
            with patch.object(web,'select') as usb:
                with self.assertRaises(ValueError):work.command('probe-arbitrary-command')
                usb.assert_not_called()

class NativeStorageProbes(unittest.TestCase):
    def export_fixture(self):
        data=native();payload=bytes(512)
        data['observation'].update(shared_core_main_loop=True,preview_duration_completed=True,fault_stage=None,
            storage_configuration_hex=payload.hex(),storage_card_info={'complete':True,'configuration_restored':True,
            'payload_captured':True,'payload_fields_match':True,'payload_sha256':hashlib.sha256(payload).hexdigest(),
            'flash_writes':False,'block_reads':False,'native_block_available':False})
        return data

    def test_export_is_replayable_and_never_overwrites_image_metadata(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);metadata=root/'storage-info.json';metadata.write_text('immutable image metadata')
            for _ in range(2):self.assertTrue(lab_probe.export_result(root,self.export_fixture(),'storage-info'))
            self.assertEqual(metadata.read_text(),'immutable image metadata')
            self.assertEqual((root/'storage-ext-csd.bin').read_bytes(),bytes(512))
            self.assertTrue(json.loads((root/'storage-info-result.json').read_text())['passed'])
            changed=self.export_fixture();changed['diagnostic_sha256']='12'*32
            with self.assertRaises(ValueError):lab_probe.export_result(root,changed,'storage-info')

    def test_export_rejects_missing_or_tampered_payload_before_creating_a_report(self):
        with tempfile.TemporaryDirectory() as directory:
            for mutation in ('missing','digest'):
                data=self.export_fixture()
                if mutation=='missing':data['observation']['storage_configuration_hex']=None
                else:data['observation']['storage_configuration_hex']='01'*512
                with self.assertRaises(ValueError):lab_probe.export_result(directory,data,'storage-info')
            self.assertFalse((Path(directory)/'storage-info-result.json').exists())

    def test_layout_export_requires_native_checks_and_selected_unit_reference(self):
        data=self.export_fixture();data['observation']['storage_layout']={'complete':True,'reference_verified':True,
            'block_reads':True,'flash_writes':False,'native_block_available':False}
        self.assertTrue(lab_probe.verified_layout(data))
        with tempfile.TemporaryDirectory() as directory:
            self.assertTrue(lab_probe.export_result(directory,data,'storage-layout'))
            self.assertTrue(json.loads((Path(directory)/'storage-layout-result.json').read_text())['passed'])
        for key in ('complete','reference_verified','block_reads','flash_writes','native_block_available'):
            changed=copy.deepcopy(data);layout=changed['observation']['storage_layout'];layout[key]=not layout[key]
            self.assertFalse(lab_probe.verified_layout(changed))

    def test_unknown_boards_and_missing_profile_cannot_start_a_measurement(self):
        for device,profile in [('unknown-board',None),('mt6763-tablet',None)]:
            with patch.object(lab_probe.subprocess,'run') as process:
                with self.assertRaises(ValueError):lab_probe.run(SimpleNamespace(device=device,kind='storage-info',calibration_profile=profile))
                process.assert_not_called()
        self.assertFalse(lab_probe.catalog('unknown-board')[0]['implemented'])
        self.assertFalse(lab_probe.catalog('mt6763-tablet')[0]['ready'])
        self.assertTrue(lab_probe.catalog('mt6763-tablet',has_profile=True)[0]['ready'])

    def test_write_export_requires_reset_readback_and_cleanup_without_claiming_a_system_volume(self):
        data=self.export_fixture()
        data['observation']['storage_layout']={'complete':True,'reference_verified':True,
            'block_reads':True,'flash_writes':False,'native_block_available':False}
        data['observation']['storage_write']={'complete':True,'scope_matches_fixture':True,'post_reset_verified':True,
            'fixture_removed':True,'native_block_available':False,'system_volume_owned':False,'power_loss_tested':False}
        self.assertTrue(lab_probe.verified_write(data))
        with tempfile.TemporaryDirectory() as directory:
            self.assertTrue(lab_probe.export_result(directory,data,'storage-write'))
        for key in data['observation']['storage_write']:
            changed=copy.deepcopy(data);changed['observation']['storage_write'][key]=not changed['observation']['storage_write'][key]
            self.assertFalse(lab_probe.verified_write(changed))
        catalog=lambda **kw:next(p for p in lab_probe.catalog('mt6763-tablet',**kw) if p['id']=='storage-write')
        self.assertFalse(catalog(has_profile=True)['ready'])
        self.assertTrue(catalog(has_profile=True,has_layout=True)['ready'])

    def test_completed_read_needs_actual_native_evidence_and_verified_rollback(self):
        data=native();data['observation'].update(shared_core_main_loop=True,preview_duration_completed=True,fault_stage=None,
            storage_card_info={'complete':True,'configuration_restored':True,'payload_captured':True,'payload_fields_match':True,
                               'flash_writes':False,'block_reads':False,'native_block_available':False})
        self.assertTrue(lab_probe.verified_card_info(data))
        for key in ('fresh_native_session','diagnostic_image_readback_verified','restoration_verified'):
            changed=copy.deepcopy(data);changed[key]=False;self.assertFalse(lab_probe.verified_card_info(changed))
        for key in ('shared_core_main_loop','preview_duration_completed'):
            changed=copy.deepcopy(data);changed['observation'][key]=False;self.assertFalse(lab_probe.verified_card_info(changed))
        for key in ('complete','configuration_restored','payload_captured','payload_fields_match','flash_writes','block_reads','native_block_available'):
            changed=copy.deepcopy(data);info=changed['observation']['storage_card_info'];info[key]=not info[key]
            self.assertFalse(lab_probe.verified_card_info(changed))

class WorkbenchLifecycle(unittest.TestCase):
    def test_full_inventory_larger_than_one_megabyte_is_not_silently_replaced_by_an_old_report(self):
        with tempfile.TemporaryDirectory() as directory,patch.object(web,'ROOT',Path(directory)):
            root=Path(directory)/'state/device-lab';old=root/'20260101';new=root/'20260102'
            old.mkdir(parents=True);new.mkdir()
            for folder,padding in ((old,''),(new,'x'*(1024**2+1))):
                (folder/'report.json').write_text(json.dumps({'kind':'ogen-device-lab',
                    'device':{'id':'mt6763-tablet'},'marker':folder.name,'padding':padding}))
            report=web.latest('report.json','mt6763-tablet')
            self.assertEqual(report['marker'],new.name)
            with self.assertRaises(ValueError):web.latest('../report.json')

    def test_passive_usb_presence_is_selected_unit_only_without_commands_or_identifier_output(self):
        with tempfile.TemporaryDirectory() as directory,patch.object(web,'select') as commands:
            root=Path(directory);node=root/'1-2';node.mkdir();(node/'serial').write_text('selected-unit\n')
            self.assertIs(web.usb_visible('selected-unit',root),True)
            self.assertIs(web.usb_visible('another-unit',root),False)
            self.assertIsNone(web.usb_visible(None,root));commands.assert_not_called()

    def test_job_logs_survive_server_exit_and_parallel_jobs_cannot_start(self):
        with tempfile.TemporaryDirectory() as directory,patch.object(web,'ROOT',Path(directory)):
            work=web.Workbench(web.Settings('mt6763-tablet','selected-unit'))
            process=Mock();process.poll.return_value=None
            command=[web.sys.executable,str(Path(directory)/'tools/device-lab/main.py'),'calibrate',
                     '--device','mt6763-tablet','--serial','selected-unit','--kind','touch']
            with patch.object(work,'command',return_value=(command,'selected-unit')), \
                 patch.object(web.subprocess,'Popen',return_value=process) as launch:
                work.start('calibrate-touch')
                self.assertTrue(launch.call_args.kwargs['start_new_session'])
                self.assertNotEqual(launch.call_args.kwargs['stdout'],web.subprocess.PIPE)
                with self.assertRaises(RuntimeError):work.start('inventory')
                self.assertEqual(launch.call_count,1)
                work.job['log'].write_text('selected-unit diagnostic\n')
                state=work.state();self.assertNotIn('selected-unit','\n'.join(state['job']['lines']))
                self.assertTrue(state['job']['running']);process.terminate.assert_not_called()

if __name__=='__main__':unittest.main()
