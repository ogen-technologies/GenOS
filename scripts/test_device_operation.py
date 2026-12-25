from pathlib import Path
import hashlib
import json
import tempfile
import unittest

from device_support.operation import usb_lease, exclusive_usb


class UsbOperationTests(unittest.TestCase):
    def test_native_ownership_reservation_blocks_diagnostic_rollback_but_allows_typed_installer(self):
        with tempfile.TemporaryDirectory()as folder:
            root=Path(folder);directory=root/'state/device-installations';directory.mkdir(parents=True,mode=0o700)
            ledger=directory/(hashlib.sha256(b'selected').hexdigest()+'.json')
            ledger.write_text(json.dumps({'exclusive_native_volume':True}))
            with self.assertRaisesRegex(RuntimeError,'installation'):
                with usb_lease('selected',root):self.fail('legacy restore over owned data')
            with usb_lease('selected',root,purpose='installation'):pass
            with usb_lease('other',root):pass
            ledger.write_text('{}')
            with self.assertRaises(RuntimeError):
                with usb_lease('selected',root):self.fail('ambiguous reservation')

    def test_same_physical_device_cannot_enter_two_workflows_and_release_survives_failure(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            with usb_lease("selected-device", root):
                with self.assertRaises(RuntimeError):
                    with usb_lease("selected-device", root):
                        self.fail("concurrent device owner")
                with usb_lease("different-device", root):
                    pass
            with self.assertRaises(KeyboardInterrupt):
                with usb_lease("selected-device", root):
                    raise KeyboardInterrupt
            with usb_lease("selected-device", root):
                pass
            files = list((root / "state" / "usb-operations").iterdir())
            self.assertEqual(len(files), 2)
            self.assertTrue(all("selected-device" not in str(path) and path.read_bytes() == b"" for path in files))
            self.assertTrue(all(path.stat().st_mode & 0o777 == 0o600 for path in files))

    def test_workflow_binds_positional_or_keyword_serial_before_any_body_runs(self):
        with tempfile.TemporaryDirectory() as folder:
            @exclusive_usb(root=lambda: Path(folder))
            def workflow(value, serial):
                return value
            self.assertEqual(workflow(7, serial="selected"), 7)
            with usb_lease("selected", Path(folder)), self.assertRaises(RuntimeError):
                workflow(7, "selected")
            with self.assertRaises(ValueError):
                workflow(7, "bad\nserial")

    def test_symlink_or_public_lock_directory_is_rejected(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "state").mkdir()
            directory = root / "state" / "usb-operations"
            directory.mkdir(mode=0o755)
            with self.assertRaises(ValueError):
                with usb_lease("selected", root):
                    self.fail("public state")
            directory.rmdir()
            directory.symlink_to(root, target_is_directory=True)
            with self.assertRaises(ValueError):
                with usb_lease("selected", root):
                    self.fail("symlink state")


if __name__ == "__main__":
    unittest.main()
