"""Verify that the QEMU driver waits for an editable Terminal prompt."""
import unittest

from smoke_terminal import has_input_cursor


class TerminalPromptTests(unittest.TestCase):
    def test_scrollback_and_busy_indicator_do_not_accept_input(self):
        # A full row of previous commands can have many more mint pixels
        # than the cursor. Only the editable row has the vertical caret.
        width, height = 48, 64
        row = b"\x8d\xf3\xd0" * width
        dots = b"\xff\xd2\x95" * 3
        frame = bytearray(width * height * 3)
        frame[40 * len(row):41 * len(row)] = row
        frame[56 * len(row):56 * len(row) + len(dots)] = dots
        self.assertFalse(has_input_cursor(width, height, frame))
        for y in range(45, 61):
            i = (width * y + 4) * 3
            frame[i:i + 3] = b"\x86\xe6\xc6"
        self.assertTrue(has_input_cursor(width, height, frame))
        # Fragmented strokes do not form an input cursor.
        i = (width * 53 + 4) * 3
        frame[i:i + 3] = bytes(3)
        self.assertFalse(has_input_cursor(width, height, frame))


if __name__ == "__main__":
    unittest.main()
