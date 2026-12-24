# v2 移动构建检查

[CI 工作流](../../.github/workflows/ci-v2.yml)沿用原有触发条件。移动构建矩阵的两项各用一台 GitHub 托管 runner，各自串行执行。脚本从仓库根目录运行，依赖 Actions 环境。它们会准备工具链，勿在日常开发机上直接执行。手工构建请按 [Android](../mobile-android/README.md) 和 [iOS](../mobile-ios/README.md) 说明操作。

两端沿用仓库的 Rust 工具链、Node 24、根目录指定的 pnpm 和冻结的依赖锁。外层与原生工程内层都调用 Tauri CLI 2.13.0。CLI 的构建钩子生成 bridge 和正式 UI 资源，保留调试标识。先验收普通调试包，再编译完整的回环验收包。移动 CI 不启动设备、开发服务器，不上传产物或使用发布凭据。设备上的两轮流量计量和验收命令见[移动阅读宿主](../mobile-reader-host/README.md)。

[标准 runner 资源](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)有限。Cargo 限两个并发任务，关闭增量编译和开发配置的调试信息。各自复用当前任务的构建目录，不跨任务缓存原生工程、归档或测试报告。移动端只需仓库内容读权限。

## Android

[Ubuntu 24.04 镜像清单](https://github.com/actions/runner-images/blob/main/images/ubuntu/Ubuntu2404-Readme.md)列有 JDK 21、Android 命令行工具、SDK 36、37.0 和 Build Tools 36.0.0、37.0.0。应用编译目标为 37，构建依赖还用到 36。保留两版，API 37 的包名是 `platforms;android-37.0`。

- [android.sh](android.sh) 选用预装 JDK 21 和 `apkanalyzer`，补装 Rust 的 `aarch64-linux-android`。镜像默认 NDK 与工程要求不同，固定选择 28.2.13676358。
- 仅在组件缺失时调用 [sdkmanager](https://developer.android.com/tools/sdkmanager) 安装指定包，关闭标准输入并复核文件。若镜像缺少已接受的许可或 SDK 目录不可写，任务失败。先向编排者报告缺失项，不自动接受许可或提权。
- 用 Gradle Wrapper 9.9.2 和 AGP 9.5.2 构建 ARM64 APK。检查 UI、bridge、[普通包清单、DEX 与资源](../mobile-android/reader/check-apk.sh)和 ARM64 库。随后执行 `:app:testArm64DebugUnitTest`，从本次 Gradle XML 中统计通过数。同时检查普通调试清单和显式分发清单，后者只允许主活动通过 content 接收 CHM。另用同一套 APK 检查器验证 network 变体。权限及 JNI 检查与真实回环验收分开计数。

Android 任务用 `actions/cache` 跨运行复用 `~/.gradle/caches/modules-2/` 下的公共依赖文件和解析元数据。缓存按 runner 系统、架构和 Gradle Wrapper 配置隔离。Gradle 脚本、工程属性或 `Cargo.lock` 变化时，可回退到同一前缀的缓存，缺少的依赖仍从原仓库下载。首次冷启动或缺少目标 JAR 时仍可能因限流失败。仅任务成功后保存新缓存，每次都重新构建并校验 APK 和 JVM 测试。

Tauri 构建时的 [Kotlin 插件 BOM](fixtures/build.txt) 和 JVM 测试时的 [Robolectric JAR](fixtures/test.txt) 都曾遇到 Maven Central 限流。两份样本分别取自 [构建日志](https://github.com/Rene-Zhou/Chimera/actions/runs/49456005745/job/152241062930)和[单测日志](https://github.com/Rene-Zhou/Chimera/actions/runs/49459596345/job/152253069249)，仅保留去掉时间戳的 Gradle 失败段。

[限流判定](maven-throttled.py)按缩进解析唯一的 `* What went wrong:` 到 `* Try:` 原因树。每条依赖解析分支都须以对 `https://repo.maven.apache.org/maven2/` 的 GET 和 `429 ... Too Many Requests` 结束。状态码须在同一行或紧邻的下一级。插件仓库禁用提示须能追溯到下载错误，转换失败须对应同一依赖的下载失败。混有其他错误或原因不明时直接失败。

判定时还会逐行检查整次命令的输出。即使编译诊断、断言异常或非零测试失败数出现在 Gradle 摘要之外，也保留原失败码并停止重试。

每条命令最多重试两次，分别等待 30 秒、60 秒，沿用当前任务的缓存。测试阶段限流只重跑测试命令。每次输出都保留在 CI 日志中，只按当次输出判断，最终失败时返回最后一次命令的退出码。

前端任务运行 `bash tools/mobile-ci/test-android.sh` 离线重放两份日志。也可在仓库根目录运行同一命令。脚本在临时目录用替身模拟构建、测试和等待，检查调用顺序、退出码及原有 JUnit 校验，无需 Android SDK。

## iOS

[macOS 26 ARM64 镜像](https://github.com/actions/runner-images/blob/main/images/macos/macos-26-arm64-Readme.md)预装 Xcode，任务通过 `DEVELOPER_DIR` 选择 26.6。 [ios.sh](ios.sh) 在临时目录下载 [XcodeGen 2.49.1](https://github.com/yonaskolb/XcodeGen/releases/expanded_assets/2.49.1) 并校验 SHA-256，安装 Rust 的 `aarch64-apple-ios-sim` 和 `aarch64-apple-ios` 目标。

[生成工程](../mobile-ios/prepare.sh)后先归档模拟器，再归档真机。两个目标共用静态库路径和归档名，每份产物先移出并核对 ARM64，再继续构建。最后用 [check.py](../mobile-ios/check.py) 同时检查两份归档的平台、调试标识、未签名状态和文档声明等，并要求归档用例实际通过。未签名归档只验证编译、链接和包结构。

## 前端与工具测试

前端任务用 bridge 锁定的 TypeScript 严格检查桌面和移动阅读器的 IPC 契约，再用 Node 运行两组契约测试。冒烟外壳的 Node 测试仍由 Ubuntu 上的 `app-smoke` 执行。

前端任务复用原有 Chromium、WebKit 和 `pnpm test` 生成的 bridge，按[移动阅读器说明](../../app/mobile-reader/README.md)独立运行 lint、类型检查和无服务端口的 Playwright 测试。[报告检查](check-tests.py)要求两个浏览器都通过真实 bridge 正向导航用例，JVM 的文件服务、宿主和阅读布局三个测试类都要有通过记录。跳过项不计入。前端任务还执行[移动性能工具](../mobile-perf/README.md)的 Python 单测并核对非零计数。测试使用合成输入，不采集设备性能。

首次阶段推送或 PR 时，核对两个移动任务的工具版本、APK 检查、JVM 通过数和两份未签名归档的检查结果，并在前端日志核对两种浏览器和 Python 的执行计数。
