"""Integrated runtime evidence is distinct from a permanent image or a probe."""
from pathlib import Path
import sys
import unittest
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import core_preview
import owned_probe
import runtime_trial_result as result
from device_support.lab_adapters import ADAPTERS
from test_reference_charger import capture
import reference_evidence


class RuntimeTrial(unittest.TestCase):
    def test_optional_trace_commit_timing_preserves_old_reports_and_checks_public_work(self):
        stages=self.full_battery()
        self.assertIsNone(self.summarize(stages,True)['trace_commit_timing'])
        stages.update({0x485:(100,9400),0x486:(1300,result.HZ)})
        r=self.summarize(stages,True)
        self.assertTrue(r['runtime_verified'])
        self.assertEqual(r['trace_commit_timing']['maximum_commit_us'],100)
        for tag,value in ((0x485,(100,9401)),(0x486,(0,result.HZ)),(0x486,(1300,1)),
                          (0x485,None),(0x486,None)):
            invalid=dict(stages)
            if value is None:del invalid[tag]
            else:invalid[tag]=value
            self.assertFalse(self.summarize(invalid,True)['runtime_verified'])

    @staticmethod
    def record(tag,a,b):
        return f'OGEN_BOOT_V1 id=00050001 stage={tag:08x} a={a:016x} b={b:016x}'

    def records(self,stages):
        phase=(0x49a,0x491,0x49b,0x492,0x49c,0x493,0x4d1,0x49d,0x4d2)
        out=[]
        for tag in (*phase,*(tag for tag in stages if tag not in phase)):
            if tag not in stages:continue
            pair=stages[tag]
            if not (isinstance(pair,(list,tuple)) and len(pair)==2
                    and all(type(v)is int and 0<=v<1<<64 for v in pair)):
                return []
            out.append(self.record(tag,*pair))
        return out

    def summarize(self,stages,matched):
        return result.summarize(stages,matched,self.records(stages))

    def fixture(self):
        h=result.HZ
        registers=[8,11,158,130,137,135,99,76,188,0,128,60]
        pack=lambda r:sum(n<<(8*i)for i,n in enumerate(r))
        original=(pack(registers[:8]),pack(registers[8:]))
        stages={0x490:(1,45),0x491:(8_000_000,5),0x492:(18_000_000,6),0x493:(26_000_000,9),
                0x494:(15,3),0x495:(12,8),0x496:(0,0),0x497:(1,0),
                0x49a:(1,h),0x49b:(0,9*h),0x49c:(1,19*h),
                0x4c0:(27,2),0x4c1:original,0x4c2:original,0x4c3:(3,0)}
        for i,(count,first,last,current) in enumerate(((6,2,7,-200000),(8,10,17,190000),(6,20,25,-180000))):
            tag=0x4a0+8*i
            u64=lambda n:n%(1<<64)
            stages.update({tag:(count,first*h),tag+1:(last*h,4231|(4235<<16)),tag+2:(24,25),
                           tag+3:(u64(current),u64(current)),tag+4:(u64(current*count),0)})
        return stages

    def test_terminal_fault_is_diagnostic_even_without_normal_episode_footer(self):
        stages={1:(1,2),0xe3:(0x1234,47<<32|13)}
        r=result.summarize(stages,True,[self.record(t,*v) for t,v in stages.items()])
        self.assertEqual(r['kernel_fault'],{'kind':'panic','source_id':'0000000000001234','line':47,'column':13})
        self.assertFalse(r['runtime_verified']);self.assertFalse(r['installation_admitted'])
        self.assertIsNone(result.summarize(stages,False,[self.record(t,*v) for t,v in stages.items()]))
        stages={1:(1,2),0xe1:(0x96000040,0x40200000),0xe2:(0x42200000,0)}
        r=result.summarize(stages,True,[self.record(t,*v) for t,v in stages.items()])
        self.assertEqual(r['kernel_fault']['kind'],'exception')
        self.assertEqual(r['kernel_fault']['pc'],0x40200000)
        s={**self.fixture(),0xe3:(1,47<<32)}
        self.assertFalse(self.summarize(s,True)['runtime_verified'])
        records=self.records(s)+[self.record(0xe3,*s[0xe3])]
        r=result.summarize(s,True,records)
        self.assertEqual(r['kernel_fault']['kind'],'malformed-fatal-report')
        self.assertFalse(r['runtime_verified'])

    def test_forced_return_preserves_actual_error_and_always_defeats_old_success(self):
        s={**self.fixture(),0x4e1:(5,450000000),0x4fe:(1,450000100)}
        r=self.summarize(s,True)
        self.assertEqual(r['forced_return']['errors'],[{'stage':0x4e1,'a':5,'b':450000000}])
        self.assertEqual(r['forced_return']['previous']['stage'],0x4e1)
        self.assertFalse(r['runtime_verified']);self.assertFalse(r['installation_admitted'])

    def test_precise_metrology_error_prevents_promotion_and_survives_forced_return(self):
        s={**self.fixture(),0x482:(5,123),0x483:(2|(1<<32),1<<32)}
        r=self.summarize(s,True)
        self.assertFalse(r['runtime_verified'])
        self.assertEqual(r['metrology_error'],(5,123))
        s[0x4fe]=(1,500)
        self.assertEqual([e['stage']for e in self.summarize(s,True)['forced_return']['errors']],
                         [0x482,0x483])

    def full_battery(self):
        s=self.headless()
        for i in range(4):
            tag=0x4a0+i*8;count=s[tag][0]
            s[tag+5]=(0xbc|(0xbc<<8)|(1<<24),count)
            if i in (1,3):
                s[tag+3]=((-1000)%(1<<64),1000)
                s[tag+4]=(0,0)
        return s

    def test_full_battery_maintained_is_distinct_from_positive_charge(self):
        r=self.summarize(self.full_battery(),True)
        self.assertTrue(r['runtime_verified'])
        self.assertTrue(r['headless_charge_verified'])
        self.assertTrue(r['dark_external_power_maintained'])
        self.assertFalse(r['dark_charge_observed'])
        self.assertTrue(r['windows'][1]['full_charge_maintained'])
        self.assertFalse(r['windows'][1]['net_charge_observed'])
        self.assertFalse(r['installation_admitted'])

    def test_full_battery_requires_every_fresh_healthy_terminated_sample(self):
        for tag,value in (
            (0x4ad,None), # omitted state
            (0x4ad,(0xb4|(0xbc<<8)|(1<<24),8)), # mixed charge states
            (0x4ad,(0xbc|(0xbc<<8)|(1<<16)|(1<<24),8)), # transient fault
            (0x4ad,(0xbc|(0xbc<<8),8)), # one invalid input sample
            (0x4ad,(0xbc|(0xbc<<8)|(1<<24),7)), # incomplete sample coverage
            (0x4ad,(True,8)),
            (0x4ab,((-60_001)%(1<<64),1000)),
            (0x4a9,(17*result.HZ,4079|(4235<<16))),
        ):
            s=self.full_battery()
            if value is None:del s[tag]
            else:s[tag]=value
            with self.subTest(tag=tag,value=value):
                self.assertFalse(self.summarize(s,True)['runtime_verified'])
        s=self.full_battery()
        records=self.records(s)+[self.record(0x4ad,*s[0x4ad])]
        self.assertFalse(result.summarize(s,True,records)['runtime_verified'])

    def test_public_whole_runtime_success_keeps_permanent_admission_separate(self):
        r=self.summarize(self.fixture(),True)
        self.assertTrue(r['runtime_verified']);self.assertTrue(r['retirement_verified'])
        self.assertTrue(r['dark_charge_observed'])
        self.assertEqual(r['windows'][0]['mean_current_ua'],-200000)
        for key in ('installation_admitted','native_charging_qualified','user_volume_available'):
            self.assertIs(r[key],False)
        for match in (False,1,None):self.assertIsNone(self.summarize(self.fixture(),match))

    def headless(self):
        s=self.fixture();h=result.HZ
        s.update({0x490:(2,45),0x494:(15,4),0x4c0:(35,2),0x4d1:(1,28*h),
                  0x49d:(0,28*h),0x4d2:(8_000_000,1),
                  0x4b8:(6,29*h),0x4b9:(34*h,4210|(4220<<16)),
                  0x4ba:(24,25),0x4bb:(190000,190000),0x4bc:(1140000,0)})
        return s

    def test_headless_tail_requires_ordered_terminal_mode_and_fresh_charge_samples(self):
        s=self.headless();r=self.summarize(s,True)
        self.assertTrue(r['runtime_verified']);self.assertTrue(r['headless_charge_verified'])
        self.assertEqual([w['phase'] for w in r['windows']],['awake','sleep','wake','charge-only'])
        self.assertFalse(r['installation_admitted'])
        self.assertFalse(self.summarize(self.fixture(),True)['headless_charge_verified'])
        for tag in (0x4d1,0x49d,0x4d2,0x4b8,0x4b9,0x4ba,0x4bb,0x4bc):
            for bad in (None,(True,0),(0,1<<64)):
                mutated=s.copy()
                if bad is None:del mutated[tag]
                else:mutated[tag]=bad
                self.assertFalse((self.summarize(mutated,True)or{}).get('runtime_verified'),(tag,bad))
        for tag,value in ((0x4d2,(7_999_999,1)),(0x4d2,(9_000_001,1)),(0x49d,(1,28*result.HZ)),
                          (0x4c0,(7,0)),(0x4b8,(6,27*result.HZ)),(0x4bb,((1<<64)-100,190000))):
            self.assertFalse(self.summarize({**s,tag:value},True)['runtime_verified'])
        raw=self.records(s);a,b=raw.index(self.record(0x49d,*s[0x49d])),raw.index(self.record(0x4d2,*s[0x4d2]))
        raw[a],raw[b]=raw[b],raw[a]
        self.assertFalse(result.summarize(s,True,raw)['runtime_verified'])

    def test_publication_timing_is_complete_consistent_and_not_physical_fps(self):
        s={**self.headless(),0x4d3:(12,780),0x4d4:(26,104)}
        r=self.summarize(s,True)
        self.assertTrue(r['runtime_verified'])
        self.assertEqual(r['publication_timing']['mean_us'],5)
        self.assertEqual(r['publication_timing']['max_us'],8)
        self.assertFalse(r['publication_timing']['panel_blackout_measured'])
        self.assertIsNone(r['physical_fps'])
        self.assertIsNone(self.summarize(self.headless(),True)['publication_timing'])
        for tag,value in ((0x4d3,None),(0x4d4,None),(0x4d3,(True,780)),
                          (0x4d3,(11,780)),(0x4d3,(12,1)),(0x4d3,(12,2000)),
                          (0x4d4,(105,104)),(0x4d4,(1,45*result.HZ))):
            bad=s.copy()
            if value is None:del bad[tag]
            else:bad[tag]=value
            self.assertFalse(self.summarize(bad,True)['runtime_verified'],(tag,value))
        raw=self.records(s)+[self.record(0x4d3,*s[0x4d3])]
        self.assertFalse(result.summarize(s,True,raw)['runtime_verified'])

    def test_frame_boundary_timing_keeps_wait_and_post_publication_retirement_distinct(self):
        s={**self.headless(),0x4d3:(12,780),0x4d4:(26,104),0x4d5:(1,2)}
        r=self.summarize(s,True)
        self.assertTrue(r['runtime_verified'])
        self.assertEqual(r['publication_timing']['scope'],'render-completion-to-frame-boundary-address-publication')
        self.assertEqual(r['publication_timing']['fresh_eofs_before_publication'],1)
        self.assertEqual(r['publication_timing']['fresh_eofs_after_publication'],2)
        self.assertIsNone(r['physical_fps'])
        for marker in ((True,2),(1,True),(2,2),(1,1),None):
            self.assertFalse(self.summarize({**s,0x4d5:marker},True)['runtime_verified'])
        for missing in (0x4d3,0x4d4):
            bad=s.copy();del bad[missing]
            self.assertFalse(self.summarize(bad,True)['runtime_verified'])
        raw=self.records(s)+[self.record(0x4d5,1,2)]
        self.assertFalse(result.summarize(s,True,raw)['runtime_verified'])

    def test_recovery_guard_requires_the_actual_ordered_owned_latch_cycle(self):
        s={**self.headless(),0x490:(3,45),0x4e2:(1,0)}
        raw=self.records(s)
        # Arm before startup; release after the durable shutdown request;
        # rearm after entry to headless charge (USB prevented true power-off).
        raw.insert(0,self.record(0x4e0,1,10))
        index=raw.index(self.record(0x493,*s[0x493]))
        raw.insert(index+1,self.record(0x4e0,0,20))
        index=raw.index(self.record(0x4d1,*s[0x4d1]))
        raw.insert(index+1,self.record(0x4e0,1,30))
        s[0x4e0]=(1,30)
        r=result.summarize(s,True,raw)
        self.assertTrue(r['runtime_verified'])
        self.assertTrue(r['recovery_guard']['owned_latch_cycle_verified'])
        self.assertFalse(r['recovery_guard']['independent_watchdog_return_verified'])
        for line in (self.record(0x4e0,1,10),self.record(0x4e0,0,20),self.record(0x4e0,1,30)):
            bad=raw.copy();bad.remove(line)
            self.assertFalse(result.summarize(s,True,bad)['runtime_verified'])
        for bad in (raw+[self.record(0x4e0,1,30)],raw[::-1],[],None):
            self.assertFalse(result.summarize(s,True,bad)['runtime_verified'])
        with_error={**s,0x4e1:(1,0)}
        self.assertFalse(result.summarize(with_error,True,raw+[self.record(0x4e1,1,0)])['runtime_verified'])

    def test_incomplete_malformed_or_out_of_order_data_never_passes(self):
        for tag in self.fixture():
            if tag==0x496:continue  # Supplemental failure register only.
            for bad in (None,(True,0),(0,True),(-1,0),(0,1<<64),(0,)):
                s=self.fixture()
                if bad is None:del s[tag]
                else:s[tag]=bad
                self.assertFalse((self.summarize(s,True)or{}).get('runtime_verified'),(tag,bad))
        for tag,pair in ((0x494,(7,3)),(0x495,(0,8)),(0x4c3,(1,0)),(0x492,(19_000_001,6)),
                         (0x4a9,(17*result.HZ,4231|(4500<<16))),
                         (0x4ab,((1<<64)-1,(1<<64)-1)),(0x4c0,(27,0))):
            self.assertFalse(self.summarize({**self.fixture(),tag:pair},True)['runtime_verified'])
        for tag in (0x372,0x480,0x481,0x498):
            for error in ((1,0),None,(True,0)):
                self.assertFalse(self.summarize({**self.fixture(),tag:error},True)['runtime_verified'])

    def test_early_exit_distinguishes_restore_from_incomplete_continuity(self):
        s=self.fixture()
        s.update({0x494:(14,1),0x4c0:(19,1),0x498:(6,18_000_010),
                  0x4ca:(2,2),0x4cb:(0,17*result.HZ)})
        r=self.summarize(s,True)
        self.assertFalse(r['runtime_verified'])
        self.assertTrue(r['charger_state_restored'])
        self.assertFalse(r['charger_continuity_verified'])
        self.assertEqual(r['lifecycle_error'],(6,18_000_010))
        self.assertEqual(r['inputs'],[{'phase':'sleep','touch_downs':2,'touch_releases':2,
                                      'system_buttons':0,'last_input_ticks':17*result.HZ}])

    def test_restart_cover_does_not_overwrite_sleep_and_wake_evidence(self):
        s=self.fixture();records=self.records(s)
        # As on hardware, security cover hides the old scene, presents its
        # public replacement, then extinguishes the panel during retirement.
        records[6:6]=[self.record(0x49c,on,at*result.HZ)
                      for on,at in ((0,27),(1,28),(0,29))]
        s[0x49c]=(0,29*result.HZ)
        r=result.summarize(s,True,records)
        self.assertTrue(r['runtime_verified'])
        self.assertTrue(r['sleep_wake_verified'])
        self.assertFalse(result.summarize(s,True)['runtime_verified'])

    def test_ordered_report_cannot_hide_an_early_wake_or_blackout(self):
        s=self.fixture();records=self.records(s)
        # The final stage map is unchanged; a last-value-only parser would
        # erase both of these interruptions inside the measured windows.
        for offset,tag,edges in ((3,0x49b,((1,12),(0,13))),
                                 (5,0x49c,((0,21),(1,22)))):
            raw=records[:]
            raw[offset:offset]=[self.record(tag,on,at*result.HZ) for on,at in edges]
            changed={**s,tag:(edges[-1][0],edges[-1][1]*result.HZ)}
            self.assertFalse(result.summarize(changed,True,raw)['runtime_verified'])
        for raw in (None,[],records[::-1],records+[records[1]],records*1000,
                    ['unparsed']+records):
            self.assertFalse(result.summarize(s,True,raw)['runtime_verified'])

    def test_runtime_capability_is_explicit_and_never_borrows_other_probes(self):
        for kind in owned_probe.KINDS:
            scope=owned_probe.capabilities(kind)
            self.assertIs(scope['runtime_trial'],kind in ('runtime-trial','runtime-recovery','system-soak','system-boot-fault','system-closure'))
            self.assertIs(scope['recovery_trial'],kind in ('runtime-recovery','system-soak','system-boot-fault','system-closure'))
        self.assertEqual({k for k,v in owned_probe.capabilities('runtime-trial').items()if v},{'runtime_trial'})
        marker=b'OGEN_NATIVE_RUNTIME_COMPOSITOR_TRIAL_V1'
        core_preview.require_runtime_trial_mode(marker,True)
        for declared in (False,1,None):
            with self.assertRaises(ValueError):core_preview.require_runtime_trial_mode(marker,declared)
        usb=b'OGEN_NATIVE_LAB_USB_RUNTIME_REPORT_V1'
        core_preview.require_lab_usb_mode(usb,True,runtime=True)
        for args in ({'short':True},{'scene':True},{'charger':True},{'runtime':False}):
            with self.assertRaises(ValueError):core_preview.require_lab_usb_mode(usb,True,**({'runtime':True}|args))
        for args in ((True,True,False,False,True),(True,False,True,False,True),(False,False,False,False,True)):
            with self.assertRaises(ValueError):core_preview.require_lab_usb_scope(*args)
        checks=ADAPTERS['mt6763-tablet'].runtime_trial_offline_checks
        self.assertTrue({'bounded-full-runtime-lifecycle','bounded-charge-control-models','gpu-submission-lifecycle'}<=checks)
        self.assertNotIn('public-ogen-scene-campaign',checks)

    def test_resident_scope_does_not_weaken_measurements_or_enable_permanent_use(self):
        parsed=capture()
        self.assertFalse(reference_evidence.power_review(parsed,resident_runtime_trial=True)['issues'])
        self.assertTrue(reference_evidence.power_review(parsed)['issues'])
        for value in (None,1,'true',False):
            self.assertTrue(reference_evidence.power_review(parsed,resident_runtime_trial=value)['issues'])
        for key,value in (('voltage_uv',4305001),('temperature_deci_c',410),('health',2),('usb_online',0),('current_ua',80000)):
            bad=capture();bad['samples'][1][key]=value
            self.assertTrue(reference_evidence.power_review(bad,resident_runtime_trial=True)['issues'])

if __name__=='__main__':unittest.main()
