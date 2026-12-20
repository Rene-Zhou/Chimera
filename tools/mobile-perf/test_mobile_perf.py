"""合成计时与平台命令替身，不接触设备。"""

import io
import json
import subprocess
import unittest
from contextlib import redirect_stderr, redirect_stdout
from unittest.mock import call, patch

import mobile_perf as perf

APP = "io.github.rene.chimera.debug"
UDID = "12345678-1234-1234-1234-123456789abc"
BUNDLE = "/sim/Containers/Bundle/Application/001/Chimera.app"
IOS = f"{APP}: 73\nreal 0.45\nuser 0.01\nsys 0.03\n"
ANDROID = f"""Starting: Intent {{ cmp={APP}/.MainActivity }}
Status: ok
LaunchState: COLD
Activity: {APP}/.MainActivity
TotalTime: 812
WaitTime: 918
Complete
"""


def timing(key, value):
    return f"CHIMERA_PERF {key} {value}\n"


def batch(cold, index, search):
    return (timing("cold_readable", cold) + timing("first_index", index)
            + timing("indexed_search", search) * 20)


def report(data="", *args):
    with patch("sys.stdin", io.StringIO(data)), redirect_stdout(io.StringIO()) as out:
        code = perf.main([*args, "--timings", "-"])
    return code, json.loads(out.getvalue())


class Aggregation(unittest.TestCase):
    def test_thresholds(self):
        for cold, index, search, rss, expected in (
            (2999999, 30000000, 299999, 292968, ["pass"] * 4),
            (3000000, 30000001, 300000, 292969, ["fail"] * 4),
        ):
            with self.subTest(expected=expected), patch.object(
                perf, "read_rss", return_value=rss
            ), patch("time.sleep"):
                code, result = report(batch(cold, index, search), "android",
                                      "--device", "emulator-5554", "--reading-pid", "73",
                                      "--workload", "benchmark")
                self.assertEqual(code, 0 if expected[0] == "pass" else 1)
                metrics = result["metrics"]
                self.assertEqual([metrics[k]["status"] for k in (
                    "cold_readable", "first_index", "indexed_search", "main_rss"
                )], expected)
                self.assertEqual(metrics["main_rss"]["value"], rss * 1024 / 1_000_000)
                self.assertEqual(metrics["cold_readable"]["value"], cold / 1000)

    def test_nearest_rank_and_max(self):
        data = batch(1, 2, 1000) + timing("indexed_search", 999999)
        data += timing("cold_readable", 3000001) + timing("indexed_search", 22000)
        code, result = report(data, "ios")
        self.assertEqual(code, 1)
        self.assertEqual(result["workload"], "fixture")
        metrics = result["metrics"]
        self.assertEqual(metrics["cold_readable"]["value"], 3000.001)
        self.assertEqual(metrics["indexed_search"]["value"], 22)
        self.assertEqual(metrics["indexed_search"]["n"], 22)

    def test_empty_and_insufficient(self):
        for data in ("", timing("indexed_search", 5) * 19):
            code, result = report(data, "android")
            self.assertEqual(code, 2)
            for item in result["metrics"].values():
                self.assertEqual(item["status"], "unmeasured")
                self.assertIsNone(item["value"])

    def test_failure_is_never_dropped(self):
        code, result = report(batch(1, 2, 3) + timing("indexed_search", "failed"), "ios")
        self.assertEqual(code, 2)
        item = result["metrics"]["indexed_search"]
        self.assertEqual((item["n"], item["failed"], item["status"]), (20, 1, "unmeasured"))
        self.assertIsNone(item["value"])

    def test_host_samples_and_partial_failures(self):
        data = timing("first_index", 1) + timing("indexed_search", 1234) * 20
        metrics = perf.timings(data.replace("\n", "\r\n"))
        self.assertEqual(metrics["cold_readable"]["status"], "unmeasured")
        self.assertEqual(metrics["first_index"]["value"], 0.001)
        self.assertEqual(metrics["indexed_search"]["value"], 1.234)
        failed = perf.timings(data + timing("first_index", "failed"))
        self.assertEqual(failed["first_index"]["failed"], 1)
        self.assertIsNone(failed["first_index"]["value"])
        self.assertEqual(failed["indexed_search"]["status"], "pass")

    def test_strict_timing_lines(self):
        maximum = "9" * 15
        valid = timing("first_index", maximum).rstrip("\n")
        self.assertEqual(perf.timings(valid)["first_index"]["n"], 1)
        for token in ("01", "+1", "１", maximum + "0", "failed ", "1\t"):
            with self.subTest(token=token), self.assertRaises(ValueError):
                perf.timings(timing("first_index", token))
        for separator in ("\n\n", "\v", "\f", "\x85", "\u2028", "\u2029"):
            with self.subTest(separator=separator), self.assertRaises(ValueError):
                perf.timings(valid + separator + valid)

    def test_invalid_input_never_echoes_or_passes(self):
        for token in ("0", "-1", "1.2", "NaN", "1e7", "7 private", "9" * 100):
            with self.subTest(token=token), redirect_stderr(io.StringIO()) as err:
                code, result = report(batch(1, 2, 3) + timing("cold_readable", token), "ios")
                self.assertEqual(code, 2)
                self.assertTrue(result["input_error"])
                self.assertNotIn("private", json.dumps(result) + err.getvalue())
        for line in ("private\n", timing("private", 123), timing("main_rss", 1)):
            code, result = report(line, "ios")
            self.assertTrue(result["input_error"])
            self.assertNotIn("private", json.dumps(result))

    def test_file_failure_and_argument_privacy(self):
        with patch("pathlib.Path.read_text", side_effect=PermissionError("private")), \
                redirect_stderr(io.StringIO()) as err, redirect_stdout(io.StringIO()) as out:
            self.assertEqual(perf.main(["ios", "--timings", "private", "--launch", "private"]), 2)
            self.assertTrue(json.loads(out.getvalue())["input_error"])
            with self.assertRaises(SystemExit) as exit_code:
                perf.main(["ios", "--unknown", "private"])
            self.assertEqual(exit_code.exception.code, 2)
            self.assertNotIn("private", out.getvalue() + err.getvalue())


