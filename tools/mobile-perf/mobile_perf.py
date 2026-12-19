#!/usr/bin/env python3
"""移动端性能基线。只读取本次测试会话的计时和指定应用进程的内存指标。"""

import argparse
import json
import re
import subprocess
import sys
import time
from decimal import Decimal
from pathlib import Path

# 键、最少样本数、目标（毫秒或十进制 MB）。输入分别为微秒和 KiB。
TARGETS = {
    "cold_readable": (1, 3000),
    "first_index": (1, 30000),
    "indexed_search": (20, 300),
    "main_rss": (5, 300),
}
TIMING_LINE = re.compile(r"CHIMERA_PERF ([a-z_]+) (failed|[1-9][0-9]{0,14})(?:\r?\n|\Z)")


def summarize(key, samples, failed):
    """仅对完整的批次判定，沿用 search-eval 的最近秩 p95。"""
    minimum, limit = TARGETS[key]
    count = len(samples)
    memory = key == "main_rss"
    search = key == "indexed_search"
    inclusive = key == "first_index"
    result = {
        "n": count, "failed": failed, "minimum": minimum,
        "stat": "p95" if search else "max", "unit": "MB" if memory else "ms",
        "target": f"{'<=' if inclusive else '<'}{limit}",
        "value": None, "status": "unmeasured",
    }
    if count >= minimum and not failed:
        raw = sorted(samples)[(count * 95 + 99) // 100 - 1] if search else max(samples)
        value = raw * 1024 / 1_000_000 if memory else raw / 1000
        passed = value <= limit if inclusive else value < limit
        result.update(value=value, status="pass" if passed else "fail")
    return result


def timings(data):
    """只接收固定标签。任何格式错误都使这批计时无效。"""
    values = {key: [] for key in TARGETS if key != "main_rss"}
    failures = dict.fromkeys(values, 0)
    # 原地逐行匹配，避免 splitlines 复制所有行或将垂直制表符等误当成换行。
    offset = 0
    while offset < len(data):
        match = TIMING_LINE.match(data, offset)
        if not match or match[1] not in values:
            raise ValueError
        offset = match.end()
        if match[2] == "failed":
            failures[match[1]] += 1
        else:
            values[match[1]].append(int(match[2]))
    return {key: summarize(key, samples, failures[key]) for key, samples in values.items()}


def launch_ms(platform, data, app, pid=None):
    """从单次系统回执提取诊断值。它不参加冷启动到可读判定。"""
    name = re.escape(app)
    if platform == "ios":
        seconds = r"[0-9]{1,8}(?:\.[0-9]{1,9})?"
        match = re.fullmatch(
            rf"{name}: ([1-9][0-9]*)\s+real\s+({seconds})"
            rf"\s+user\s+{seconds}\s+sys\s+{seconds}", data.strip()
        )
        if match and (pid is None or pid == match[1]) and Decimal(match[2]) > 0:
            return float(Decimal(match[2]) * 1000)
    else:
        # 只允许一份完整回执。WaitTime 必须有效，但不能替代 TotalTime。
        receipt = "\n".join(line.strip() for line in data.strip().splitlines())
        match = re.fullmatch(
            rf"(?:Starting: Intent \{{ cmp={name}/\S+ \}}\n)?"
            rf"Status: ok\nLaunchState: COLD\nActivity: {name}/\S+\n"
            r"TotalTime: ([1-9][0-9]{0,9})\nWaitTime: [0-9]{1,10}\nComplete", receipt
        )
        if match:
            return int(match[1])
    return None


def _command(*args):
    return subprocess.run(list(args), check=True, capture_output=True, text=True,
                          timeout=5).stdout.strip()


def parse_footprint(summary):
    """仅提取 vmmap 摘要的当前值与进程峰值，统一换算为十进制 MB。"""
    diagnostics = {}
    for line in summary.splitlines():
        match = re.fullmatch(
            r"Physical footprint( \(peak\))?:\s*([0-9]{1,15}(?:\.[0-9]{1,9})?)\s*([BKMGT])",
            line.strip(),
        )
        if match:
            key = "physical_footprint_peak_mb" if match[1] else "physical_footprint_mb"
            size = Decimal(match[2]) * 1024 ** "BKMGT".index(match[3])
            diagnostics[key] = float(size / 1_000_000)
    return diagnostics


def read_footprint(pid):
    """诊断采集独立于 RSS 判定，命令不可用或超时均省略。"""
    try:
        return parse_footprint(_command("vmmap", "-summary", pid))
    except (OSError, subprocess.SubprocessError, ValueError):
        return {}


def read_rss(args, bundle):
    """读指定 PID 的主进程 RSS（KiB），同时验证进程归属。"""
    pid = args.reading_pid
    if args.platform == "ios":
        row = _command("ps", "-ww", "-p", pid, "-o", "rss=,comm=")
        rss, executable = row.split(maxsplit=1)
        if Path(executable).parent != bundle:
            raise ValueError
    else:
        rows = _command("adb", "-s", args.device, "shell", "ps", "-p", pid,
                        "-o", "PID,RSS,NAME")
        header, row = rows.splitlines()
        actual, rss, name = row.split()
        if header.split() != ["PID", "RSS", "NAME"] or actual != pid or name != args.app:
            raise ValueError
    if not re.fullmatch(r"[1-9][0-9]{0,11}", rss):
        raise ValueError
    return int(rss)


def _memory(args):
    samples = []
    failed = 0
    if args.reading_pid:
        try:
            bundle = None
            if args.platform == "ios":
                bundle = Path(_command("xcrun", "simctl", "get_app_container",
                                       args.device, args.app, "app"))
                if not bundle.is_absolute() or bundle.suffix != ".app":
                    raise ValueError
            for i in range(TARGETS["main_rss"][0]):
                if i:
                    time.sleep(1)
                samples.append(read_rss(args, bundle))
        except (OSError, subprocess.SubprocessError, ValueError):
            failed = 1
    return summarize("main_rss", samples, failed)


def _input(path):
    if path == "-":
        return sys.stdin.read()
    return Path(path).read_text(encoding="utf-8")


class _Parser(argparse.ArgumentParser):
    def error(self, message):
        self.exit(2, "参数无效，请查看 --help。\n")


def main(argv=None):
    """汇总单平台、单工作负载的一次测试会话，向标准输出写入 JSON。"""
    parser = _Parser(description=__doc__, allow_abbrev=False)
    parser.add_argument("platform", choices=("ios", "android"))
    parser.add_argument("--workload", choices=("fixture", "benchmark"), default="fixture")
    parser.add_argument("--app", default="io.github.rene.chimera.debug", help="应用标识")
    parser.add_argument("--timings", help="应用计时文件，- 表示标准输入")
    parser.add_argument("--launch", help="单次系统启动回执，- 表示标准输入")
    parser.add_argument("--reading-pid", help="确认已在阅读的主进程 PID")
    parser.add_argument("--device", help="iOS 模拟器 UDID 或 Android AVD 的 emulator-N 序列号")
    args = parser.parse_args(argv)
    device = (r"[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}"
              if args.platform == "ios" else r"emulator-[0-9]+")
    if (args.timings == args.launch == "-"
            or not re.fullmatch(r"[a-zA-Z][a-zA-Z0-9_-]*(?:\.[a-zA-Z0-9_-]+)+", args.app)
            or (args.device is None) != (args.reading_pid is None)
            or (args.device is not None and not re.fullmatch(device, args.device))
            or (args.reading_pid is not None and not re.fullmatch(r"[1-9][0-9]{0,8}", args.reading_pid))):
        parser.error("参数无效")

    error = False
    try:
        metrics = timings(_input(args.timings) if args.timings is not None else "")
    except (OSError, ValueError):
        metrics = timings("")
        error = True
    system = None
    if args.launch is not None:
        try:
            system = launch_ms(args.platform, _input(args.launch), args.app, args.reading_pid)
        except (OSError, ValueError):
            pass
        if system is None:
            error = True
    metrics["main_rss"] = _memory(args)
    result = {
        "platform": args.platform, "workload": args.workload, "input_error": error,
        "system_launch": {
            "source": "simctl_wall" if args.platform == "ios" else "am_total_time",
            "unit": "ms", "value": system,
            "status": "observed" if system is not None else "unmeasured",
        },
        "metrics": metrics,
    }
    # 只在五次 RSS 均验证进程归属后运行一次，避免干扰采样间隔。
    if args.platform == "ios" and args.reading_pid and metrics["main_rss"]["value"] is not None:
        diagnostics = read_footprint(args.reading_pid)
        if diagnostics:
            result["diagnostics"] = diagnostics
    print(json.dumps(result, indent=2))
    statuses = {metric["status"] for metric in metrics.values()}
    if "fail" in statuses:
        return 1
    return 2 if error or "unmeasured" in statuses else 0


if __name__ == "__main__":
    sys.exit(main())
