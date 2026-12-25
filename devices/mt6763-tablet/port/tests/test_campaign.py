"""T40 public captures are replayed as historical measurements, never grants."""
import hashlib
import json
import os
from pathlib import Path
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch
import zlib

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import campaign
from device_support import lab_repository as repo


class CampaignDecoder(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name);self.device=self.root/'state/devices/mt6763-tablet'
        self.unit='a'*64;self.session='b'*32;self.attempt='c'*32
        self.image=self.device/'probe.img';self.image.parent.mkdir(parents=True)
        self.image.write_bytes(b'exact native executable');self.sha=hashlib.sha256(self.image.read_bytes()).hexdigest()
        repo.save(self.root,self.image.with_suffix('.json'),{'sha256':self.sha,
                  'diagnostic_session':self.session,'input_calibration_unit_sha256':self.unit})
        words=[0x60a00002,0x07120206,0,0x809,1,0x2830,0xff,7]
        self.stages={1:struct.unpack('<QQ',bytes.fromhex(self.session)),
                     **{0x210+i:(word,0) for i,word in enumerate(words)},0x220:(0,3),0x221:(3,2)}

    def entry(self,**changes):
        stages={**self.stages,**changes}
        records=[f'OGEN_BOOT_V1 id=00050001 stage={stage:08x} a={a:016x} b={b:016x}'
                 for stage,(a,b) in sorted(stages.items())]
        text=('\n'.join(records)+'\n').encode();raw=struct.pack('<III',0x43474244,len(text),len(text))+text
        report={'schema':1,'kind':'ogen-lab-usb-report','provenance':'native-usb-frozen-report',
                'diagnostic_session':self.session,'bytes':len(raw),'crc32':f'{zlib.crc32(raw):08x}',
                'records':records,'attempt_id':self.attempt,'image_sha256':self.sha,
                'gpu':{'accelerated_ready':True,'dma_verified':True}}
        path=self.device/'report.json';repo.save(self.root,path,report,replace=True)
        return {'device':'mt6763-tablet','unit_selector_sha256':self.unit,'usb_report':str(path),
                'attempt_id':self.attempt,'diagnostic_session':self.session,'sha256':self.sha,
                'image':str(self.image),'bootloader_restore_acknowledged':True}

    def test_identity_is_rederived_and_does_not_invent_dma_or_acceleration(self):
        entry=self.entry();rows=campaign.replay_attempt(self.root,entry,self.unit)
        self.assertEqual([r['id'] for r in rows],['gpu-identity'])
        self.assertEqual(rows[0]['status'],'observed-pass')
        self.assertFalse(rows[0]['current_image_qualified'])
        self.assertEqual(rows[0]['scope'],'historical-public-diagnostic')

    def test_report_unit_session_image_and_crc_must_all_match(self):
        entry=self.entry()
        for change in ({'unit_selector_sha256':'e'*64},{'attempt_id':'e'*32},
                       {'diagnostic_session':'e'*32},{'sha256':'e'*64}):
            with self.subTest(change=change),self.assertRaises(ValueError):
                campaign.replay_attempt(self.root,{**entry,**change},self.unit)
        path=Path(entry['usb_report']);report=json.loads(path.read_text());report['crc32']='00000000'
        repo.save(self.root,path,report,replace=True)
        with self.assertRaises(ValueError):campaign.replay_attempt(self.root,entry,self.unit)

    def test_failed_power_retirement_cannot_be_hidden_by_valid_identity(self):
        entry=self.entry(**{})
        self.stages[0x220]=(0,0);self.stages[0x221]=(3<<16,2)
        entry=self.entry()
        rows=campaign.replay_attempt(self.root,entry,self.unit)
        self.assertEqual(rows[0]['status'],'observed-failure')

    def test_real_scene_measurements_are_replayed_without_borrowing_legacy_power_flags(self):
        metadata=repo.object_at(self.root,self.image.with_suffix('.json'))
        metadata['native_scene_probe']=True
        repo.save(self.root,self.image.with_suffix('.json'),metadata,replace=True)
        self.stages.update({0x380:(1,72),0x381:(2,72),0x382:(72,7),0x383:(3,72),
                            0x384:(1,1),0x385:(71,0),0x386:(50000,3_000_000),0x387:(500000,0),
                            0x220:(0,0),0x221:(3<<16,2)})
        rows=campaign.replay_attempt(self.root,self.entry(),self.unit)
        scene=next(r for r in rows if r['id']=='native-ogen-scenes')
        self.assertEqual(scene['status'],'observed-pass')
        self.assertFalse(scene['current_image_qualified'])
        self.stages[0x384]=(1,0)
        rows=campaign.replay_attempt(self.root,self.entry(),self.unit)
        self.assertEqual(next(r for r in rows if r['id']=='native-ogen-scenes')['status'],'observed-failure')
        # Raw scene tags in an image lacking that capability cannot grant it.
        metadata['native_scene_probe']=False
        repo.save(self.root,self.image.with_suffix('.json'),metadata,replace=True)
        rows=campaign.replay_attempt(self.root,self.entry(),self.unit)
        self.assertNotIn('native-ogen-scenes',[r['id']for r in rows])

    def test_inspector_preserves_foreign_or_corrupt_later_attempt_as_an_issue(self):
        entry=self.entry()
        journal={'schema':1,'kind':'ogen-native-installation','device':'mt6763-tablet',
                 'unit_selector_sha256':self.unit,'phase':'owned_probe_restored_fastboot',
                 'owned_probe_history':[entry,{**entry,'attempt_id':'d'*32}],
                 'owned_probe':entry,'boot_write_pending':False}
        path=repo.save(self.root,self.device/'journal.json',journal)
        result=campaign.inspect({'unit':self.unit,'journal':str(path)},self.root)
        self.assertEqual(result['issues'][0]['code'],'capture-replay-rejected')
        self.assertEqual(result['measurements'][0]['status'],'unresolved-newer-attempt')
        self.assertFalse(result['accelerated_ready']);self.assertFalse(result['deployment_authorized'])

    def test_charger_register_capture_cannot_borrow_gpu_or_charge_success(self):
        metadata=repo.object_at(self.root,self.image.with_suffix('.json'))
        metadata['charger_read_probe']=True
        repo.save(self.root,self.image.with_suffix('.json'),metadata,replace=True)
        packed=int.from_bytes(bytes((0x3c,0x18,0x1b,0x59,0x87,0xbc)),'little')
        self.stages.update({0x390:(1,9),0x391:(0x10010,0),0x392:(0x600000,0),
                            0x393:(packed,7),0x394:(0,50000),0x395:(0,0)})
        rows=campaign.replay_attempt(self.root,self.entry(),self.unit)
        self.assertEqual([r['id']for r in rows],['native-charger-registers'])
        self.assertEqual(rows[0]['status'],'observed-pass')
        self.assertFalse(rows[0]['current_image_qualified'])
        self.stages[0x393]=(packed,5)
        rows=campaign.replay_attempt(self.root,self.entry(),self.unit)
        self.assertEqual(rows[0]['status'],'observed-failure')
        metadata['native_scene_probe']=True
        repo.save(self.root,self.image.with_suffix('.json'),metadata,replace=True)
        with self.assertRaises(ValueError):campaign.replay_attempt(self.root,self.entry(),self.unit)

    def test_native_metrology_replay_requires_its_exact_parent_and_keeps_failure(self):
        metadata=repo.object_at(self.root,self.image.with_suffix('.json'))
        metadata.update(charger_read_probe=True,power_read_probe=True)
        repo.save(self.root,self.image.with_suffix('.json'),metadata,replace=True)
        packed=int.from_bytes(bytes((0x3c,0x18,0x1b,0x59,0x87,0xbc)),'little')
        self.stages.update({0x390:(1,9),0x391:(0x10010,0),0x392:(0x600000,0),
                            0x393:(packed,7),0x394:(0,50000),0x395:(0,0),
                            0x3c0:(1,3),0x3c1:(100,930),0x3c2:(0,0),
                            0x3c3:(0x3c0,1),0x3c4:(0x100,0x103),
                            0x3c5:(0,0),0x3c6:(50000,0)})
        rows=campaign.replay_attempt(self.root,self.entry(),self.unit)
        self.assertEqual([r['id']for r in rows],['native-charger-registers','native-power-sensors'])
        self.assertEqual([r['status']for r in rows],['observed-pass','observed-failure'])
        self.assertTrue(all(r['current_image_qualified']is False for r in rows))
        for value in (False,1):
            metadata['charger_read_probe']=value
            repo.save(self.root,self.image.with_suffix('.json'),metadata,replace=True)
            with self.assertRaises(ValueError):campaign.replay_attempt(self.root,self.entry(),self.unit)

    def test_newer_measured_failure_replaces_previous_success(self):
        first=self.entry()
        original=self.device/'first-report.json'
        original.write_bytes(Path(first['usb_report']).read_bytes());first['usb_report']=str(original)
        self.attempt='d'*32;self.stages[0x221]=(3<<16,2);self.stages[0x220]=(0,0)
        last=self.entry()
        path=repo.save(self.root,self.device/'journal.json',{'schema':1,'kind':'ogen-native-installation',
            'device':'mt6763-tablet','unit_selector_sha256':self.unit,'owned_probe':last,
            'owned_probe_history':[first,last]})
        result=campaign.inspect({'unit':self.unit,'journal':str(path)},self.root)
        self.assertEqual(result['measurements'][0]['status'],'observed-failure')

    def test_newer_missing_report_is_unresolved_instead_of_reusing_an_old_pass(self):
        first=self.entry();last={**first,'attempt_id':'d'*32,'usb_report':None}
        path=repo.save(self.root,self.device/'journal.json',{'schema':1,'kind':'ogen-native-installation',
            'device':'mt6763-tablet','unit_selector_sha256':self.unit,'owned_probe':last,
            'owned_probe_history':[first,last]})
        result=campaign.inspect({'unit':self.unit,'journal':str(path)},self.root)
        self.assertEqual(result['issues'][0]['code'],'attempt-without-report')
        self.assertEqual(result['measurements'][0]['status'],'unresolved-newer-attempt')
        self.assertEqual(result['measurements'][0]['superseded_by'],'d'*32)

    def test_campaign_retains_raw_bindings_after_the_installation_history_rotates(self):
        entry=self.entry()
        path=repo.save(self.root,self.device/'journal.json',{'schema':1,'kind':'ogen-native-installation',
            'device':'mt6763-tablet','unit_selector_sha256':self.unit,'owned_probe':entry,
            'owned_probe_history':[entry]})
        context={'unit':self.unit,'journal':str(path)}
        result=campaign.inspect(context,self.root)
        context['attempts']=result['retained_attempts']
        self.assertEqual(len(context['attempts']),1)
        journal=repo.object_at(self.root,path);journal.update(owned_probe={},owned_probe_history=[])
        repo.save(self.root,path,journal,replace=True)
        retained=campaign.inspect(context,self.root)
        self.assertEqual(retained['measurements'][0]['status'],'observed-pass')
        self.assertFalse(retained['native_return_restored'])
        # Even a syntactically valid edited report no longer matches the sealed capture.
        report=repo.object_at(self.root,entry['usb_report']);report['gpu']['extra']=True
        repo.save(self.root,entry['usb_report'],report,replace=True)
        changed=campaign.inspect(context,self.root)
        self.assertEqual(changed['issues'][0]['code'],'capture-replay-rejected')
        self.assertEqual(changed['measurements'][0]['status'],'not-observed')


