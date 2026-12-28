"""用重定向的标准流复现 Windows CI 和 UTF-8 环境。"""
import os
from pathlib import Path
import subprocess
import sys
import unittest

SCRIPT = Path(__file__).with_name("check-network.py")
ROUND = ("ai=false verified=true control=1/1 tcp=0 udp=0 checks="
         "closed,denied,denied,denied,closed,denied,closed,closed,silent,silent,closed")
SECOND = ROUND.replace("false", "true")


class NetworkReportTest(unittest.TestCase):
    def test_redirected_output(self):
        for encoding in ("cp1252", "utf-8"):
            for second, error in (
                (SECOND, ""),
                ("", "Expected one PASS header and two loopback rounds"),
                (SECOND.replace("tcp=0", "tcp=1"),
                 "Unexpected AI state, positive control or packet count"),
                (SECOND.replace("closed", "silent", 1),
                 "Unexpected page or subframe check result"),
            ):
                with self.subTest(encoding=encoding, error=error):
                    result = subprocess.run(
                        [sys.executable, SCRIPT, "desktop"],
                        input=f"CHIMERA_NETWORK PASS\n{ROUND}\n{second}\n",
                        env=dict(os.environ, PYTHONIOENCODING=encoding),
                        capture_output=True, encoding=encoding,
                    )
                    self.assertEqual(result.returncode, 1 if error else 0, result.stderr)
                    self.assertEqual(result.stderr.strip(), error)
                    if error:
                        self.assertNotIn("2/2", result.stdout)
                    else:
                        self.assertEqual(result.stdout.splitlines(),
                                         [ROUND, SECOND, "desktop loopback passed 2/2"])
