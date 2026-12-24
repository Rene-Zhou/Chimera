"""生成 CI 替身的合并清单，并对真实检查器逐项注入错误。"""
import pathlib
import runpy
import sys
import xml.etree.ElementTree as ET

check = runpy.run_path("tools/mobile-android/reader/check-manifest.py")["check"]


def manifest(package, network, formal=False):
    permissions = """
        <uses-permission a:name="android.permission.INTERNET"/>
        <uses-permission a:name="android.permission.ACCESS_LOCAL_NETWORK"/>""" if network else ""
    view = """
        <intent-filter>
          <action a:name="android.intent.action.VIEW"/>
          <category a:name="android.intent.category.DEFAULT"/>
          <data a:scheme="content" a:mimeType="application/vnd.ms-htmlhelp"/>
        </intent-filter>""" if formal else ""
    return f"""<manifest xmlns:a="http://schemas.android.com/apk/res/android" package="{package}">
      <permission a:name="{package}.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION" a:protectionLevel="signature"/>
      <uses-permission a:name="{package}.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION"/>{permissions}
      <application a:allowBackup="false" a:usesCleartextTraffic="false" a:debuggable="{str(not formal).lower()}">
        <activity a:name="io.github.rene.chimera.debug.MainActivity" a:exported="true">
          <intent-filter>
            <action a:name="android.intent.action.MAIN"/>
            <category a:name="android.intent.category.LAUNCHER"/>
          </intent-filter>{view}
        </activity>
      </application></manifest>"""


base = "io.github.rene.chimera.debug"
debug = manifest(base, True)
release = manifest("io.github.rene.chimera", True, True)
for variant, xml in (("Debug", debug), ("Release", release)):
    path = pathlib.Path(sys.argv[1]) / f"arm64{variant}/processArm64{variant}MainManifest/AndroidManifest.xml"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(xml)

cases = [
    ("ordinary", debug, True), ("network", debug, True), ("distribution", release, True),
    ("ordinary", debug.replace('allowBackup="false"', 'allowBackup="true"'), False),
    ("ordinary", debug.replace('a:usesCleartextTraffic="false"', ''), False),
    ("ordinary", debug.replace('a:allowBackup', 'a:networkSecurityConfig="x" a:allowBackup'), False),
    ("ordinary", debug.replace('signature', 'normal'), False),
    ("ordinary", debug.replace('MAIN', 'VIEW'), False),
    ("ordinary", debug.replace("INTERNET", "ACCESS_NETWORK_STATE"), False),
    ("ordinary", debug.replace('<application', '<uses-permission-sdk-23 a:name="x"/><application'), False),
    ("ordinary", manifest(base, False), False),
    ("distribution", release.replace('scheme="content"', 'scheme="file"'), False),
    ("distribution", release.replace("application/vnd.ms-htmlhelp", "*/*"), False),
    ("distribution", release.replace("VIEW", "SEND"), False),
    ("distribution", release.replace('debuggable="false"', 'debuggable="true"'), False),
]
for mode, suffix in (("reader", ".reader"), ("runtime", ".readerport"), ("chm", ".readerchm")):
    cases.extend((mode, manifest(base + suffix, net), not net) for net in [False, True])
for i, (mode, xml, expected) in enumerate(cases):
    try:
        check(mode, ET.fromstring(xml))
    except (SystemExit, ValueError):
        if expected:
            raise
    else:
        if not expected:
            sys.exit(f"清单负例 {i} 未被拒绝")
print(f"清单检查通过 {len(cases)} 项")