class RejectionProof(unittest.TestCase):
    def test_failed_report_requires_exact_ended_attempt_and_subsequent_readback(self):
        from datetime import datetime,timezone,timedelta
        import reference_evidence
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary);folder=root/'state/devices/mt6763-tablet'
            reference=repo.save(root,folder/'observation.result.json',{'fixture':'exact readback'})
            start=datetime.now(timezone.utc)-timedelta(minutes=5)
            stamps=[(start+timedelta(seconds=i)).isoformat() for i in range(4)]
            attempt='a'*32;session='b'*32;sha='c'*64;unit='d'*64
            rollback={'sha256':'e'*64}
            probe={'attempt_id':attempt,'diagnostic_session':session,'sha256':sha,'rollback':rollback,
                   'usb_observation':{'returned':True,'report_received':False}}
            journal={'phase':campaign.owned_probe.HELD,'boot_write_pending':False,'current_ogen_boot':rollback,
                     'owned_probe':probe,'events':[{'phase':'owned_probe_restored','at':stamps[2]}]}
            path=repo.save(root,folder/'journal.json',journal)
            prepared={'session':session,'image':{'sha256':sha},'plan':{'fixture':'candidate'}}
            operation={'state':'needs-reconciliation','step':'native','error':'CalledProcessError',
                       'candidate':prepared['plan'],'previous_attempts':['f'*32],
                       'started_at':stamps[0],'native_call_started_at':stamps[1],'finished_at':stamps[3]}
            context={'unit':unit,'operation':operation,'recovery_reference':str(reference)}
            def proof(op=operation,j=journal,p=prepared,attempts=('f'*32,attempt)):
                return campaign.restored_without_report(root,{**context,'operation':op},path,j,p,attempts)
            with patch.object(reference_evidence,'validate',return_value={'restore.rehearsed':True}) as validate:
                value=proof();self.assertIsNotNone(value);self.assertFalse(value['native_result_verified'])
                self.assertEqual(validate.call_args.args[2].unit_sha256,unit)
                self.assertEqual(validate.call_args.args[2].rollback_sha256,rollback['sha256'])
                for changes in ({'state':'running'},{'error':'KeyboardInterrupt'},
                                {'candidate':{}},{'previous_attempts':['f'*32,attempt]},
                                {'finished_at':stamps[1]}):
                    with self.subTest(changes=changes):self.assertIsNone(proof(op={**operation,**changes}))
                for changes in ({'boot_write_pending':True},{'usb_boot_policy':{'pending':True}},
                                {'phase':'owned_probe_restore_pending'}, {'events':[]},
                                {'owned_probe':{**probe,'usb_report':'older'}},
                                {'owned_probe':{**probe,'diagnostic_session':'e'*32}},
                                {'current_ogen_boot':{'sha256':'f'*64}}):
                    with self.subTest(changes=changes):self.assertIsNone(proof(j={**journal,**changes}))
                self.assertIsNone(proof(attempts=('f'*32,attempt,'e'*32)))
                validate.return_value={'restore.rehearsed':False}
                self.assertIsNone(proof())
                validate.side_effect=ValueError('old, foreign or changed actual readback')
                self.assertIsNone(proof())

    def test_only_unchanged_write_ahead_journal_proves_a_pre_dispatch_rejection(self):
        from datetime import datetime,timezone,timedelta
        with tempfile.TemporaryDirectory() as temporary:
            root=Path(temporary);path=root/'state/devices/mt6763-tablet/journal.json'
            start=datetime.now(timezone.utc)-timedelta(minutes=5)
            before=start-timedelta(minutes=1)
            journal={'phase':'owned_probe_restored_fastboot','boot_write_pending':False,
                     'events':[{'phase':'owned_probe_restored_fastboot','at':before.isoformat()}],
                     'owned_probe':{'attempt_id':'a'*32,'diagnostic_session':'b'*32}}
            repo.save(root,path,journal);os.utime(path,(before.timestamp(),before.timestamp()))
            operation={'state':'needs-reconciliation','step':'native','error':'CalledProcessError',
                       'previous_attempts':['a'*32],'started_at':start.isoformat(),
                       'native_call_started_at':(start+timedelta(seconds=1)).isoformat(),
                       'finished_at':(start+timedelta(seconds=2)).isoformat()}
            prepared={'session':'c'*32}
            def proof(op=operation,j=journal,p=prepared,attempts=('a'*32,)):
                return campaign.pre_dispatch_rejection(root,op,path,j,p,attempts)
            self.assertIsNotNone(proof())
            for change in ({'state':'running'},{'error':'KeyboardInterrupt'},{'finished_at':None},
                           {'previous_attempts':[]},{'previous_attempts':['a'*32,'a'*32]}):
                with self.subTest(change=change):self.assertIsNone(proof({**operation,**change}))
            for change in ({'boot_write_pending':True},{'usb_boot_policy':{'pending':True}},
                           {'phase':'owned_probe_restore_pending'},{'events':[]},
                           {'events':[{'at':(start+timedelta(seconds=1)).isoformat()}]}):
                with self.subTest(change=change):self.assertIsNone(proof(j={**journal,**change}))
            self.assertIsNone(proof(p={'session':'b'*32}))
            self.assertIsNone(proof(attempts=('a'*32,'d'*32)))
            os.utime(path,None)
            self.assertIsNone(proof())
            exact={**operation,'journal_before_dispatch':repo.reference(root,path,512*1024)}
            self.assertIsNotNone(proof(exact))
            path.write_text('{}')
            self.assertIsNone(proof(exact))
