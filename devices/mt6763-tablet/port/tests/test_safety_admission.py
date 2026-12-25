"""Unqualified images must never reach USB, even via direct board entry points."""
from argparse import Namespace
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import native_install as install
import native_update as update
import owned_probe
import ram_trial
import retained_trial
import normal_boot_trial
from device_support import bringup, recovery_trial, lab_safety


class SafetyAdmission(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name)
        self.stack=ExitStack();self.addCleanup(self.stack.close)
        self.stack.enter_context(patch.object(install.port,'ROOT',self.root))
        for module in (bringup,recovery_trial):self.stack.enter_context(patch.object(module,'ROOT',self.root))
        self.serial='selected'
        self.image=self.root/'candidate.img'
        self.original=self.root/'original.img'
        self.image.write_bytes(b'unqualified candidate')
        self.original.write_bytes(b'unqualified original')
        self.profile=Namespace(device='mt6763-tablet',stock_boot_sha256='ab'*32,boot_partition_bytes=4096)
        self.stack.enter_context(patch.object(install.core_preview,'contract',return_value=self.profile))
        self.stack.enter_context(patch.object(ram_trial,'require_no_pending_restore'))
        self.meta={'sha256':'cd'*32,'diagnostic_mode':'visual','boot_path':'boot','normal_boot_probe':True,
                   'return_to_fastboot':True,'input_calibration_unit_sha256':hashlib.sha256(self.serial.encode()).hexdigest()}

    def blocked(self, action, stage, *hooks):
        with ExitStack() as mocks:
            spies=[mocks.enter_context(patch.object(module,name)) for module,name in hooks]
            with self.assertRaisesRegex(lab_safety.AdmissionError,stage):action()
            for spy in spies:spy.assert_not_called()

    def test_generic_and_board_ram_paths_reject_before_transport(self):
        with patch.object(bringup,'validate_probe',return_value=(self.profile,self.image,self.meta)):
            self.blocked(lambda:bringup.run_probe(Namespace(id='mt6763-tablet'),self.image,self.serial),
                         'ram-trial',(bringup,'connect'))
        with patch.object(ram_trial.ram_image,'validate_artifact',return_value=(self.profile,b'checked',self.meta)):
            self.blocked(lambda:ram_trial.run(self.image,self.serial),'ram-trial',(ram_trial,'connect'))

    def test_generic_and_board_recovery_paths_reject_before_transport(self):
        with patch.object(recovery_trial,'validate_probe',return_value=(self.profile,self.image,self.meta)), \
                patch.object(recovery_trial,'original_recovery',return_value=self.original):
            self.blocked(lambda:recovery_trial.run_recovery_trial(Namespace(id='mt6763-tablet'),self.image,self.root,self.serial),
                         'write-trial',(recovery_trial,'connect'),(recovery_trial,'write_recovery'))
        with patch.object(retained_trial,'validate_probe',return_value=(self.profile,self.image,self.meta)), \
                patch.object(retained_trial,'original_recovery',return_value=self.original):
            self.blocked(lambda:retained_trial.run(self.image,self.root,self.serial),
                         'write-trial',(retained_trial,'connect'),(retained_trial,'write_recovery'))

    def test_normal_boot_trial_rejects_before_reboot(self):
        with patch.object(normal_boot_trial.core_preview,'validate',return_value=(self.profile,self.image,self.meta)), \
                patch.object(normal_boot_trial.lab_checks,'require_checks'), \
                patch.object(normal_boot_trial.core_preview,'require_handoff_check'), \
                patch.object(normal_boot_trial,'original_boot',return_value=self.original):
            self.blocked(lambda:normal_boot_trial.trial(self.serial,self.root,self.image,'checks','lk'),
                         'write-trial',(normal_boot_trial,'connect'),(normal_boot_trial,'write_boot'))

    def test_enrollment_requires_permanent_safety_before_data_conversion(self):
        plan={'standalone':{'image':str(self.image)},'snapshot':str(self.root)}
        with patch.object(install,'read_plan',return_value=plan):
            self.blocked(lambda:install.enroll(self.serial,'plan',allow_data_reset=True),
                         'permanent',(install,'transport'),(install,'connect'),(install,'reservation'),(install,'write_boot'))
        self.assertFalse((self.root/'state/device-installations').exists())

    def test_ui_observation_cannot_bypass_commit_or_update_gate(self):
        plan={'standalone':{'image':str(self.image)},'snapshot':str(self.root)}
        j=install.InstallJournal(self.serial,plan);install.reservation(self.serial,j)
        j.event('enrollment_fastboot_returned',data_conversion_may_have_started=True)
        with patch.object(install,'validate_plan',return_value=plan):
            self.blocked(lambda:install.commit(self.serial,j.path,observed_first_run=True),
                         'permanent',(install,'transport'),(install,'write_boot'))
        self.assertEqual(install.InstallJournal.open(j.path,self.serial).data['phase'],'enrollment_fastboot_returned')
        with patch.object(update,'candidate',return_value=(j,{'image':str(self.image)},{'image':str(self.original)})):
            self.blocked(lambda:update.update(self.serial,j.path,self.image,'checks',observed_running=True),
                         'permanent',(install,'transport'),(install,'write_boot'))

    def test_autonomous_probe_rejects_before_charger_policy_and_direct_start(self):
        import usb_boot_policy
        j=Mock(data={})
        prepared={'image':str(self.image),'rollback':{'image':str(self.original)},'lab_usb_report':True}
        with patch.object(owned_probe,'candidate',return_value=(j,prepared)):
            for action in (lambda:owned_probe.start(self.serial,'journal','plan'),
                           lambda:owned_probe.run(self.serial,'journal','plan')):
                self.blocked(action,'write-trial',(install,'transport'),(install,'write_boot'),(usb_boot_policy,'acquire'))
        j.event.assert_not_called()

    def test_restore_uses_reserved_image_without_new_admission_or_new_probe_checks(self):
        # Restoration is not a new test. Its exact-image, unit, volume and live
        # transport checks remain authoritative even when qualification is lost.
        self.original.write_bytes(b'known OGEN')
        digest=hashlib.sha256(self.original.read_bytes()).hexdigest()
        self.original.with_suffix('.json').write_text(json.dumps({
            'sha256':digest,'installation_mode':'standalone','system_volume_owned':True,
            'persistent_installation':True,'return_to_fastboot':False,
            'input_calibration_unit_sha256':hashlib.sha256(self.serial.encode()).hexdigest()}))
        rollback={'image':str(self.original),'sha256':digest}
        j=install.InstallJournal(self.serial,{'standalone':rollback});install.reservation(self.serial,j)
        j.event('owned_probe_restore_pending',boot_write_pending=True,owned_probe={'rollback':rollback},
                current_ogen_boot=rollback)
        with patch.object(lab_safety,'require',side_effect=AssertionError('recovery gated')) as gate, \
                patch.object(owned_probe,'candidate',side_effect=AssertionError('new candidate required')) as candidate, \
                patch.object(install,'transport') as transport,patch.object(install,'require_geometry'), \
                patch.object(install,'write_boot',return_value='OKAY') as writer:
            transport.return_value.present.return_value=True
            owned_probe.restore(self.serial,j.path,stay_fastboot=True)
            gate.assert_not_called();candidate.assert_not_called()
            self.assertEqual(writer.call_args.args[2:],(self.original,digest))
            transport.return_value.run.assert_not_called()
        state=install.InstallJournal.open(j.path,self.serial).data
        self.assertFalse(state['boot_write_pending'])
        self.assertEqual(state['phase'],owned_probe.HELD)


if __name__=='__main__':unittest.main()
