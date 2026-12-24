"""检查本次 Gradle 或 Playwright 的 JUnit 报告，防止空跑或整组跳过。"""

import sys
from xml.etree import ElementTree

mode, *paths = sys.argv[1:]
if mode not in ("reader", "jvm"):
    sys.exit("用法：check-tests.py reader|jvm 报告.xml ...")

counts = {"chromium": 0, "webkit": 0} if mode == "reader" else {"JVM": 0}
required = {
    group: {"真实 bridge 正向导航"} if mode == "reader"
    else {"AndroidBookFilesTest", "AndroidFileHostTest", "ReaderLayerTest", "ReaderMemoryTest"}
    for group in counts
}
for path in paths:
    for suite in ElementTree.parse(path).iter("testsuite"):
        # Playwright 在 hostname 中记录项目名，Gradle 每个测试类一份报告。
        group = suite.attrib["hostname"] if mode == "reader" else "JVM"
        for case in suite.findall("testcase"):
            if case.find("failure") is not None or case.find("error") is not None:
                sys.exit(f"{group} 测试失败，见 {path}")
            if case.find("skipped") is None:
                counts[group] += 1
                if mode == "reader":
                    required[group].discard(case.attrib["name"].split("：", 1)[0])
                else:
                    required[group].discard(suite.attrib["name"].rsplit(".", 1)[-1])

for group, passed in counts.items():
    print(f"{group} 通过 {passed} 项")
    if not passed:
        sys.exit(f"{group} 没有实际通过的测试")
    if required[group]:
        sys.exit(f"{group} 缺少通过记录：{', '.join(sorted(required[group]))}")
