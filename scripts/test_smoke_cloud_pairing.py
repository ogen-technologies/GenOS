"""The pairing observer must never mistake metadata for a completed import."""
import hashlib
import json
from pathlib import Path
from types import SimpleNamespace
import tempfile
import unittest
from unittest.mock import patch

import smoke_cloud_pairing as pairing


SOURCE = "1a" * 32
TARGET = "2b" * 32
RECEIVER = "3c" * 32
CODE = "4d" * 16


def state(*, available=True, pending=False, error=False, page="keys", keys=1):
    return (f"KEY_PORTFOLIO_STATE available={str(available).lower()} "
            f"pending={str(pending).lower()} keys={keys} revision=11 "
            f"error={str(error).lower()} generation=0 page={page}\n").encode()


def key(*, local="Absent", version=1, fingerprint=SOURCE, recipients=1):
    return (f"KEY_PORTFOLIO_KEY index=0 version={version} state=Active algorithm=MlDsa65 "
            f"local={local} fingerprint={fingerprint} recipients={recipients}\n").encode()


def enrollment(*, status="AwaitingApproval", code=CODE, expires=1795000600):
    return (f"KEY_PORTFOLIO_ENROLLMENT state={status} code={code} device={TARGET} "
            f"receiving={RECEIVER} expires={expires}\n").encode()


def device(*, index=0, current=False, active=True, epoch=2, receiving=RECEIVER):
    return (f"KEY_PORTFOLIO_DEVICE index={index} current={str(current).lower()} "
            f"active={str(active).lower()} epoch={epoch} fingerprint={TARGET} receiving={receiving}\n").encode()


