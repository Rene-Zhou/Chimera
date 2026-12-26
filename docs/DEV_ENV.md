# 开发环境说明(DEV_ENV)

> 本文件分两部分:**v2(Rust + Tauri)** 在前,**v1(Swift,维护中)** 在后。

## v2 工具链(Rust + Tauri v2)

| 工具 | 用途 | 现状(2026-12-19) |
|---|---|---|
| rustup / rustc / cargo 1.98.1 | Rust workspace（含 iOS/Android 目标） | ✅ 已安装 |
| Node 26 + pnpm 11 | 前端 `app/ui`、bridge | ✅ 已安装 |
| Tauri CLI 2.13.0 | 桌面与移动端构建 | 通过 `pnpm dlx @tauri-apps/cli@2.13.0` 调用 |
| fpc(含 `chmcmd`、`chmls`) | 编译和检查 A 层样本 | ✅ 已安装(Homebrew) |
| `7zz` | 解包 CHM(排查问题、构建金标时查看内容) | ✅ 已安装 |
| HTML Help Workshop `hhc.exe` | 另一种样本编译器 | 仅在 CI Windows runner 上使用 |
| 完整 Xcode 27.3（27C47）+ XcodeGen | iOS/iPadOS 构建与模拟器验证 | ✅ 已安装，构建前 `source ~/.local/share/chimera/dev-env/ios.sh` |
| OpenJDK 21、Android SDK 37 / NDK 28.2 | Android 构建与 AVD 验证 | ✅ 已安装，构建前 `source ~/.local/share/chimera/dev-env/android.sh` |
| cargo-fuzz(nightly) | 解析器模糊测试 | 按需安装 |

在仓库根目录安装依赖、验收并运行桌面调试版。真实 WebView 冒烟步骤见[桌面外壳说明](../app/src-tauri/README.md)。

```bash
pnpm install --frozen-lockfile
pnpm --filter @chimera/bridge build   # 新 worktree 跑 Rust 测试前须先生成 bridge.js
pnpm --filter @chimera/bridge exec playwright install chromium webkit
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace            # 基准书测试按文件存在门控
pnpm lint
pnpm typecheck
pnpm test                         # bridge 和 UI 的 Vitest 与 Playwright
pnpm build                        # 生成 bridge 和 UI 资源
cargo run -p chimera-app
```

