"""QMP pointer fixtures must land on the requested physical pixel exactly."""
import unittest
from smoke import absolute_coordinate


class PointerCoordinates(unittest.TestCase):
    def test_every_pixel_round_trips_the_hal_floor_normalization(self):
        for extent in (2, 3, 480, 800, 1280, 1440, 3200, 8192):
            for pixel in range(extent):
                raw = absolute_coordinate(pixel, extent)
                self.assertEqual(raw * (extent - 1) // 32767, pixel, (extent, pixel, raw))
                self.assertTrue(0 <= raw <= 32767)

    def test_endpoints_and_invalid_coordinates(self):
        self.assertEqual(absolute_coordinate(0, 480), 0)
        self.assertEqual(absolute_coordinate(479, 480), 32767)
        for pixel, extent in ((0, 1), (0, 0), (-1, 480), (480, 480), (0, 8193)):
            with self.assertRaises(AssertionError):
                absolute_coordinate(pixel, extent)


if __name__ == '__main__':
    unittest.main()