class PairingObserver(unittest.TestCase):
    def test_private_key_availability_is_not_inferred_from_cloud_metadata(self):
        metadata = state() + key()
        self.assertTrue(pairing.ready(metadata, page="keys"))
        self.assertEqual(pairing.key_metadata(metadata)["local"], "Absent")
        candidates = [metadata, state() + key(local="Available", fingerprint=TARGET),
                      state(pending=True) + key(local="Available"),
                      state(error=True) + key(local="Available"),
                      state() + key(local="Available", recipients=2)]

        def observer(_guest, predicate, _description, **_options):
            self.assertEqual([predicate(s) for s in candidates], [False, False, False, False, True])
            return candidates[-1]

        with patch.object(pairing, "await_state", observer):
            result = pairing.require_key(object(), local="Available", recipients=2, fingerprint=SOURCE)
        self.assertEqual(pairing.key_metadata(result)["fingerprint"], SOURCE)

    def test_sharing_requires_the_new_envelope_version_and_the_same_private_key(self):
        candidates = [state() + key(local="Available", version=1, recipients=2),
                      state() + key(local="Available", version=2, recipients=2, fingerprint=TARGET),
                      state() + key(local="Available", version=2, recipients=2)]

        def observer(_guest, predicate, _description, **_options):
            self.assertEqual([predicate(s) for s in candidates], [False, False, True])
            return candidates[-1]

        with patch.object(pairing, "await_state", observer):
            pairing.require_key(object(), version=2, local="Available", recipients=2, fingerprint=SOURCE)

    def test_ui_success_requires_committed_current_projection(self):
        for change in ({"available": False}, {"pending": True}, {"error": True}, {"page": "receivers"}):
            self.assertFalse(pairing.ready(state(**change), page="keys"))
        self.assertTrue(pairing.ready(state(available=False), connected=False))
        self.assertFalse(pairing.ready(b"KEY_PORTFOLIO_STATE available=true pending=false keys=1 revision=1 error=false"))
        self.assertIsNone(pairing.wallet_state(state(page="keysmalformed")))

    def test_public_code_and_both_fingerprints_are_required_for_review(self):
        offered = pairing.enrollment_metadata(enrollment())
        reviewed = pairing.enrollment_metadata(enrollment(status="Review"))
        self.assertTrue(pairing.same_enrollment(reviewed, offered))
        for field, bad in (("code", "5e" * 16), ("device", SOURCE), ("receiving", SOURCE)):
            self.assertFalse(pairing.same_enrollment(reviewed | {field: bad}, offered))
        for malformed in (enrollment(code=CODE[:-1]), enrollment(code=CODE + "f"),
                          enrollment(code=CODE.upper()), enrollment(expires=0)):
            self.assertIsNone(pairing.enrollment_metadata(malformed))

    def test_local_proposal_does_not_require_a_cloud_session(self):
        candidates = [state(available=False, page="enrollment") + enrollment(),
                      state(available=False, pending=True, page="enrollment") + enrollment(),
                      state(available=False, error=True, page="enrollment") + enrollment(),
                      state(available=False, page="enrollment") + enrollment(status="Review")]

        def observer(_guest, predicate, _description, **_options):
            self.assertEqual([predicate(s) for s in candidates], [True, False, False, False])
            return candidates[0]

        with patch.object(pairing, "await_state", observer):
            self.assertEqual(pairing.require_enrollment(object(), "AwaitingApproval"), candidates[0])

    def test_share_selects_only_the_exact_active_distinct_receiver(self):
        offered = pairing.enrollment_metadata(enrollment())
        self.assertEqual(pairing.other_receiver(device(index=3), offered)["index"], 3)
        self.assertIsNone(pairing.other_receiver(b"", offered))
        for invalid in (device(current=True), device(active=False), device(epoch=0),
                        device(receiving=SOURCE), device(receiving="none")):
            with self.assertRaises(AssertionError):
                pairing.other_receiver(invalid, offered)
        with self.assertRaises(AssertionError):
            pairing.devices_metadata(device() + device())
        with self.assertRaises(AssertionError):
            pairing.other_receiver(device() + device(index=1), offered)

    def test_address_is_typed_as_real_azerty_keys_without_service_injection(self):
        typed, commands = [], []
        guest = SimpleNamespace(type_character=typed.append, qmp=lambda *args: commands.append(args))
        with patch.object(pairing.time, "sleep"):
            pairing.public_input(SimpleNamespace(guest=guest), "a@b-c.d_1")
        self.assertEqual(typed, list("abcd1"))
        self.assertEqual([name for name, _ in commands], ["send-key"] * 4)
        self.assertEqual([[k["data"] for k in args["keys"]] for _, args in commands],
                         [["alt_r", "0"], ["6"], ["shift", "comma"], ["8"]])
        with patch.object(pairing.time, "sleep"), self.assertRaises(AssertionError):
            pairing.public_input(SimpleNamespace(guest=guest), "\n")

    def test_two_guests_retain_identical_bytes_during_an_unrelated_rebuild(self):
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            source = folder / "build" / "gen-kernel"
            source.parent.mkdir()
            source.write_bytes(b"ELF identity A")
            expected = hashlib.sha256(source.read_bytes()).hexdigest()
            source.with_suffix(".json").write_text(json.dumps({"sha256": expected}))
            retained = folder / "retained"
            retained.mkdir()
            kernel, actual, provenance = pairing.freeze_kernel(source, retained)
            source.write_bytes(b"ELF identity B")
            self.assertEqual(actual, expected)
            self.assertEqual(kernel.read_bytes(), b"ELF identity A")
            self.assertEqual(kernel.stat().st_mode & 0o222, 0)
            self.assertIsNone(provenance)

    def test_mismatched_manifest_never_becomes_same_binary_evidence(self):
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            source = folder / "build" / "gen-kernel"
            source.parent.mkdir()
            source.write_bytes(b"ELF identity A")
            source.with_suffix(".json").write_text(json.dumps({"sha256": "00" * 32}))
            retained = folder / "retained"
            retained.mkdir()
            with self.assertRaisesRegex(AssertionError, "concurrent image/manifest"):
                pairing.freeze_kernel(source, retained)


if __name__ == "__main__":
    unittest.main()
