from argparse import Namespace
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import native_install as install
import core_preview
from device_support.recovery_trial import Journal
from device_support.lab_install import command

class NativeInstallationContracts(unittest.TestCase):
    def test_userdata_fastboot_claim_is_advisory_while_host_boot_identity_remains_mandatory(self):
        from unittest.mock import Mock
        t=Mock();t.getvar.return_value='0x100000000000'
        with patch.object(install,'require_recovery_board')as gate:
            value=install.require_geometry(t,object())
            gate.assert_called_once()
            self.assertFalse(value['claim_matches_native'])
            self.assertEqual(value['userdata_authority'],'native-dual-gpt-only')
            self.assertEqual(value['native_userdata_bytes'],44523487*512)
            t.run.assert_not_called()
        with patch.object(install,'require_recovery_board',side_effect=ValueError('wrong boot')):
            with self.assertRaises(ValueError):install.require_geometry(t,object())

    def test_data_reset_and_first_run_are_required_before_any_device_transport(self):
        with tempfile.TemporaryDirectory()as folder,patch.object(install.port,'ROOT',Path(folder)),patch.object(install,'transport')as transport:
            with self.assertRaisesRegex(ValueError,'authorization'):
                install.enroll('selected',Path(folder)/'untrusted.json')
            transport.assert_not_called()

    def test_installation_journal_is_separate_unit_bound_and_rejected_by_recovery(self):
        with tempfile.TemporaryDirectory()as folder,patch.object(install.port,'ROOT',Path(folder)),patch.object(core_preview,'contract',return_value=Namespace(stock_boot_sha256='ab'*32)):
            j=install.InstallJournal('selected',{'immutable':'plan'})
            self.assertTrue(j.path.is_relative_to(Path(folder)/'state/devices/mt6763-tablet/installations'))
            self.assertEqual(install.InstallJournal.open(j.path,'selected').data['phase'],'prepared')
            with self.assertRaises(ValueError):install.InstallJournal.open(j.path,'other')
            with self.assertRaises(ValueError):Journal.open(j.path,'mt6763-tablet','selected')
            with patch.object(install,'transport')as t,self.assertRaisesRegex(ValueError,'first-run'):
                install.commit('selected',j.path,observed_first_run=True)
            t.assert_not_called()
            with self.assertRaises(ValueError):install.confirm('selected',j.path)
            value=json.loads(j.path.read_text());value['kind']='normal-boot-native-preview';j.path.write_text(json.dumps(value))
            with self.assertRaises(ValueError):install.InstallJournal.open(j.path,'selected')

    def test_generic_lab_never_invents_an_installer_for_unknown_hardware(self):
        with self.assertRaisesRegex(ValueError,'No qualified'):
            command(Namespace(device='unknown-mobile',step='enroll',serial='selected'))
        args=Namespace(device='mt6763-tablet',step='enroll',serial='selected',plan=Path('/tmp/explicit.json'),allow_data_reset=True)
        result=command(args)
        self.assertEqual(result[-1],'--allow-data-reset')
        self.assertIn('native_install.py',result[1]);self.assertNotIn('flash',result)

    def test_unit_bound_plan_rejects_wrong_unit_before_file_or_usb_access(self):
        plan={'schema':1,'kind':'ogen-native-installation-plan','device':'mt6763-tablet',
              'unit_selector_sha256':hashlib.sha256(b'other').hexdigest()}
        with patch.object(install.installation_check,'require')as checker:
            with self.assertRaises(ValueError):install.validate_plan(plan,'selected')
            checker.assert_not_called()

if __name__=='__main__':unittest.main()
