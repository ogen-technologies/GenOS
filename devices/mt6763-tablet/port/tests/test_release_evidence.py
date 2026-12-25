import hashlib
import json
from pathlib import Path
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch
import zlib
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import release_evidence as evidence
from device_support import lab_repository as repo, lab_usb
from device_support.safety import Binding
import test_release_trial as fixtures
import test_runtime_trial as records


class ReleaseEvidence(unittest.TestCase):
    def setUp(self):
        temp=tempfile.TemporaryDirectory();self.addCleanup(temp.cleanup)
        self.root=Path(temp.name);self.base=self.root/'state/devices/mt6763-tablet/updates/release'
        self.base.mkdir(parents=True)
        self.image=self.base/'ogen.img';self.image.write_bytes(b'frozen release executable')
        self.sha=repo.digest(self.image,4096);self.unit=hashlib.sha256(b'selected').hexdigest()
        self.session='12'*16;self.port='3-2'
        self.bound=Binding('mt6763-tablet',self.unit,'ab'*32,'cd'*32,self.sha,'ef'*32)
        self.meta={'release_qualification_capable':True}
        self.save(self.image.with_suffix('.json'),self.meta)
        self.plan=self.base/'plan.json';self.save(self.plan,{'image':str(self.image)})
        self.journal=self.base/'session.json'
        self.record={'plan':str(self.plan),'journal':str(self.journal),
                     'observed_at':1900000000,'session':self.session}
        self.probes=[]
        self.soak=self.probe('system-soak','34'*16,650000)
        self.fault=self.probe('system-boot-fault','56'*16,65000)
        self.write_journal()
        p=patch.object(evidence.release_trial,'checked_policy',return_value={})
        p.start();self.addCleanup(p.stop)
        p=patch('subprocess.Popen',side_effect=AssertionError('Admission cannot start a process'))
        p.start();self.addCleanup(p.stop)

    def save(self,path,value):path.write_text(json.dumps(value))
    def write_journal(self):
        self.save(self.journal,{'probe_usb_port':self.port,'owned_probe_history':self.probes})

    def probe(self,kind,attempt,elapsed):
        target=self.base/(kind+'.img');target.write_bytes(kind.encode())
        sha=repo.digest(target,4096)
        self.save(target.with_suffix('.json'),{'input_calibration_unit_sha256':self.unit,
            'ownership':{'data_first':16515080,'data_sectors':44523472}})
        fields={'attempt_id':attempt,'diagnostic_session':self.session,
                'image_sha256':sha,'physical_usb_port':self.port}
        connection={'status':'enumerated','unit_selector_sha256':self.unit,'device_mutations':False,
                    'matches':[{'physical_usb_port':self.port,'selected_by':'unit-serial',
                                'adb_interface_declared':True,'fastboot_interface_declared':False}]}
        returned=self.base/(attempt+'-recovery-return.json')
        self.save(returned,{**fields,'host_reset_commands_after_launch':False,
            'usb_run_observation':{'returned':False},'elapsed_ms':elapsed,
            'return_connection':connection,'recorded_at':'2030-03-17T17:46:40+00:00'})
        probe={'probe':kind,'image':str(target),'sha256':sha,'unit_selector_sha256':self.unit,
               'attempt_id':attempt,'diagnostic_session':self.session,'release_target_sha256':self.sha,
               'bootloader_launch_acknowledged':True,
               'usb_observation':{'recovery_return':repo.reference(self.root,returned,65536)}}
        refs={'return':probe['usb_observation']['recovery_return']}
        if kind=='system-soak':
            _,lines=fixtures.CompleteRelease().fixture()
            a,b=struct.unpack('<QQ',bytes.fromhex(self.session))
            lines=[records.RuntimeTrial.record(1,a,b)]+lines+[
                records.RuntimeTrial.record(0x4e3,0x5d,0x5000),records.RuntimeTrial.record(0x4e4,0,3)]
            text=('\n'.join(lines)+'\n').encode()
            body=struct.pack('<III',0x43474244,len(text),len(text))+text
            info=b'OGENLAB1'+struct.pack('<II',len(body),zlib.crc32(body))+bytes.fromhex(self.session)
            capture=lab_usb.capture(lambda request,offset,size:info if request==0x50 else body[offset:offset+size],self.session)
            path=self.base/(attempt+'-usb-capture.json');self.save(path,{**capture,**fields})
            probe['usb_capture_ref']=repo.reference(self.root,path,32768);refs['capture']=probe['usb_capture_ref']
        confirmation=self.base/(attempt+'-confirmation.json')
        self.save(confirmation,{'schema':1,'kind':'ogen-complete-release-recovery-confirmation',
            **fields,'evidence':refs,'mode':'qualification' if kind=='system-soak' else 'boot-fault',
            'release_target_sha256':self.sha,'observed_at':1900000000,
            'observation':'recovery-without-intervention','visual_observation':'stable' if kind=='system-soak' else None})
        probe['release_confirmation']=repo.reference(self.root,confirmation,65536)
        self.probes.append(probe)
        return probe

    def test_raw_frozen_episode_and_early_recovery_both_required(self):
        facts=evidence.evaluate(self.root,self.bound,self.record)
        self.assertEqual({e.requirement for e in facts},set(evidence.SOAK_FACTS)|
                         {'probe.contained','security.recovery','boot.fallback'})
        self.assertTrue(all(e.passed is True for e in facts))
        self.probes.remove(self.fault);self.write_journal()
        facts=evidence.evaluate(self.root,self.bound,self.record)
        self.assertNotIn('boot.fallback',{e.requirement for e in facts})

    def test_acknowledgements_success_flags_or_missing_confirmation_do_not_invent_hardware(self):
        self.soak.pop('release_confirmation');self.fault.pop('release_confirmation')
        self.soak.update(runtime_verified=True,native_soak=True,installation_admitted=True)
        self.write_journal()
        self.assertEqual({e.requirement for e in evidence.evaluate(self.root,self.bound,self.record)}, {'probe.contained'})

    def test_changed_image_capture_port_or_an_intervention_revokes_qualification(self):
        path=Path(self.soak['image']);original=path.read_bytes();path.write_bytes(original+b'changed')
        with self.assertRaises(ValueError):evidence.evaluate(self.root,self.bound,self.record)
        path.write_bytes(original)
        confirmation=repo.verify_reference(self.root,self.soak['release_confirmation'],65536)
        value=json.loads(confirmation.read_text());value['observation']='intervened';self.save(confirmation,value)
        self.soak['release_confirmation']=repo.reference(self.root,confirmation,65536);self.write_journal()
        facts=evidence.evaluate(self.root,self.bound,self.record)
        self.assertNotIn('native.soak',{e.requirement for e in facts})
        self.assertNotIn('boot.fallback',{e.requirement for e in facts})
        self.soak['bootloader_launch_acknowledged']=False;self.write_journal()
        with self.assertRaises(ValueError):evidence.evaluate(self.root,self.bound,self.record)

    def test_newer_failed_attempt_never_falls_back_to_an_old_pass(self):
        self.probes.append({**self.soak,'attempt_id':'78'*16,'release_confirmation':None})
        self.write_journal()
        with self.assertRaises(ValueError):evidence.evaluate(self.root,self.bound,self.record)
