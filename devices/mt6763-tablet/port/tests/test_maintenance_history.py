"""Bounded audit scanning keeps the latest failures without resident history."""
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import maintenance_evidence as evidence


class MaintenanceHistory(unittest.TestCase):
    def setUp(self):
        temporary=tempfile.TemporaryDirectory();self.addCleanup(temporary.cleanup)
        self.root=Path(temporary.name)
        self.unit='ab'*32
        self.base=self.root/'state/devices/mt6763-tablet/maintenance'/self.unit
        self.base.mkdir(parents=True)

    def journal(self,index,state='fastboot-return-observed',**extra):
        value={'kind':'ogen-reference-maintenance','schema':1,
               'unit_selector_sha256':self.unit,'state':state,
               'maintenance_action':'refresh-fastboot',
               'recorded_at':(datetime(2026,11,12,tzinfo=timezone.utc)+timedelta(seconds=index)).isoformat(),**extra}
        (self.base/f'{index:032x}.json').write_text(json.dumps(value))

    def test_sidecars_and_directories_do_not_consume_resident_journal_slots(self):
        for i in range(128):self.journal(i)
        (self.base/'raw').mkdir()
        (self.base/'observations').mkdir()
        (self.base/'attachment-usb.json').write_text('not a maintenance journal')
        history=evidence.records(self.root,self.unit)
        self.assertEqual(len(history),2)
        self.assertEqual(evidence.latest(history,lambda _:True)[0].stem,f'{127:032x}')
        self.assertEqual(len(list(self.base.iterdir())),131)

    def test_full_directory_preserves_latest_failure_with_only_six_resident_records(self):
        for i in range(256):
            selector=i%3
            self.journal(i,maintenance_action=('refresh-fastboot','physical-rescue',None)[selector],
                         command=['oem','reboot-recovery'] if selector==2 else [])
        self.journal(255,'command-uncertain')
        history=evidence.records(self.root,self.unit)
        self.assertEqual(len(history),evidence.MAX_RETAINED_JOURNALS)
        for selector,(_,predicate) in enumerate(evidence.SELECTORS):
            found=evidence.latest(history,predicate)
            expected=max(i for i in range(256) if i%3==selector)
            self.assertEqual(found[0].stem,f'{expected:032x}')
        self.assertEqual(evidence.latest(history,evidence.SELECTORS[0][1])[1]['state'],'command-uncertain')
        self.journal(256)
        with self.assertRaisesRegex(ValueError,'directory exceeds'):evidence.records(self.root,self.unit)

    def test_every_old_journal_is_validated_even_when_it_cannot_be_latest(self):
        for i in range(129):self.journal(i)
        self.journal(0,unit_selector_sha256='cd'*32)
        with self.assertRaisesRegex(ValueError,'Foreign maintenance'):evidence.records(self.root,self.unit)
        self.journal(0,recorded_at='invalid')
        with self.assertRaises(ValueError):evidence.records(self.root,self.unit)

    def test_newest_tie_and_cross_selector_records_keep_original_ordering_semantics(self):
        self.journal(0);self.journal(1)
        timestamp=(datetime(2026,11,12,tzinfo=timezone.utc)+timedelta(seconds=1)).isoformat()
        self.journal(2,recorded_at=timestamp)
        with self.assertRaisesRegex(ValueError,'Ambiguous maintenance'):
            evidence.latest(evidence.records(self.root,self.unit),evidence.SELECTORS[0][1])
        self.journal(3,command=['oem','reboot-recovery'])
        history=evidence.records(self.root,self.unit)
        self.assertEqual(evidence.latest(history,evidence.SELECTORS[0][1])[0].stem,f'{3:032x}')
        self.assertEqual(evidence.latest(history,evidence.SELECTORS[2][1])[0].stem,f'{3:032x}')

    def test_ignored_entries_have_their_own_finite_scan_budget(self):
        for i in range(257):(self.base/f'attachment-{i}').write_text('')
        with self.assertRaisesRegex(ValueError,'directory exceeds'):
            evidence.records(self.root,self.unit)

    def test_newer_failure_is_retained_and_ignored_symlinks_remain_forbidden(self):
        self.journal(0);self.journal(1,'command-uncertain')
        history=evidence.records(self.root,self.unit)
        self.assertEqual(evidence.latest(history,lambda _:True)[1]['state'],'command-uncertain')
        (self.base/'attachment-link').symlink_to(self.base/f'{0:032x}.json')
        with self.assertRaises(ValueError):evidence.records(self.root,self.unit)

    def test_reviewed_readback_phase_revision_replays_only_unchanged_unit_and_return(self):
        from dataclasses import replace
        from device_support.safety import Binding
        current=Binding('mt6763-tablet',self.unit,'12'*32,'34'*32,'56'*32,'78'*32)
        old=replace(current,contract_sha256=evidence.READBACK_PHASE_REPLAY_CONTRACT)
        self.assertTrue(evidence.confirmation_matches(old,current))
        for changes in ({'unit_sha256':'99'*32},{'firmware_sha256':'99'*32},
                        {'rollback_sha256':'99'*32},{'contract_sha256':'99'*32}):
            with self.subTest(changes=changes):
                self.assertFalse(evidence.confirmation_matches(replace(old,**changes),current))

    def test_pixel_decoder_revision_cannot_replay_changed_collectors_or_firmware(self):
        from dataclasses import replace
        from unittest.mock import patch
        from device_support.safety import Binding
        current=Binding('mt6763-tablet',self.unit,'12'*32,'34'*32,'56'*32,'78'*32)
        old=replace(current,contract_sha256=evidence.PIXEL_REPORT_REPLAY_CONTRACT)
        self.assertTrue(evidence.pixel_report_collectors_unchanged())
        self.assertTrue(evidence.confirmation_matches(old,current))
        with patch.object(evidence,'pixel_report_collectors_unchanged',return_value=False):
            self.assertFalse(evidence.confirmation_matches(old,current))
        for changes in ({'unit_sha256':'99'*32},{'firmware_sha256':'99'*32},
                        {'rollback_sha256':'99'*32},{'contract_sha256':'99'*32}):
            self.assertFalse(evidence.confirmation_matches(replace(old,**changes),current))


    def test_transcription_revision_replays_only_the_exact_unchanged_collectors_and_return(self):
        from dataclasses import replace
        from unittest.mock import patch
        from device_support.safety import Binding
        current=Binding('mt6763-tablet',self.unit,'12'*32,'34'*32,'56'*32,'78'*32)
        old=replace(current,contract_sha256=evidence.TRANSCRIPTION_REPLAY_CONTRACT)
        self.assertTrue(evidence.transcription_collectors_unchanged())
        self.assertTrue(evidence.confirmation_matches(old,current))
        with patch.object(evidence,'transcription_collectors_unchanged',return_value=False):
            self.assertFalse(evidence.confirmation_matches(old,current))
        for changes in ({'unit_sha256':'99'*32},{'firmware_sha256':'99'*32},
                        {'rollback_sha256':'99'*32},{'contract_sha256':'99'*32}):
            self.assertFalse(evidence.confirmation_matches(replace(old,**changes),current))


if __name__=='__main__':unittest.main()
