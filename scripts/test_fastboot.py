import subprocess
import unittest
from unittest.mock import Mock, patch

from device_support.fastboot import Fastboot, FastbootError, checked_reply, hexadecimal, variable


def reply(text, code=0):
    return subprocess.CompletedProcess([], code, "", text)


class FastbootProtocolTests(unittest.TestCase):
    def test_zero_exit_status_does_not_hide_remote_failure(self):
        with self.assertRaises(FastbootError):
            checked_reply(reply("getvar:product FAILED (remote: 'unknown command')\nFinished."))

    def test_exact_unique_variable_is_required(self):
        self.assertEqual(variable(reply("(bootloader) unlocked: yes\nFinished."), "unlocked"), "yes")
        for text in ("not-unlocked: yes", "unlocked: yes\nunlocked: no", "unlocked:", "unlocked: yes\nFAILED"):
            with self.subTest(text=text), self.assertRaises(FastbootError):
                variable(reply(text), "unlocked")

    def test_sizes_without_prefix_are_hexadecimal(self):
        self.assertEqual(hexadecimal("2000000"), 32 * 1024**2)
        self.assertEqual(hexadecimal("0x8000000"), 128 * 1024**2)
        for value in ("-1", "0", "0x", "1;erase", "１"):
            if value == "0":
                self.assertEqual(hexadecimal(value), 0)
            else:
                with self.assertRaises(FastbootError):
                    hexadecimal(value)

    def test_only_read_failures_are_retried_and_negative_answers_stay_negative(self):
        tool = Fastboot("fastboot", "selected-usb")
        with patch.object(tool, "run", side_effect=[reply("FAILED"), reply("unlocked: no")]) as run, \
                patch("device_support.fastboot.time.sleep"):
            self.assertEqual(tool.getvar("unlocked", attempts=3), "no")
            self.assertEqual(run.call_count, 2)
        with patch.object(tool, "run", return_value=reply("FAILED")) as run, \
                patch("device_support.fastboot.time.sleep"):
            with self.assertRaises(FastbootError):
                tool.getvar("unlocked", attempts=3)
            self.assertEqual(run.call_count, 3)

    def test_board_mismatch_stops_before_any_boot(self):
        tool = Fastboot("fastboot", "selected-usb")
        with patch.object(tool, "getvar", return_value="other") as read:
            with self.assertRaises(FastbootError):
                tool.require_board("expected", 33554432)
            read.assert_called_once()


if __name__ == "__main__":
    unittest.main()
