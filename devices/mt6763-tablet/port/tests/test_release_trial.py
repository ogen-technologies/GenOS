from pathlib import Path
import sys
import unittest
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import owned_probe
import runtime_trial_result as result
import test_runtime_trial as fixtures


class CompleteRelease(unittest.TestCase):
    def fixture(self):
        f=fixtures.RuntimeTrial();s=f.headless();h=result.HZ
        s.update({0x490:(4,660),0x491:(180_000_000,5),0x492:(360_000_000,6),
            0x493:(540_000_000,9),0x4c0:(600,60),0x49a:(1,h),0x49b:(0,181*h),
            0x49c:(1,361*h),0x4d1:(1,542*h),0x49d:(0,542*h),0x4d2:(60_000_000,1),
            0x4e2:(1,0),0x4f0:(1,660),0x4f1:(2*h,600),0x4f2:(1,0),
            0x1a0:(1,0),0x1a1:(16515080,44523472)})
        for i,(count,first,last,current) in enumerate(((178,2,179,-200000),
                (178,182,359,190000),(178,362,539,-180000),(58,543,600,190000))):
            tag=0x4a0+i*8;u64=lambda n:n%(1<<64)
            s.update({tag:(count,first*h),tag+1:(last*h,4231|(4235<<16)),tag+2:(24,25),
                      tag+3:(u64(current),u64(current)),tag+4:(u64(current*count),0)})
        records=[]
        def emit(tag):records.append(f.record(tag,*s[tag]))
        for tag in (0x4f0,0x1a1,0x1a0):emit(tag)
        records.append(f.record(0x4e0,1,10))
        for tag in (0x49a,0x491,0x49b,0x492,0x49c,0x493,0x4f2):emit(tag)
        records.append(f.record(0x4e0,0,20))
        emit(0x4d1)
        records.append(f.record(0x4e0,1,30))
        for tag in (0x49d,0x4d2):emit(tag)
        used={int(r.split('stage=')[1][:8],16) for r in records}
        for tag in s:
            if tag not in used:emit(tag)
        s[0x4e0]=(1,30)
        return s,records

    def test_complete_store_soak_and_normal_close_are_measured_without_installation_permit(self):
        s,records=self.fixture();r=result.summarize(s,True,records)
        self.assertTrue(r['runtime_verified'])
        self.assertTrue(r['extended']);self.assertTrue(r['user_volume_available'])
        self.assertTrue(r['store_shutdown_verified'])
        self.assertFalse(r['installation_admitted'])
        self.assertEqual(r['charger_samples'],600)
        self.assertEqual(r['maximum_sample_gap_ticks'],2*result.HZ)
        self.assertEqual([w['samples'] for w in r['windows']],[178,178,178,58])

    def test_short_traces_missing_store_barrier_or_telemetry_gap_never_qualify_a_release(self):
        original,records=self.fixture()
        for tag,value in ((0x4f1,(3*result.HZ+1,600)),(0x1a0,(0,1)),(0x4f2,(0,0)),
            (0x4d2,(59_999_999,1)),(0x4a0,(32,2*result.HZ)),(0x4c0,(100,2)),
            (0x490,(3,45)),(0x491,(8_000_000,5))):
            with self.subTest(tag=tag):
                changed={**original,tag:value}
                raw=[r if int(r.split('stage=')[1][:8],16)!=tag else fixtures.RuntimeTrial.record(tag,*value) for r in records]
                self.assertFalse(result.summarize(changed,True,raw)['runtime_verified'])

    def test_full_release_is_a_distinct_registered_scope(self):
        self.assertEqual({k for k,v in owned_probe.capabilities('system-soak').items() if v},
                         {'release_qualification','runtime_trial','recovery_trial'})
        self.assertTrue(owned_probe.capabilities('system-boot-fault')['release_boot_fault'])
        self.assertFalse(owned_probe.capabilities('runtime-recovery')['release_qualification'])

    def test_fast_owned_closure_is_diagnostic_and_cannot_satisfy_the_prolonged_run(self):
        s,raw=self.fixture()
        s[0x490]=(5,90)
        raw=[fixtures.RuntimeTrial.record(0x490,5,90) if 'stage=00000490 ' in r else r for r in raw]
        parsed=result.summarize(s,True,raw)
        self.assertTrue(parsed['closure_diagnostic'])
        self.assertFalse(parsed['extended'])
        self.assertFalse(parsed['runtime_verified'])
        self.assertFalse(parsed['installation_admitted'])
        self.assertTrue(owned_probe.capabilities('system-closure')['release_closure'])

    def test_failed_storage_barrier_stays_failed_in_a_terminal_report(self):
        s,raw=self.fixture()
        s[0x4f2]=(0,1)
        raw=[fixtures.RuntimeTrial.record(0x4f2,0,1) if 'stage=000004f2 ' in r else r for r in raw]
        parsed=result.summarize(s,True,raw)
        self.assertFalse(parsed['store_shutdown_verified'])
        self.assertFalse(parsed['runtime_verified'])
        self.assertFalse(parsed['installation_admitted'])
