import json
import struct
import tempfile
import unittest
import zlib
from pathlib import Path
from unittest.mock import patch
from device_support import lab_usb

class UsbReports(unittest.TestCase):
    def fixture(self):
        session='1234567890abcdef'*2
        a,b=struct.unpack('<QQ',bytes.fromhex(session))
        body=f'OGEN_BOOT_V1 id=00050001 stage=00000001 a={a:016x} b={b:016x}\n'.encode()
        body+=b'OGEN_BOOT_V1 id=00050001 stage=00000280 a=000000000000030f b=0000000000000002\n'*8
        report=struct.pack('<III',0x43474244,len(body),len(body))+body
        info=b'OGENLAB1'+struct.pack('<II',len(report),zlib.crc32(report))+bytes.fromhex(session)
        return session,report,info

    def test_exact_full_snapshot_with_fresh_session_and_bounded_reads(self):
        session,report,info=self.fixture();calls=[]
        def read(request,offset,size):
            calls.append((request,offset,size))
            return info if request==0x50 else report[offset:offset+size]
        result=lab_usb.receive(read,session)
        self.assertEqual(result['bytes'],len(report));self.assertEqual(len(result['records']),9)
        self.assertFalse(result['hardware_authenticated'])
        self.assertEqual(calls[0],calls[-1]);self.assertTrue(all(n<=512 for _,_,n in calls))

    def test_frozen_capture_replays_without_usb_and_ignores_derived_claims(self):
        session,report,info=self.fixture()
        captured=lab_usb.receive(lambda r,o,n:info if r==0x50 else report[o:o+n],session)
        captured['gpu']={'accelerated_ready':True}
        replayed=lab_usb.replay(captured,session)
        self.assertNotIn('gpu',replayed)
        self.assertFalse(replayed['hardware_authenticated'])
        self.assertEqual(replayed['records'],captured['records'])
        for altered in ({'crc32':'00000000'},{'bytes':captured['bytes']+1},
                        {'diagnostic_session':'f'*32},{'records':captured['records']*200}):
            with self.subTest(altered=tuple(altered)),self.assertRaises(ValueError):
                lab_usb.replay({**captured,**altered},session)

    def test_grouped_reports_use_the_existing_wire_envelope_not_a_board_ring(self):
        session,report,info=self.fixture()
        lines=report[12:].splitlines(keepends=True)
        for count in (128,135,144,lab_usb.MAX_RECORDS):
            body=lines[0]+lines[1]*(count-1)
            envelope=struct.pack('<III',0x43474244,len(body),len(body))+body
            header=info[:8]+struct.pack('<II',len(envelope),zlib.crc32(envelope))+info[16:]
            result=lab_usb.receive(lambda r,o,n:header if r==0x50 else envelope[o:o+n],session)
            self.assertEqual(len(result['records']),count)
            self.assertEqual(lab_usb.replay(result,session),result)
        self.assertLessEqual(12+lab_usb.MAX_RECORDS*lab_usb.RECORD_BYTES,lab_usb.MAX_REPORT)
        self.assertGreater(12+(lab_usb.MAX_RECORDS+1)*lab_usb.RECORD_BYTES,lab_usb.MAX_REPORT)

    def test_parser_failure_keeps_transport_bytes_without_qualifying_them(self):
        session,report,info=self.fixture();saved=[]
        control=lambda r,o,n:info if r==0x50 else report[o:o+n]
        with patch.object(lab_usb,'decode_capture',side_effect=ValueError('decoder unavailable')):
            with self.assertRaises(ValueError):lab_usb.receive(control,session,preserve=saved.append)
        self.assertEqual(len(saved),1)
        self.assertNotIn('records',saved[0]);self.assertNotIn('gpu',saved[0])
        self.assertEqual(lab_usb.decode_capture(saved[0],session),lab_usb.receive(control,session))
        for altered in ({'bytes':True},{'bytes':16385},{'crc32':'00000000'},
                        {'payload_base64':'?'},{'payload_base64':'A'*(lab_usb.MAX_CAPTURE_BASE64+1)},
                        {'hardware_authenticated':True},{'diagnostic_session':'f'*32}):
            with self.subTest(altered=tuple(altered)),self.assertRaises(ValueError):
                lab_usb.decode_capture({**saved[0],**altered},session)
        saved.clear()
        with self.assertRaises(ValueError):
            lab_usb.receive(lambda r,o,n:info if r==0x50 else report[o:o+n-1],session,preserve=saved.append)
        self.assertEqual(saved,[])

    def test_identity_size_integrity_and_changes_fail_closed(self):
        session,report,info=self.fixture()
        for bad in [info[:31],b'FOREIGN!'+info[8:],info[:16]+bytes(16),
                    info[:8]+struct.pack('<I',16385)+info[12:],info[:12]+bytes(4)+info[16:]]:
            with self.assertRaises(ValueError):
                lab_usb.receive(lambda r,o,n:bad if r==0x50 else report[o:o+n],session)
        seen=0
        def swapped(r,o,n):
            nonlocal seen
            if r==0x50:seen+=1;return info if seen==1 else info[:16]+bytes(16)
            return report[o:o+n]
        with self.assertRaises(ValueError):lab_usb.receive(swapped,session)
        with self.assertRaises(ValueError):lab_usb.receive(lambda r,o,n:info if r==0x50 else report[o:o+n-1],session)

    def test_valid_crc_cannot_authorize_another_or_duplicate_native_session(self):
        session,report,info=self.fixture()
        for body in [report[12:].replace(b'stage=00000001',b'stage=00000002',1),
                     report[12:]+report[12:].splitlines(keepends=True)[0],
                     report[12:].replace(b'a=efcdab9078563412',b'a=0000000000000000',1),
                     report[12:]+b'arbitrary console text\n']:
            bad=struct.pack('<III',0x43474244,len(body),len(body))+body
            header=info[:8]+struct.pack('<II',len(bad),zlib.crc32(bad))+info[16:]
            with self.assertRaises(ValueError):lab_usb.receive(lambda r,o,n:header if r==0x50 else bad[o:o+n],session)

    def test_no_first_device_fallback_or_ambiguous_port(self):
        with tempfile.TemporaryDirectory()as t:
            root=Path(t)
            def add(name,serial):
                p=root/name;p.mkdir();(p/'serial').write_text(serial)
            add('3-2.1','unrelated')
            with self.assertRaises(ValueError):lab_usb.selected_port('selected',root)
            add('3-2.2','selected');self.assertEqual(lab_usb.selected_port('selected',root),'3-2.2')
            add('3-2.3','selected')
            with self.assertRaises(ValueError):lab_usb.selected_port('selected',root)

    def test_topology_tracks_only_selected_port_and_never_confirms_native_execution(self):
        with tempfile.TemporaryDirectory()as t:
            root=Path(t);selected=root/'3-2.2';other=root/'3-2.3';other.mkdir()
            for key,value in (('idVendor','1209'),('idProduct','0001'),('devnum','8')):
                (other/key).write_text(value)
            timeline=lab_usb.PortTimeline('3-2.2',root)
            self.assertTrue(timeline.sample(0));self.assertFalse(timeline.sample(1))
            selected.mkdir()
            self.assertTrue(timeline.sample(2))
            for key,value in (('idVendor','0e8d'),('idProduct','2000'),('devnum','9')):
                (selected/key).write_text(value)
            self.assertTrue(timeline.sample(3))
            # A new attachment can be recognized even if absence was missed.
            (selected/'devnum').write_text('10');self.assertTrue(timeline.sample(4))
            (selected/'idVendor').write_text('1209');(selected/'idProduct').write_text('0001')
            self.assertTrue(timeline.sample(5))
            result=timeline.result();self.assertFalse(result['native_execution_confirmed'])
            self.assertEqual([e['state']for e in result['events']],
                             ['absent','incomplete','attached','attached','attached'])
            self.assertEqual(result['events'][-1]['idVendor'],'1209')
            result['events'][0]['state']='changed'
            self.assertEqual(timeline.result()['events'][0]['state'],'absent')
            self.assertFalse(timeline.sample(10))
            with self.assertRaises(ValueError):timeline.sample(9)
            with self.assertRaises(ValueError):timeline.sample(4)

    def test_topology_bounds_untrusted_fields_and_retains_first_and_last_transitions(self):
        with tempfile.TemporaryDirectory()as t:
            root=Path(t);p=root/'3-2.2';p.mkdir()
            (p/'idVendor').write_text('0e8d');(p/'idProduct').write_text('2000')
            timeline=lab_usb.PortTimeline('3-2.2',root)
            for n in range(40):
                (p/'devnum').write_text(str(n+1));timeline.sample(n)
            result=timeline.result()
            self.assertEqual(len(result['events']),32);self.assertEqual(result['dropped_events'],8)
            self.assertEqual(result['events'][0]['devnum'],'1')
            self.assertEqual(result['events'][30]['devnum'],'31')
            self.assertEqual(result['events'][-1]['devnum'],'40')
            (p/'idVendor').write_text('abcd'*100);timeline.sample(40)
            self.assertEqual(timeline.result()['events'][-1]['state'],'unreadable')
            for bad in (True,-1,86_400_001):
                with self.assertRaises(ValueError):timeline.sample(bad)
            for bad in ('../3-2.2','/3-2.2','3-2.2/serial'):
                with self.assertRaises(ValueError):lab_usb.PortTimeline(bad,root)

    def test_reenumeration_requires_departure_identity_and_new_address(self):
        timeline=lab_usb.PortTimeline('3-2.2')
        first={'state':'attached','idVendor':'0e8d','idProduct':'201c','devnum':'3'}
        last={**first,'devnum':'4'}
        absent={'state':'absent'}
        for events in ([],[first],[first,last],[absent,last],
                       [first,absent,first],[first,{'state':'unreadable'},last],
                       [first,absent,{**last,'idProduct':'2000'}]):
            timeline.events=events
            self.assertFalse(timeline.reenumerated('0e8d','201c'))
        timeline.events=[first,absent,last]
        self.assertTrue(timeline.reenumerated('0e8d','201c'))
        timeline.dropped=1
        self.assertFalse(timeline.reenumerated('0e8d','201c'))
        for bad in (None,True,'201C','201c;'):
            with self.assertRaises(ValueError):timeline.reenumerated('0e8d',bad)

    def test_enumeration_retains_protocol_failures_without_other_ports_or_device_strings(self):
        start=1_800_000_000_000_000
        def row(message,stamp=start+1000):
            return json.dumps({'MESSAGE':message,'__REALTIME_TIMESTAMP':str(stamp)}).encode()+b'\n'
        data=b''.join([
            row('usb 3-2.2: new full-speed USB device number 77 using xhci_hcd'),
            row('usb 3-2.2: device descriptor read/64, error -71'),
            row('usb 3-2.21: device descriptor read/64, error -71'),
            row('usb 3-2.2: SerialNumber: private-device-identity'),
            row('usb 3-2.2: Product: untrusted-device-name'),
            row('usb 3-2.2: USB disconnect, device number 77',start-1),
            row('usb 3-2.2: USB disconnect, device number 77',start+2_000_001),
            row('usb 3-2.2: device not accepting address 77, error -32'),
            row('usb 3-2.2: USB disconnect, device number 77'),
        ])
        with patch.object(lab_usb.time,'time_ns',side_effect=[start*1000,(start+2_000_000)*1000]), \
                patch('device_support.discovery.transports.bounded',return_value={'status':'ok','data':data})as capture:
            result=lab_usb.EnumerationLog('3-2.2').collect()
        self.assertEqual([e['kind']for e in result['events']],
                         ['attachment','descriptor-error','address-error','disconnect'])
        self.assertEqual(result['events'][1]['error'],-71)
        self.assertFalse(result['native_execution_confirmed']);self.assertFalse(result['hardware_authenticated'])
        self.assertNotIn('private',json.dumps(result));self.assertNotIn('untrusted',json.dumps(result))
        command=capture.call_args.args[0]
        self.assertEqual(command[command.index('--grep')+1],r'^usb 3\-2\.2: ')
        self.assertIn('--boot=0',command);self.assertIn('--dmesg',command)
        self.assertEqual(capture.call_args.kwargs,{'maximum':65536,'seconds':3})

    def test_enumeration_is_optional_bounded_and_reports_truncation(self):
        start=1_800_000_000_000_000
        data=b'\n'.join(json.dumps({'MESSAGE':f'usb 3-2.2: device not accepting address {i}, error -71',
            '__REALTIME_TIMESTAMP':str(start+i*1000)}).encode()for i in reversed(range(65)))
        with patch.object(lab_usb.time,'time_ns',return_value=start*1000), \
                patch('device_support.discovery.transports.bounded')as capture:
            log=lab_usb.EnumerationLog('3-2.2')
            with patch.object(lab_usb.time,'time_ns',return_value=(start+1_000_000)*1000):
                capture.return_value={'status':'ok','data':data}
                result=log.collect()
                self.assertTrue(result['window_limited']);self.assertEqual(len(result['events']),64)
                self.assertEqual((result['events'][0]['address'],result['events'][-1]['address']),(1,64))
                for bad in (b'{bad',b'[]',b'{}\n'*66,b'x'*65537):
                    capture.return_value={'status':'ok','data':bad}
                    failed=log.collect();self.assertEqual(failed['status'],'unavailable')
                    self.assertEqual(failed['events'],[])
                for status in ('timeout','oversized','unavailable'):
                    capture.return_value={'status':status,'data':b'private stderr'}
                    self.assertEqual(log.collect()['status'],status)
                capture.return_value={'status':'unavailable','returncode':1,'data':b''}
                self.assertEqual(log.collect()['status'],'no-matches')
                capture.side_effect=FileNotFoundError('journalctl absent')
                self.assertEqual(log.collect()['status'],'unavailable')
            capture.reset_mock()
            for end in (start-1,start+300_000_001):
                with patch.object(lab_usb.time,'time_ns',return_value=end*1000):
                    self.assertEqual(log.collect()['status'],'clock-window-invalid')
            capture.assert_not_called()
        for bad in ('../3-2.2','3-2.2|other','3-2.2/serial'):
            with self.assertRaises(ValueError):lab_usb.EnumerationLog(bad)

if __name__=='__main__':unittest.main()