class Platform(unittest.TestCase):
    def test_empty_paths_are_not_omitted(self):
        for platform in ("ios", "android"):
            for flag in ("--launch", "--timings"):
                args = [platform, flag, ""]
                if flag == "--launch":
                    args.extend(["--timings", "-"])
                with self.subTest(args=args), redirect_stdout(io.StringIO()) as out, \
                        patch("sys.stdin", io.StringIO(batch(1, 2, 3))), \
                        patch.object(perf, "_memory", return_value=perf.summarize("main_rss", [1] * 5, 0)):
                    self.assertEqual(perf.main(args), 2)
                    self.assertTrue(json.loads(out.getvalue())["input_error"])

    def test_android_requires_one_complete_receipt(self):
        short = ANDROID.split("\n", 1)[1]
        self.assertEqual(perf.launch_ms("android", short, APP), 812)
        for wait in ("", "WaitTime: bad\n", "WaitTime: -1\n", "WaitTime: 1.5\n",
                     "WaitTime: 918\nWaitTime: 918\n", "WaitTime: 918\nunknown\n"):
            data = ANDROID.replace("WaitTime: 918\n", wait)
            with self.subTest(wait=wait), patch("pathlib.Path.read_text", return_value=data), \
                    patch.object(perf, "_memory", return_value=perf.summarize("main_rss", [1] * 5, 0)):
                code, result = report(batch(1, 2, 3), "android", "--launch", "receipt")
                self.assertEqual(code, 2)
                self.assertTrue(result["input_error"])
                self.assertEqual(result["system_launch"]["status"], "unmeasured")

    @patch("subprocess.run")
    def test_no_implicit_device_or_pid(self, run):
        for args in (["--device", "emulator-5554"], ["--reading-pid", "73"],
                     ["--device", "emulator-5554", "--reading-pid", "0"],
                     ["--device", "real-phone", "--reading-pid", "73"]):
            with self.assertRaises(SystemExit), redirect_stderr(io.StringIO()):
                perf.main(["android", *args])
        run.assert_not_called()

    def test_launch_is_diagnostic_only(self):
        for platform, data, ms in (("ios", IOS, 450), ("android", ANDROID, 812)):
            with patch("sys.stdin", io.StringIO(data)), redirect_stdout(io.StringIO()) as out:
                self.assertEqual(perf.main([platform, "--launch", "-"]), 2)
                result = json.loads(out.getvalue())
                self.assertEqual(result["system_launch"]["value"], ms)
                self.assertEqual(result["system_launch"]["status"], "observed")
                self.assertEqual(result["metrics"]["cold_readable"]["status"], "unmeasured")

    def test_reject_failed_warm_ambiguous_or_unrelated_launch(self):
        for data in (ANDROID.replace("ok", "timeout"), ANDROID.replace("COLD", "WARM"),
                     ANDROID + ANDROID, ANDROID.replace(APP, "private"), "WaitTime: 10",
                     ANDROID.replace("Complete", ""), "Warning: already running\n" + ANDROID):
            with self.subTest(data=data):
                self.assertIsNone(perf.launch_ms("android", data, APP))
        for data in (IOS + IOS, IOS.replace(APP, "private"), "real 1.2\n", IOS.replace("73", "0"),
                     IOS.replace("0.01", "...")):
            self.assertIsNone(perf.launch_ms("ios", data, APP))

    @patch("subprocess.run")
    def test_ios_other_process_and_wrong_launch_pid(self, run):
        run.side_effect = [subprocess.CompletedProcess([], 0, BUNDLE + "\n"),
                           subprocess.CompletedProcess([], 0, "1234 /other.app/private\n")]
        with patch("pathlib.Path.read_text", return_value=IOS.replace("73", "74")):
            code, result = report("", "ios", "--device", UDID, "--reading-pid", "73",
                                  "--launch", "receipt")
        self.assertEqual(code, 2)
        self.assertTrue(result["input_error"])
        self.assertEqual(result["system_launch"]["status"], "unmeasured")
        self.assertEqual(result["metrics"]["main_rss"]["failed"], 1)
        self.assertNotIn("private", json.dumps(result))

    @patch("time.sleep")
    @patch("subprocess.run")
    def test_ios_rss(self, run, sleep):
        run.return_value.stdout = f"  123456 {BUNDLE}/Chimera\n"
        run.side_effect = [subprocess.CompletedProcess([], 0, BUNDLE + "\n")] + [run.return_value] * 5
        with patch.object(perf, "read_footprint", return_value={}):
            code, result = report("", "ios", "--device", UDID, "--reading-pid", "73")
        self.assertEqual(code, 2)
        self.assertEqual(result["metrics"]["main_rss"]["value"], 126.418944)
        self.assertEqual(run.call_args_list[0].args[0],
                         ["xcrun", "simctl", "get_app_container", UDID, APP, "app"])
        self.assertEqual(run.call_args.args[0], ["ps", "-ww", "-p", "73", "-o", "rss=,comm="])
        self.assertEqual(sleep.call_args_list, [call(1)] * 4)

    def test_footprint_units_and_missing_fields(self):
        for value, mb in (("524288B", 0.524288), ("512 K", 0.524288),
                          ("77.9M", 81.6840704), ("1.5G", 1610.612736)):
            with self.subTest(value=value):
                self.assertEqual(perf.parse_footprint(f"  Physical footprint:  {value}  \n"),
                                 {"physical_footprint_mb": mb})
        self.assertEqual(perf.parse_footprint("Physical footprint (peak): 97.1M"),
                         {"physical_footprint_peak_mb": 101.8167296})
        for value in ("NaN", "-2M", "3X", "1M private", "12.3.4M", "1\n2M"):
            self.assertEqual(perf.parse_footprint(f"Physical footprint: {value}"), {})

    @patch("time.sleep")
    @patch("subprocess.run")
    def test_ios_footprint_is_diagnostic_only(self, run, sleep):
        summary = ("Path: private\nPhysical footprint:  77.9M\n"
                   "Physical footprint (peak): 97.1M\n")
        run.side_effect = [subprocess.CompletedProcess([], 0, BUNDLE)] + [
            subprocess.CompletedProcess([], 0, f"400000 {BUNDLE}/Chimera")
        ] * 5 + [subprocess.CompletedProcess([], 0, summary)]
        code, result = report(batch(1, 2, 3), "ios", "--device", UDID, "--reading-pid", "73")
        self.assertEqual(run.call_args.args[0], ["vmmap", "-summary", "73"])
        self.assertEqual(result["diagnostics"], {"physical_footprint_mb": 81.6840704,
                                                 "physical_footprint_peak_mb": 101.8167296})
        self.assertNotIn("private", json.dumps(result))
        self.assertEqual(result["metrics"]["main_rss"], perf.summarize("main_rss", [400000] * 5, 0))
        self.assertEqual(code, 1)

    @patch("time.sleep")
    @patch("subprocess.run")
    def test_ios_footprint_unavailable_does_not_invalidate_rss(self, run, sleep):
        for failure in (FileNotFoundError("private"), subprocess.TimeoutExpired("private", 5),
                        subprocess.CalledProcessError(1, "private"),
                        subprocess.CompletedProcess([], 0, "private")):
            run.side_effect = [subprocess.CompletedProcess([], 0, BUNDLE)] + [
                subprocess.CompletedProcess([], 0, f"1024 {BUNDLE}/Chimera")
            ] * 5 + [failure]
            code, result = report(batch(1, 2, 3), "ios", "--device", UDID, "--reading-pid", "73")
            self.assertEqual(code, 0)
            self.assertFalse(result["input_error"])
            self.assertFalse(result.get("diagnostics"))
            self.assertNotIn("private", json.dumps(result))

    @patch("time.sleep")
    @patch("subprocess.run")
    def test_android_rss_max(self, run, sleep):
        run.side_effect = [subprocess.CompletedProcess([], 0, f"PID RSS NAME\n73 {n} {APP}\n")
                           for n in (128, 512, 1024, 256, 128)]
        code, result = report("", "android", "--device", "emulator-5554", "--reading-pid", "73")
        self.assertEqual(result["metrics"]["main_rss"]["value"], 1.048576)
        self.assertEqual(run.call_args.args[0], ["adb", "-s", "emulator-5554", "shell",
                                                "ps", "-p", "73", "-o", "PID,RSS,NAME"])

    @patch("time.sleep")
    @patch("subprocess.run")
    def test_missing_pid_wrong_process_or_command_failure(self, run, sleep):
        good = subprocess.CompletedProcess([], 0, f"PID RSS NAME\n73 100 {APP}\n")
        for bad in (FileNotFoundError("private"), subprocess.TimeoutExpired("private", 1),
                    subprocess.CalledProcessError(2, "private"),
                    subprocess.CompletedProcess([], 0, f"PID RSS NAME\n74 100 {APP}\n"),
                    subprocess.CompletedProcess([], 0, "PID RSS NAME\n73 100 private\n")):
            run.side_effect = [good] * 4 + [bad]
            with redirect_stderr(io.StringIO()) as err:
                code, result = report("", "android", "--device", "emulator-5554", "--reading-pid", "73")
            self.assertEqual(code, 2)
            item = result["metrics"]["main_rss"]
            self.assertEqual((item["status"], item["n"], item["failed"]), ("unmeasured", 4, 1))
            self.assertNotIn("private", json.dumps(result) + err.getvalue())


if __name__ == "__main__":
    unittest.main()
