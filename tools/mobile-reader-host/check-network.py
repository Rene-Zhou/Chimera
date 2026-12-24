"""验收本次桌面 stdout 或移动调试包 reader-network.txt。独立核对两轮原始计数。"""
import re
import sys

platform = sys.argv[1]
if platform not in ("desktop", "ios", "android"):
    sys.exit("用法：check-network.py desktop|ios|android < 本次回环报告")
lines = [line.strip() for line in sys.stdin if line.startswith(("CHIMERA_NETWORK", "ai="))]
if len(lines) != 3 or lines[0] != "CHIMERA_NETWORK PASS":
    sys.exit("回环探针失败或未完成，须有唯一的成功报告和两轮计量")
for line, enabled in zip(lines[1:], ("false", "true")):
    match = re.fullmatch(
        rf"ai={enabled} verified=true control=1/1 tcp=0 udp=0 checks=([a-z,]+)", line)
    if not match:
        sys.exit("问答状态、阳性对照或收包计数不符")
    checks = match[1].split(",")
    if (len(checks) != 11 or set(checks) - {"closed", "denied", "silent"}
            or checks[0] != "closed" or checks[4] != "closed"
            or checks[5] not in {"denied", "silent"}
            or (platform == "desktop" and checks[6] != "closed")
            or (platform == "android" and checks[7] != "closed")):
        sys.exit("正文或子框架回执异常")
    print(line)
print(f"{platform} 回环通过 2/2")
