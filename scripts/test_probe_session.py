import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from dataclasses import replace
from unittest.mock import patch

from device_support.bringup import validate_probe
from device_support.catalog import load
from device_support.probe_image import assemble
from device_support.probe_session import MAGIC, extract, words
from test_probe_image import PROFILE, container_header, native_image


class DiagnosticSessionTests(unittest.TestCase):
    def test_context_is_unique_bounded_and_optional_for_existing_probes(self):
        value = bytes.fromhex("0123456789abcdef0011223344556677")
        descriptor = MAGIC + value
        self.assertIsNone(extract(b"legacy probe"))
        self.assertEqual(extract(b"prefix" + descriptor + b"suffix"), value.hex())
        self.assertEqual(words(value.hex()), (int.from_bytes(value[:8], "little"), int.from_bytes(value[8:], "little")))
        for invalid in (descriptor[:-1], descriptor + descriptor, MAGIC + bytes(16)):
            with self.assertRaises(ValueError):
                extract(invalid)
        for invalid in (None, "0" * 32, "0" * 31, "x" * 32, "1" * 34):
            with self.assertRaises(ValueError):
                words(invalid)

    def test_metadata_cannot_substitute_the_context_of_an_unchanged_executable(self):
        session = "0123456789abcdef0011223344556677"
        raw = native_image()
        raw[128:160] = MAGIC + bytes.fromhex(session)
        dtb = b"fixture-tree"
        profile = replace(PROFILE, board_dtb_sha256=hashlib.sha256(dtb).hexdigest())
        image = assemble(raw, dtb, container_header(), profile)
        metadata = {"schema": 1, "device": profile.device, "kind": "native-diagnostic-probe",
                    "persistent_installation": False, "stock_template_sha256": profile.stock_boot_sha256,
                    "board_dtb_sha256": profile.board_dtb_sha256, "firmware_command_line": profile.firmware_command_line,
                    "boot_path": "temporary", "diagnostic_mode": "trace", "load_address": profile.load_address,
                    "bytes": len(image), "sha256": hashlib.sha256(image).hexdigest(),
                    "native_payload_sha256": hashlib.sha256(raw).hexdigest(), "diagnostic_session": session}
        with tempfile.TemporaryDirectory() as folder, patch("device_support.bringup.ProbeProfile.load", return_value=profile):
            path = Path(folder) / "probe.img"
            path.write_bytes(image)
            path.with_suffix(".json").write_text(json.dumps(metadata))
            validate_probe(load("mt6763-tablet"), path)
            metadata["diagnostic_session"] = "11" * 16
            path.with_suffix(".json").write_text(json.dumps(metadata))
            with self.assertRaisesRegex(ValueError, "session metadata"):
                validate_probe(load("mt6763-tablet"), path)


if __name__ == "__main__":
    unittest.main()
