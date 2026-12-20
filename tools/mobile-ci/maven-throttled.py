"""仅当 Gradle 唯一失败段的每条原因链都以 Maven Central 限流结束时返回成功。"""

import re
import sys

STATUS = "Received status code 429 from server: Too Many Requests"
GET = r"Could not GET 'https://repo\.maven\.apache\.org/maven2/[^'\s]+'\."
DISABLED = "Repository Gradle Central Plugin Repository is disabled due to earlier error below:"
ANSI_COLOR = re.compile(r"\x1b\[[0-9;]*m")
# 编译器和 JUnit 的诊断常常早于 Gradle 摘要。不能把通用的 BUILD FAILED
# 或依赖下载本身导致的 “> Task :… FAILED” 当作额外的失败。
OTHER_FAILURE = re.compile(
    r"^\s*(?:e: |error(?:\[[A-Z]\d+\])?: |(?!> Task ).+ > .+ FAILED\s*$)"
    r"|:\d+(?::\d+)?: (?:fatal )?error:|\bUnresolved reference\b|\bCompilation error\b"
    r"|\b(?:AssertionError|AssertionFailedError)\b|\b[1-9][0-9]* (?:tests? )?failed\b",
    re.IGNORECASE,
)


def throttled(lines):
    """按 Gradle 每层三个空格的缩进检查原因树，拒绝不完整或混合的失败。"""
    headings = ("A problem occurred configuring project '", "Execution failed for task '")
    if not lines or not lines[0].startswith(headings):
        return False

    parents = []
    complete = False
    causes = iter(lines[1:])
    for line in causes:
        if re.fullmatch(r"> There (?:is|are) \d+ more failures? with identical causes?\.", line):
            return complete and not any(causes)
        if line == "     Required by:" or line.startswith("         buildscript of project '"):
            continue
        match = re.fullmatch(r"((?:   )*)> (.+)", line)
        if not match:
            return False
        indent, cause = match.groups()
        depth = len(indent) // 3
        # 回到兄弟节点前，上一条分支必须已确认限流。
        if depth > len(parents) or (depth < len(parents) and not complete):
            return False
        del parents[depth:]
        parent = parents[-1] if parents else "root"
        complete = False

        if parent in ("root", "resolve", "disabled") and cause.startswith("Could not resolve "):
            parents.append("resolve")
        elif parent == "resolve" and cause == DISABLED:
            parents.append("disabled")
        elif parent == "resolve" and cause.startswith("Could not download "):
            parents.append("download")
        elif parent == "resolve" and cause.startswith("Failed to transform "):
            artifact = re.fullmatch(r"Failed to transform (.+) to match attributes \{.+\}\.", cause)
            if not artifact or next(causes, "") != indent + "   > Could not download " + artifact[1]:
                return False
            parents.extend(("transform", "download"))
        elif parent in ("resolve", "download") and re.fullmatch(r"Could not get resource '[^'\s]+'\.", cause):
            # 请求和状态必须紧邻，不能从另一仓库、兄弟节点或另一段借用 429。
            request = next(causes, "")
            if re.fullmatch(indent + "   > " + GET, request):
                complete = next(causes, "") == indent + "      > " + STATUS
            else:
                complete = bool(re.fullmatch(indent + "   > " + GET + " " + STATUS, request))
            if not complete:
                return False
        else:
            return False
    return complete


if __name__ == "__main__":
    # 构建日志可能很长，只保留失败段，并检查后面是否还有其他失败。
    body = []
    active = seen = False
    for raw in sys.stdin:
        line = ANSI_COLOR.sub("", raw.rstrip("\r\n"))
        if OTHER_FAILURE.search(line):
            sys.exit(1)
        if line == "* What went wrong:":
            if seen:
                sys.exit(1)
            active = seen = True
        elif line == "* Try:":
            active = False
        elif active:
            body.append(line)
    while body and not body[-1]:
        body.pop()
    sys.exit(0 if not active and throttled(body) else 1)
