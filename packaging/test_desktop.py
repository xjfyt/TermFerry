"""Regression checks for the native packaging directory."""

import unittest
from unittest.mock import patch

import desktop


class BuildDirectoryTest(unittest.TestCase):
    @patch("desktop.sys.platform", "win32")
    @patch("desktop.time.sleep")
    def test_compiler_lock_released_after_exit(self, sleep):
        with patch("desktop.TemporaryDirectory") as temp:
            temp.return_value.cleanup.side_effect = [PermissionError(), None]
            with desktop.build_directory():
                pass
            sleep.assert_called_once()
            self.assertEqual(temp.return_value.cleanup.call_count, 2)

    @patch("desktop.sys.platform", "win32")
    @patch("desktop.time.sleep")
    def test_permanent_lock_fails_packaging(self, sleep):
        with patch("desktop.TemporaryDirectory") as temp:
            temp.return_value.cleanup.side_effect = PermissionError()
            with self.assertRaises(PermissionError):
                with desktop.build_directory():
                    pass
            self.assertLess(sum(call.args[0] for call in sleep.call_args_list), 10)

    def test_original_build_error_survives_cleanup(self):
        with self.assertRaisesRegex(RuntimeError, "build failed"):
            with desktop.build_directory() as work:
                (work / "sample").touch()
                raise RuntimeError("build failed")
        self.assertFalse(work.exists())


if __name__ == "__main__":
    unittest.main()
