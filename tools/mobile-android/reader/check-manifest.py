"""检查 APK 解码清单或 Gradle 最终合并清单。任何新权限或 VIEW 入口都须复审。"""
import sys
import xml.etree.ElementTree as ET

ANDROID = "{http://schemas.android.com/apk/res/android}"
NAME = ANDROID + "name"
BASE = "io.github.rene.chimera.debug"
IDS = {"reader": BASE + ".reader", "chm": BASE + ".readerchm", "runtime": BASE + ".readerport",
       "ordinary": BASE, "network": BASE, "distribution": "io.github.rene.chimera"}


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def check(mode, root):
    package = IDS[mode]
    require(root.get("package") == package, "包名与验收变体不符")
    signature = package + ".DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION"
    permissions = [signature]
    if mode in {"ordinary", "network", "distribution"}:
        permissions += ["android.permission.INTERNET", "android.permission.ACCESS_LOCAL_NETWORK"]
    uses = [node for node in root.iter() if node.tag.startswith("uses-permission")]
    require(all(p.tag == "uses-permission" and set(p.attrib) == {NAME} for p in uses)
            and sorted(p.get(NAME) for p in uses) == sorted(permissions), "权限与白名单不符")
    declared, = root.findall("permission")
    require(declared.get(NAME) == signature and
            declared.get(ANDROID + "protectionLevel") in ("signature", "0x2"), "自定义权限必须为签名级")
    app, = root.findall("application")
    for attr in ("allowBackup", "usesCleartextTraffic"):
        require(app.get(ANDROID + attr) == "false", f"{attr} 必须显式关闭")
    require(ANDROID + "networkSecurityConfig" not in app.attrib, "禁止覆盖明文网络策略")
    formal = mode == "distribution"
    require(app.get(ANDROID + "debuggable", "false") == ("false" if formal else "true"), "调试标志不符")
    main, = [a for a in app.findall("activity") if a.get(NAME) == BASE + ".MainActivity"]
    require(main.get(ANDROID + "exported") == "true", "缺少主入口")
    actions = list(root.iter("action"))
    view = [a for a in actions if a.get(NAME) == "android.intent.action.VIEW"]
    require(len(view) == int(formal), "VIEW 入口数量不符")
    if formal:
        intent, = [f for f in main.findall("intent-filter") if view[0] in list(f)]
        require(sorted(n.tag for n in intent) == ["action", "category", "data"] and
                intent.find("category").get(NAME) == "android.intent.category.DEFAULT" and
                intent.find("data").attrib == {ANDROID + "scheme": "content",
                                               ANDROID + "mimeType": "application/vnd.ms-htmlhelp"},
                "分发包 VIEW 必须仅接受 content CHM")
    print(f"{mode} 清单通过，权限 {len(uses)}，VIEW {len(view)}，禁止备份和明文")


if __name__ == "__main__":
    check(sys.argv[1], ET.parse(sys.argv[2] if len(sys.argv) > 2 else sys.stdin).getroot())
