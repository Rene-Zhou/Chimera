"""在 prepare.sh 后检查真实生成的 Xcode 工程和指定的未签名调试归档。"""

import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
APPLE = ROOT / "app/src-tauri/gen/apple"
WWW = ROOT / "app/mobile-reader/www"
RESOURCES = ("index.ios.html", "reader.js", "reader.css")
DEBUG = "io.github.rene.chimera.debug"
RELEASE = "io.github.rene.chimera"
INFO = APPLE / "chimera-app_iOS/Info.plist"
DEBUG_FORBIDDEN = {"CFBundleDocumentTypes", "UTImportedTypeDeclarations",
                   "UTExportedTypeDeclarations", "UIFileSharingEnabled"}


def read(path):
    return plistlib.loads(path.read_bytes())


def allowed(configuration, bundle, plist):
    result = subprocess.run(
        ["sh", APPLE / "check-bundle.sh"],
        env=dict(os.environ, CONFIGURATION=configuration, PRODUCT_BUNDLE_IDENTIFIER=bundle,
                 INFOPLIST_FILE=str(plist)),
        capture_output=True,
    )
    return result.returncode == 0


class Project(unittest.TestCase):
    def assert_reader_target(self, root, distribution=False):
        path = root / "chimera-app.xcodeproj/project.pbxproj"
        project = path.read_text()
        for name in ("ReaderPort", "ReaderPlacement", "ReaderStream", "ReadingFlow",
                     "ReaderAdapter", "OfflineScheme", "Wire", "ReaderLayout"):
            self.assertIn(f"{name}.swift in Sources", project)
        for name in RESOURCES:
            self.assertIn(f"{name} in Resources", project)
        # 逐配置检查目标设置，避免只验证两个标识都出现却未发现 debug/release 对调。
        objects = json.loads(subprocess.check_output(
            ["plutil", "-convert", "json", "-o", "-", path]))["objects"]
        target, = (obj for obj in objects.values() if obj["isa"] == "PBXNativeTarget")
        configs = objects[target["buildConfigurationList"]]["buildConfigurations"]
        settings = {objects[key]["name"]: objects[key]["buildSettings"] for key in configs}
        self.assertEqual(set(settings), {"debug", "release"})
        for name, build in settings.items():
            formal = distribution and name == "release"
            self.assertEqual(build["PRODUCT_BUNDLE_IDENTIFIER"], RELEASE if formal else DEBUG)
            plist = "DistributionInfo.plist" if formal else "Info.plist"
            self.assertEqual(build["INFOPLIST_FILE"], f"chimera-app_iOS/{plist}")
            self.assertEqual(build["TARGETED_DEVICE_FAMILY"], "1,2")
            self.assertEqual(set(build["SUPPORTED_PLATFORMS"].split()), {"iphoneos", "iphonesimulator"})
            self.assertEqual(build["SWIFT_VERSION"], "6.0")
            self.assertEqual(build["SWIFT_OBJC_BRIDGING_HEADER"], "$(PROJECT_DIR)/../../ios/ReaderPort/ReaderPort.h")

    def test_generated_script(self):
        self.assert_reader_target(APPLE)
        project = (APPLE / "chimera-app.xcodeproj/project.pbxproj").read_text()
        for content in (project, (APPLE / "project.yml").read_text()):
            self.assertIn("pnpm dlx @tauri-apps/cli@2.13.0 ios xcode-script", content)
            self.assertIn("check-bundle.sh", content)
            self.assertNotIn("/Users/", content)
            self.assertNotIn("DEVELOPMENT_TEAM", content)
            self.assertNotIn("libapp.a in Resources", content)

    def test_default_has_no_associations(self):
        config = json.loads((APPLE.parents[1] / "tauri.ios.conf.json").read_text())
        self.assertEqual(config["bundle"]["iOS"]["minimumSystemVersion"], "17.0")
        self.assertEqual(config["identifier"], DEBUG)
        self.assertEqual(config["bundle"]["fileAssociations"], [])
        self.assertTrue(DEBUG_FORBIDDEN.isdisjoint(read(INFO)))
        self.assertTrue(allowed("debug", DEBUG, INFO))
        self.assertTrue(allowed("release", DEBUG, INFO))
        self.assertFalse(allowed("debug", DEBUG + ".unknown", INFO))
        self.assertFalse(allowed("unknown", DEBUG, INFO))
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "Info.plist"
            for key in DEBUG_FORBIDDEN:
                with self.subTest(key=key):
                    value = False if key == "UIFileSharingEnabled" else []
                    path.write_bytes(plistlib.dumps({**read(INFO), key: value}))
                    self.assertFalse(allowed("debug", DEBUG, path))
                    self.assertFalse(allowed("release", DEBUG, path))

    def test_distribution_only(self):
        config = json.loads((APPLE / "distribution.json").read_text())
        self.assertEqual(config["identifier"], RELEASE)
        # 单独生成分发工程，避免改变正在使用的调试工程。
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        mirror = Path(temporary.name)
        root = mirror / APPLE.relative_to(ROOT)
        root.mkdir(parents=True)
        for relative in ("app/src-tauri/ios", "app/mobile-reader/www",
                         "tools/mobile-ios/reader/Adapter", "tools/mobile-ios/composition/Layout"):
            shutil.copytree(ROOT / relative, mirror / relative)
        for name in ("project.yml", "distribution.yml", "Distribution.plist", "generate.sh",
                     "LaunchScreen.storyboard"):
            shutil.copy(APPLE / name, root)
        for name in ("Sources", "Assets.xcassets", "assets"):
            (root / name).mkdir()
        subprocess.run(["sh", root / "generate.sh", "--distribution"], check=True, capture_output=True)
        self.assert_reader_target(root, distribution=True)
        debug = root / "chimera-app_iOS/Info.plist"
        self.assertTrue(DEBUG_FORBIDDEN.isdisjoint(read(debug)))
        self.assertTrue(allowed("debug", DEBUG, debug))
        path = root / "chimera-app_iOS/DistributionInfo.plist"
        info = read(path)
        document, = info["CFBundleDocumentTypes"]
        declaration, = info["UTImportedTypeDeclarations"]
        self.assertEqual(document["CFBundleTypeRole"], "Viewer")
        self.assertIs(info["LSSupportsOpeningDocumentsInPlace"], False)
        self.assertEqual(document["LSItemContentTypes"], [declaration["UTTypeIdentifier"]])
        self.assertEqual(declaration["UTTypeTagSpecification"]["public.filename-extension"], ["chm"])
        self.assertTrue(allowed("release", RELEASE, path))
        self.assertFalse(allowed("release", RELEASE, INFO))
        self.assertFalse(allowed("debug", RELEASE, path))
        self.assertFalse(allowed("debug", DEBUG, path))
        self.assertFalse(allowed("release", DEBUG, path))
        for key in ("CFBundleDocumentTypes", "UTImportedTypeDeclarations", "LSSupportsOpeningDocumentsInPlace"):
            with self.subTest(missing=key):
                path.write_bytes(plistlib.dumps({k: v for k, v in info.items() if k != key}))
                self.assertFalse(allowed("release", RELEASE, path))
        for key, value in (
            ("CFBundleDocumentTypes", [{**document, "CFBundleTypeRole": "Editor"}]),
            ("CFBundleDocumentTypes", [{**document, "LSItemContentTypes": ["public.data"]}]),
            ("UTImportedTypeDeclarations", [{**declaration, "UTTypeIdentifier": "public.data"}]),
            ("LSSupportsOpeningDocumentsInPlace", True),
        ):
            with self.subTest(invalid=key):
                path.write_bytes(plistlib.dumps({**info, key: value}))
                self.assertFalse(allowed("release", RELEASE, path))

    def test_unsigned_debug_archives(self):
        for archive, platform in zip(archives, ("iPhoneSimulator", "iPhoneOS")):
            with self.subTest(platform=platform):
                app = archive / "Products/Applications/Chimera.app"
                info = read(app / "Info.plist")
                self.assertEqual(info["CFBundleIdentifier"], DEBUG)
                self.assertTrue(DEBUG_FORBIDDEN.isdisjoint(info))
                for name in RESOURCES:
                    self.assertEqual((app / name).read_bytes(), (WWW / name).read_bytes(), name)
                self.assertFalse(any(p.suffix.lower() == ".chm" for p in app.rglob("*")))
                self.assertEqual(info["MinimumOSVersion"], "17.0")
                self.assertEqual(info["UIDeviceFamily"], [1, 2])
                self.assertEqual(info["CFBundleSupportedPlatforms"], [platform])
                self.assertFalse(info["UIApplicationSceneManifest"]["UIApplicationSupportsMultipleScenes"])
                self.assertEqual(len(info["UISupportedInterfaceOrientations~ipad"]), 4)
                self.assertEqual(len(info["UISupportedInterfaceOrientations"]), 3)
                self.assertIn("CFBundleIcons~ipad", info)
                self.assertTrue((app / info["CFBundleExecutable"]).is_file())
                self.assertFalse((app / "_CodeSignature").exists())
                self.assertFalse((app / "embedded.mobileprovision").exists())
                self.assertFalse(list(app.rglob("*.a")))


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("用法：check.py 模拟器.xcarchive 真机.xcarchive")
    archives = list(map(Path, sys.argv[1:]))
    unittest.main(argv=sys.argv[:1], verbosity=2)
