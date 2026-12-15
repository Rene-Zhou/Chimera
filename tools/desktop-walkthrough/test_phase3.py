"""桌面走查的进程判定。全部使用替身，不启动应用或访问用户状态。"""

import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import unittest
from unittest.mock import call, patch

import phase3


class LaunchTests(unittest.TestCase):
    root = Path("/test-phase3")

    def setUp(self):
        self.start_patch(patch.object(subprocess, "check_output", return_value="/bin/sh\n"))
        self.popen = self.start_patch(patch.object(subprocess, "Popen"))
        self.child = self.popen.return_value
        self.child.returncode = None
        self.child.poll.return_value = None
        self.child.wait.return_value = -signal.SIGTERM
        self.status = self.start_patch(patch.object(phase3, "poll", return_value="prepared"))

    def start_patch(self, patcher):
        self.addCleanup(patcher.stop)
        return patcher.start()

    def launch(self, expected="prepared"):
        phase3.launch(self.root / "target/debug/chimera-app", self.root, expected)

    @patch.dict(os.environ, CHIMERA_SMOKE="1", CHIMERA_STATE_DIR="/other", TAURI_CONFIG="{}")
    def test_both_checkpoints_require_our_sigterm_and_isolated_state(self):
        for expected in ("prepared", "passed"):
            with self.subTest(expected=expected):
                self.child.reset_mock()
                self.status.return_value = expected
                self.launch(expected)
                env = self.popen.call_args.kwargs["env"]
                self.assertNotIn("CHIMERA_SMOKE", env)
                self.assertNotIn("TAURI_CONFIG", env)
                self.assertEqual(env["CHIMERA_STATE_DIR"], str(self.root / "state"))
                self.assertEqual(env["CHIMERA_CACHE_DIR"], str(self.root / "cache"))
                self.assertEqual(self.child.method_calls, [
                    call.poll(), call.poll(), call.terminate(), call.wait(timeout=5),
                ])

    def test_existing_instance_prevents_launch(self):
        subprocess.check_output.return_value = "/Applications/Chimera.app/Contents/MacOS/Chimera\n"
        with self.assertRaisesRegex(RuntimeError, "已有 Chimera"):
            self.launch()
        self.popen.assert_not_called()

    def test_early_exit_before_read(self):
        self.child.poll.return_value = 0
        with self.assertRaisesRegex(RuntimeError, "提前退出"):
            self.launch()
        self.status.assert_not_called()
        self.child.terminate.assert_not_called()
        self.child.kill.assert_not_called()

    def test_exit_during_checkpoint_read_even_with_expected_signal(self):
        for code in (0, 1, -signal.SIGTERM):
            with self.subTest(code=code):
                self.child.poll.side_effect = [None, code, code]
                with self.assertRaisesRegex(RuntimeError, "提前退出"):
                    self.launch()
                self.child.terminate.assert_not_called()
                self.child.kill.assert_not_called()

    def test_unexpected_wait_code(self):
        for code in (0, 2, -signal.SIGABRT, -signal.SIGKILL):
            with self.subTest(code=code):
                self.child.poll.side_effect = [None, None, code]
                self.child.wait.return_value = code
                with self.assertRaisesRegex(RuntimeError, "未按 SIGTERM 退出"):
                    self.launch()
                self.child.kill.assert_not_called()

    def test_terminate_did_not_send_a_signal(self):
        def exited():
            self.child.returncode = -signal.SIGTERM
            self.child.poll.return_value = self.child.returncode

        self.child.terminate.side_effect = exited
        with self.assertRaisesRegex(RuntimeError, "提前退出"):
            self.launch()
        self.child.kill.assert_not_called()

    def test_terminate_timeout_kills_and_reaps_but_fails(self):
        self.child.wait.side_effect = [subprocess.TimeoutExpired("child", 5), -signal.SIGKILL]
        with self.assertRaisesRegex(RuntimeError, "退出超时"):
            self.launch()
        self.child.terminate.assert_called_once()
        self.child.kill.assert_called_once()
        self.assertEqual(self.child.wait.call_count, 2)

    @patch.object(phase3.time, "monotonic", side_effect=[0, 121])
    def test_checkpoint_timeout_reaps_child(self, _clock):
        with self.assertRaisesRegex(RuntimeError, "等待 prepared 超时"):
            self.launch()
        self.child.kill.assert_called_once()
        self.child.wait.assert_called_once()

    def test_checkpoint_read_crossing_deadline_fails(self):
        for expected in ("prepared", "passed"):
            for completed in (120.0, 120.5):
                with self.subTest(expected=expected, completed=completed):
                    self.child.reset_mock()
                    self.status.return_value = expected
                    with patch.object(phase3.time, "monotonic", side_effect=[0, 119.9, completed]):
                        with self.assertRaisesRegex(RuntimeError, f"等待 {expected} 超时"):
                            self.launch(expected)
                    self.child.terminate.assert_not_called()
                    self.child.kill.assert_called_once()
                    self.child.wait.assert_called_once()

    def test_ui_failure_reaps_child(self):
        self.status.return_value = "FAIL 第 4 处未按引用定位"
        with self.assertRaisesRegex(RuntimeError, "FAIL 第 4 处"):
            self.launch()
        self.child.kill.assert_called_once()
        self.child.wait.assert_called_once()

    @patch("sys.stderr")
    def test_cleanup_error_preserves_original_failure(self, _stderr):
        self.status.side_effect = sqlite3.OperationalError("读取失败")
        self.child.kill.side_effect = ProcessLookupError()
        with self.assertRaisesRegex(sqlite3.OperationalError, "读取失败"):
            self.launch()
        self.child.wait.assert_called_once()


if __name__ == "__main__":
    unittest.main()