在 macOS 上交付可反复升级的调试包时，从仓库根目录运行 `pnpm build:macos:debug`。问答验收使用生成的 [Chimera.app](RELEASE_V2.md#macos-本机打包和启动)。直接运行 `cargo run` 或 `cargo tauri dev` 仍适合日常开发，临时签名会随编译结果变化，不能据此验证钥匙串授权能否跨版本沿用。

环境变量:

- `CHIMERA_BENCHMARK_CHM`:基准书路径(默认 `fixtures/corpus-c/DND.26.09.13.chm`;注意 v1 的 Swift 测试仍然读取 `~/Downloads/DND.26.09.13.chm`)
- `CHIMERA_CORPUS_B`:B 层下载缓存目录;`CHIMERA_CORPUS_C`:C 层私有书目录(默认 `fixtures/corpus-c/`,已 gitignore;**在 worktree 中必须用绝对路径指向主仓库的这个目录**,见 [CHM_COMPAT](CHM_COMPAT.md) §1.4)
- `CHIMERA_STATE_DIR`:隔离状态目录(沿用 v1 语义,冒烟/测试用)

### 移动端快速构建与自测

```bash
# iOS（模拟器与真机未签名归档 + 校验）
source ~/.local/share/chimera/dev-env/ios.sh
tools/mobile-ios/prepare.sh
(cd app/src-tauri && pnpm dlx @tauri-apps/cli@2.13.0 ios build --ci --debug --no-sign --archive-only --target aarch64-sim)

# Android（ARM64 调试 APK + JVM 单测）
source ~/.local/share/chimera/dev-env/android.sh
(cd app && WRY_ANDROID_LIBRARY=chimera_app_lib pnpm dlx @tauri-apps/cli@2.13.0 android build --debug --target aarch64 --apk)
(cd app/src-tauri/gen/android && ./gradlew --no-watch-fs :app:testArm64DebugUnitTest)
```

详细步骤见 [iOS 工程说明](../tools/mobile-ios/README.md) 与 [Android 工程说明](../tools/mobile-android/README.md)。

> ⚠️ 下文 v1 的「LaunchServices 卫生」规则同样适用于 v2:调试包必须使用 `io.github.rene.chimera.debug` 之类的独立 bundle id,且不声明 `.chm` 文档类型;只有正式发布包才使用 `io.github.rene.chimera`。

---

# v1(Swift)开发环境

## 机器现状

- macOS(Apple Silicon),**仅安装 Command Line Tools(CLT)**,无完整 Xcode
- CLT 内置 Swift 6.4 + SDK MacOSX27.0,SPM 可用
- 验收基准文件:`~/Downloads/DND.26.09.13.chm`(36.7MB,zh-CN/GBK)

## 测试框架:swift-testing(不是 XCTest)

CLT **不含 XCTest 模块**(XCTest 仅随完整 Xcode 分发),但**自带 swift-testing 运行时**:

- `Testing.framework` 位于 `/Library/Developer/CommandLineTools/Library/Developer/Frameworks/`
- 宏插件位于 `usr/lib/swift/host/plugins/testing/`(SPM 默认不注册该搜索路径)

因此运行测试必须注入插件路径(**`swift test` 不支持 `-Xfrontend` 透传,须用 `-Xswiftc`**):

```bash
./scripts/test.sh          # 等价于:
swift test -Xswiftc -plugin-path \
  -Xswiftc /Library/Developer/CommandLineTools/usr/lib/swift/host/plugins/testing
```

测试用例写法:`import Testing` + `@Test` + `#expect`(apple 新一代测试框架,满足目标契约中的 TDD 要求)。

## 已验证可行/不可行

| 事项 | 结论 |
|---|---|
| `swift build` / `swift run`(CLT 默认) | ✅ 可用 |
| `import Testing` 测试(CLT + 插件路径注入) | ✅ 可用,`./scripts/test.sh` |
| XCTest | ❌ CLT 无此模块,不使用 |
| `swift test -Xfrontend ...` | ❌ 不被识别(静默打印用法且退出码为 0,注意甄别假绿) |
| `TOOLCHAINS` 环境变量切换 swift.org 工具链 | ❌ 纯 CLT 下不生效(已试验并清理) |

## 注意事项

- 判断测试是否真正运行,输出必须包含 `Test run started` / `✔ ... passed`,不能只看退出码。
- 未来若安装完整 Xcode,可直接 `swift test`,无需上述旗标。

## 本地化(CLT 手工管线)

- 开发语言 = 简体中文(`defaultLocalization: "zh-Hans"`,Info.plist `CFBundleDevelopmentRegion=zh-Hans`),
  UI 字符串字面量本身即 localization key;翻译在 `Sources/ChimeraGUI/Resources/{en,zh-Hans}.lproj/`。
- SPM 将资源打进 `Chimera_ChimeraGUI.bundle`,但 SwiftUI `Text("key")`/`String(localized:)`
  **只查 main bundle**——裸二进制(.build/debug/ChimeraApp)main bundle 无资源,
  自动回退显示 key(即中文),冒烟/debug 不回归;.app 由 make-app.sh 把
  bundle 内 `.lproj` 平铺进 `Contents/Resources/`(嵌套 .bundle 不会被命中)。
- 三元/变量字符串(如 `Text(cond ? "a" : "b")`、`Text(stringVar)`)不走本地化,
  须拆成字面量分支或显式 `LocalizedStringKey(...)`。
- 打包后自检:`CHIMERA_L10N_PROBE=1 Chimera.app/Contents/MacOS/Chimera -AppleLanguages "(en)"`
  (注意必须数组语法,裸 `-AppleLanguages en` 无效)打印关键键的解析结果。

## LaunchServices 卫生(血泪教训)

- **任何调试/实验 .app 不得声明 `CFBundleDocumentTypes`/`UTImportedTypeDeclarations`,
  也不得复用正式 bundle id**(`io.github.rene.chimera`)。2026-09 曾因此翻车:
  一个 /tmp 下的二分实验包声明了 .chm 后被删除,残留注册记录把 .chm 扩展名
  劫持到幽灵 UTI,导致正式 app 在"打开方式"中消失(`urlsForApplications` 返回空)。
- 症状排查:`lsregister -dump | grep -B12 'identifier:.*io.github.rene.chimera'`
  看有多少个注册副本;`swift -e 'import UniformTypeIdentifiers; print(UTType(filenameExtension:"chm")!)'`
  看扩展名映射到哪个 UTI。
- 清理:能找到路径的用 `lsregister -u <path>`;文件已删的幽灵记录,在同路径重建
  一个不含文档类型声明的同名包,`lsregister -f` 覆盖后再 `-u`。
- 调试包正确做法:换 bundle id(如 `io.github.rene.chimera.debug`)且 Info.plist
  不带文档类型声明;冒烟脚本 `scripts/smoke.sh` 跑的是裸二进制,本来就不注册。
