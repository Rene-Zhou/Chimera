"""验收本次桌面 stdout 或移动调试包 reader-network.txt。独立核对两轮原始计数。"""
import re
import sys

# Windows CI 重定向标准流时可能使用 cp1252，所有诊断和摘要均使用 ASCII。
platform = sys.argv[1]
if platform not in ("desktop", "ios", "android"):
    sys.exit("Usage: check-network.py desktop|ios|android < report")
lines = [line.strip() for line in sys.stdin if line.startswith(("CHIMERA_NETWORK", "ai="))]
if len(lines) != 3 or lines[0] != "CHIMERA_NETWORK PASS":
    sys.exit("Expected one PASS header and two loopback rounds")
for line, enabled in zip(lines[1:], ("false", "true")):
    match = re.fullmatch(
        rf"ai={enabled} verified=true control=1/1 tcp=0 udp=0 checks=([a-z,]+)", line)
    if not match:
        sys.exit("Unexpected AI state, positive control or packet count")
    checks = match[1].split(",")
    if (len(checks) != 11 or set(checks) - {"closed", "denied", "silent"}
            or checks[0] != "closed" or checks[4] != "closed"
            or checks[5] not in {"denied", "silent"}
            or (platform == "desktop" and checks[6] != "closed")
            or (platform == "android" and checks[7] != "closed")):
        sys.exit("Unexpected page or subframe check result")
    print(line)
print(f"{platform} loopback passed 2/2")
