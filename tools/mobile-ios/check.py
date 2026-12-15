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

APPLE = Path(__file__).resolve().parents[2] / "app/src-tauri/gen/apple"
DEBUG = "io.github.rene.chimera.debug"
RELEASE = "io.github.rene.chimera"
INFO = APPLE / "chimera-app_iOS/Info.plist"
ASSOCIATIONS = {"CFBundleDocumentTypes", "UTImportedTypeDeclarations", "UTExportedTypeDeclarations"}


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
    def test_generated_script(self):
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
        self.assertTrue(ASSOCIATIONS.isdisjoint(read(INFO)))
        self.assertTrue(allowed("debug", DEBUG, INFO))
        self.assertTrue(allowed("release", DEBUG, INFO))

    def test_distribution_only(self):
        config = json.loads((APPLE / "distribution.json").read_text())
        self.assertEqual(config["identifier"], RELEASE)
        # 单独生成分发工程，避免改变正在使用的调试工程。
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        for name in ("project.yml", "distribution.yml", "Distribution.plist", "generate.sh",
                     "LaunchScreen.storyboard"):
            shutil.copy(APPLE / name, root)
        for name in ("Sources", "Assets.xcassets", "assets"):
            (root / name).mkdir()
        subprocess.run(["sh", root / "generate.sh", "--distribution"], check=True, capture_output=True)
        project = (root / "chimera-app.xcodeproj/project.pbxproj").read_text()
        self.assertIn(f"PRODUCT_BUNDLE_IDENTIFIER = {DEBUG};", project)
        self.assertIn(f"PRODUCT_BUNDLE_IDENTIFIER = {RELEASE};", project)
        self.assertIn("chimera-app_iOS/DistributionInfo.plist", project)
        self.assertTrue(ASSOCIATIONS.isdisjoint(read(root / "chimera-app_iOS/Info.plist")))
        path = root / "chimera-app_iOS/DistributionInfo.plist"
        info = read(path)
        document, = info["CFBundleDocumentTypes"]
        declaration, = info["UTImportedTypeDeclarations"]
        self.assertEqual(document["LSItemContentTypes"], [declaration["UTTypeIdentifier"]])
        self.assertEqual(declaration["UTTypeTagSpecification"]["public.filename-extension"], ["chm"])
        self.assertTrue(allowed("release", RELEASE, path))
        self.assertFalse(allowed("release", RELEASE, INFO))
        self.assertFalse(allowed("debug", RELEASE, path))
        self.assertFalse(allowed("debug", DEBUG, path))
        self.assertFalse(allowed("release", DEBUG, path))

    def test_unsigned_debug_archives(self):
        for archive, platform in zip(archives, ("iPhoneSimulator", "iPhoneOS")):
            with self.subTest(platform=platform):
                app = archive / "Products/Applications/Chimera.app"
                info = read(app / "Info.plist")
                self.assertEqual(info["CFBundleIdentifier"], DEBUG)
                self.assertTrue(ASSOCIATIONS.isdisjoint(info))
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
