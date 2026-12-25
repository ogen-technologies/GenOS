import unittest
from compare_composition import difference, stable_region, uptime_boxes


class LogicalUi:
    dimensions = (480, 800)
    height = 800

    @staticmethod
    def point(x, y):
        return x, y


class PixelComparisonTests(unittest.TestCase):
    def test_detects_a_single_missing_pixel_in_a_large_unchanged_region(self):
        before = bytes([80, 90, 100]) * 1000
        after = bytearray(before)
        after[1500:1503] = b'\0\0\0'
        result = difference(before, after)
        self.assertEqual(result['changed_over_2'], 3)
        self.assertEqual(result['max_channel'], 100)

    def test_quantization_rounding_is_distinguished_from_rendering_loss(self):
        result = difference(bytes([0, 10, 255]), bytes([0, 12, 254]))
        self.assertEqual(result['changed_over_2'], 0)
        self.assertEqual(result['max_channel'], 2)

    def test_empty_or_truncated_regions_are_never_an_equivalent_render(self):
        for before, after in [(b'', b''), (b'123', b'12')]:
            with self.assertRaises(ValueError):
                difference(before, after)

    def test_uptime_mask_excludes_only_projected_digit_bounds(self):
        ui = LogicalUi()
        before = bytes(480 * 800 * 3)
        reference = stable_region(before, ui, 'widgets', None)
        for x, y, excluded in [(32, 230, True), (68, 240, False),
                               (35, 270, False), (30, 285, False), (240, 240, False)]:
            after = bytearray(before)
            offset = (y * 480 + x) * 3
            after[offset:offset + 3] = b'\xff\xff\xff'
            with self.subTest(point=(x, y)):
                self.assertEqual(reference == stable_region(after, ui, 'widgets', None), excluded)

    def test_uptime_mask_follows_reflow_and_never_masks_an_offscreen_digit(self):
        # The current content moves by 392 units, independently of its rail.
        for shift in (80, 200, 340):
            with self.subTest(shift=shift):
                self.assertEqual(uptime_boxes(shift), [])
        boxes = uptime_boxes(420)
        self.assertTrue(boxes)
        self.assertTrue(all(12 <= left < right <= 404 and top == 227 and bottom == 251
                            for left, top, right, bottom in boxes))
