# Android 独立阅读验收包

两个 debug 包共享[固定父页](../../../app/mobile-reader/README.md)、原生端口和布局。正文数据源由 Gradle 源集决定，运行时不能切换。两者都使用 Wry 主视图和独立、禁止联网的系统 WebView。移动端产品正文继续禁用。

| 构建选项 | 包名 | 正文来源 |
| --- | --- | --- |
| 默认 | `io.github.rene.chimera.debug` | 无验收入口、阅读资源或验收 JNI |
| `chimeraReaderSmoke=true` | `io.github.rene.chimera.debug.reader` | Kotlin 合成响应和构建的 bridge |
| `chimeraReaderChmSmoke=true` 与 Rust feature `mobile-reader-test-host` | `io.github.rene.chimera.debug.readerchm` | [Rust 测试宿主](../../mobile-reader-host/README.md)读取 A 层 CHM 并交付改写结果和内嵌 bridge |

## CHM 验收包（WP4.1o）

### 构建与验证

从仓库根目录执行。使用独立的状态和构建目录，先准备桥脚本。Tauri 间接调用 Gradle 时关闭文件监听。所有包的 APK 输出路径相同，切换模式前先验收或移出产物。

```sh
source ~/.local/share/chimera/dev-env/android.sh
export CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c
export CHIMERA_STATE_DIR="$PWD/target/chm-state" CHIMERA_CACHE_DIR="$PWD/target/chm-cache"
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=3
export GRADLE_USER_HOME="$PWD/target/gradle-home" GRADLE_OPTS="-Dorg.gradle.vfs.watch=false"
export WRY_ANDROID_LIBRARY=chimera_app_lib
pnpm install --frozen-lockfile
pnpm --filter @chimera/bridge build
(
  cd app
  ORG_GRADLE_PROJECT_chimeraReaderChmSmoke=true pnpm dlx @tauri-apps/cli@2.13.0 \
    android build --debug --target aarch64 --apk --features mobile-reader-test-host \
    --config '{"build":{"frontendDist":"../../tools/mobile-android/composition/shell"}}'
)
bash tools/mobile-android/reader/check-apk.sh chm
(
  cd app/src-tauri/gen/android
  ./gradlew --no-watch-fs -PchimeraReaderChmSmoke=true :app:testArm64DebugUnitTest
  grep -h '<testsuite ' app/build/test-results/testArm64DebugUnitTest/TEST-*.xml | cut -d' ' -f1-6
)
```

Gradle 选项只启用专用 debug 源集，拒绝 release 构建，与其他验收及分发开关互斥。Rust feature 单独控制测试宿主和 JNI 的编译。两项需配套使用。缺少 JNI 时宿主启动失败，不回退到合成响应。[检查脚本](check-apk.sh)使用 apkanalyzer、unzip、Python 3 检查清单、DEX、资源与实际 APK 的 ARM64 库，核对注册符号、CHM 字节及 bridge。合成包及普通包也要分别执行下文的检查。

### 私有接口与生命周期

- [ReaderSmoke](java/ReaderSmoke.kt) 在主视图就绪后分配视图编号。在同一后台线程结束上一个宿主并等待 Rust 工作线程退出，再打开新宿主。切书销毁旧视图，Activity 重建仅保留目标枚举和主题。重新核对 BookId，使用新前缀和新端口恢复固定引用，不保存 WebView 历史或内容 URL。
- [ChmNative](chm/ChmNative.kt) 仅把包内的 `reader-css.chm` 或 `anchors.chm` 原样复制到本应用 noBackupFilesDir 下的固定目录，设置只读并原子替换。[Rust](../../../app/src-tauri/src/protocol/mobile/android.rs) 从 Application 取得专用目录并检查包名，只将两个固定编号映射到 Fixture。TestHost 核对普通文件、长度、全部字节与 BookId。未接入文件选择、用户书库或任意文件路径。
- JNI 唯一导出符号用于注册实例方法。复用 Wry 的 jni，只有该导出名使用 unsafe 属性。JNIEnv、传入的局部引用只在本次调用有效，返回的字符串及字节数组由 JVM 持有。Rust 拥有 TestHost、Opened、Binding 和 Pending。原生用视图编号和不复用的请求号关联调用，WebView 拿不到句柄、文件路径或原生调用入口。
- `open` 和 `advance` 分别挂载和换页。正常换页先解析固定目标并复核 Rust 返回的 URL 与 doc。父页第一次 loading 不带 load。同一 doc 下只有紧接的 loading 能推进 load，调用 `iframe_reload`，撤销旧请求并清空回执。重新核对 ready 的路径和原始查询，再发 confirm，等待最新主题与 shown，不重放旧定位。缺失、null、空串、转义查询分开处理。
- [ChmResources](chm/ChmResources.kt) 通过 `submit` 发送方法、原始地址和可选 Range。只接受当前页、同一页去片段后的地址和固定资源。非 UI 线程 `claim` 等待头，超时取消并返回本地空 503。锁外限时等待通知，交付前持锁再核对加载对象。响应保留状态、所有头，分开设置 MIME 和字符集。正文只经 `read` 按需复制，每次至多 1 KiB，便于观察小样本的多次读取。空数组表示 EOF，中断抛出 IOException。HEAD、EOF、关闭、取消由 `finish` 释放一次。换页、重载或销毁同步撤销，后台 `shutdown` 卸载、关书并 join。

### 独立测试与设备观测

Robolectric API 35 的 [ReaderChannelTest](sharedTest/ReaderChannelTest.kt) 检查同一 doc 内 load 依次从 1 到 2、3，拒绝跳号、旧回执及错误绑定。[ChmResourcesTest](chmTest/ChmResourcesTest.kt) 用替身测试无预读、等待头时撤销、重载期间丢弃已复制的字节、超时、关闭和目标核对。CHM 构建共 39 项通过，含既有 31 项。Rust 的 feature 测试独立覆盖两种平台的 A 层 CHM 资源策略及重载撤销。

在专用 Chimera_API_37_ARM64、Android 17、WebView 145.0.7632.218 上，按下文 T3 设备步骤安装并打开 `io.github.rene.chimera.debug.readerchm`。本次记录如下。

| 操作 | 设备观测 |
| --- | --- |
| 打开 ReaderCss，切换主题 | Paint sample 高亮，蓝色背景及长图可见，WebView 实际拉取 HTML、CSS、PNG、bridge 共 26 段。主题从 1/1 到 2/2 |
| 点击 Range | 原生检查通过同一适配器请求图片的 7–789 字节，206，5 段共 783 字节，SHA-256 匹配。HEAD 206 头一致且无正文，倒序区间 416。该检查单独计数，由原生按钮发起 |
| 转义查询、空查询、重建 | doc 2 核对 `color=%23blue`，doc 3 核对空查询。新 Activity 先挂载默认页、再解析空查询目标，doc 2 重新显示，保留深色 |
| 换至 Anchors，点正文 Photo notes | 新绑定 doc 1，点击后 doc 2 显示长图后的章末引用高亮，链接计数 1，WebView 读取 22 段 |
| 取位卸载、重新加载、取消在途、重新加载 | 收到 captured。doc 4 在 Rust 登记 GET 后延后领取，卸载触发取消，原生拦截器返回空 403，读取 0 段。doc 5 恢复章末高亮 |
| 切回 ReaderCss，连续释放两次 | 新绑定 doc 1。释放计数保持 4，端口关闭 |

两本固定 CHM 没有自行重载脚本。同一 iframe 的 load 递增由独立测试覆盖。模拟器验证了宿主主动换页和 Activity 重建，未验证进程重启或任意位置恢复。

## 合成响应包（WP4.1k）

在专用 Android 17 / API 37 ARM64 模拟器、System WebView 145.0.7632.218 上，保持 `blockNetworkLoads=true` 和清单 `usesCleartextTraffic=false`，进程内的两个 HTTP 虚拟地址可以加载。固定父页接受了原生端口。正文从首屏之外滚到引用，显示高亮、独立样式表和图片，点击链接后能区分转义查询、空查询和无查询。

`chimeraReaderSmoke=true` 将合成响应编入 debug 包 `io.github.rene.chimera.debug.reader`。与 `chimeraSafSmoke`、`chimeraCompositionSmoke`、`chimeraDistribution` 任一同时开启均会拒绝配置。主视图仍由 Wry 创建，验收构建为它嵌入已有的[静态页](../composition/shell/index.html)。产品入口、主视图 client、应用命令、权限和移动正文开关没有改动。

### 实现范围

- [ReaderSmoke](java/ReaderSmoke.kt) 等待主视图就位，在同一父容器中复用 [ReaderLayer](../../../app/src-tauri/gen/android/app/src/test/java/io/github/rene/chimera/debug/composition/prototype/ReaderLayer.kt) 放置独立系统 WebView。布局和文档同时确认后才允许显示与触摸。
- [SampleResources](synthetic/SampleResources.kt) 仅为首次主帧 GET 提供 `http://reader.localhost/index.html`，父页加载期间仅提供固定 JS 和 CSS。正文仅接受本次绑定下的确切合成目标、`_chimera/bridge.js`、`trail.css`、`ridge.svg`。收到的其他请求返回本地空响应。只实现验收所需 GET，其他方法返回 405。保持 [Android 隔离约束](../../../app/src-tauri/SECURITY.md) 和正文的会话前缀 CSP、`sandbox allow-scripts`，禁止文件、content、网络加载、混合内容和缓存复用。
- [ReaderProbe](java/ReaderProbe.kt) 在顶层加载完成后只向 `http://reader.localhost` 交付一次端口。[ReaderChannel](java/ReaderChannel.kt) 核对随机绑定、递增序号和文档代次。只接受已知的下一页链接。定位必须收到相符的 `revealResult(found=true, resolvedBy=quote)`，再收到 `shown`。未改动[固定父页](../../../app/mobile-reader/README.md)或共享桥。没有注入额外观察脚本。
- 取消场景令一个独立的合成页 GET 在资源回调线程等待，进入等待流程后通知主线程卸载、撤销。最长等待 2.5 秒，撤销返回空 403，超时返回空 503。旧响应流在关闭、换页或销毁后停止读取。重建时只保留合成页枚举和主题选择，重新生成绑定、地址前缀及端口，再发该页预置的引用。未保存 WebView 历史。

### 构建和单测

在仓库根目录按[原生工程说明](../README.md)准备工具链。Tauri 间接调用 Gradle 时用 `GRADLE_OPTS` 关闭文件监听。两个构建会覆盖同一路径的 APK，先完成验收包的检查和模拟器操作，再构建普通包。

```sh
source ~/.local/share/chimera/dev-env/android.sh
export CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c
export CHIMERA_STATE_DIR="$PWD/target/reader-state" CHIMERA_CACHE_DIR="$PWD/target/reader-cache"
export CARGO_TARGET_DIR="$PWD/target" GRADLE_OPTS="-Dorg.gradle.vfs.watch=false"
export WRY_ANDROID_LIBRARY=chimera_app_lib
pnpm install --frozen-lockfile
pnpm --filter @chimera/bridge build
(
  cd app
  ORG_GRADLE_PROJECT_chimeraReaderSmoke=true pnpm dlx @tauri-apps/cli@2.13.0 \
    android build --debug --target aarch64 --apk \
    --config '{"build":{"frontendDist":"../../tools/mobile-android/composition/shell"}}'
)
bash tools/mobile-android/reader/check-apk.sh reader
(
  cd app/src-tauri/gen/android
  ./gradlew --no-watch-fs -PchimeraReaderSmoke=true :app:testArm64DebugUnitTest
  grep -h '<testsuite ' app/build/test-results/testArm64DebugUnitTest/TEST-*.xml | cut -d' ' -f1-6
)
```

[APK 检查](check-apk.sh)用 Android SDK 的 `apkanalyzer` 核对包名、清单和 DEX。验收包中的 `index.android.html`、`reader.js`、`reader.css` 和实际构建的 `bridge.js` 与工作树文件逐字节相同。Robolectric API 35 下 [ReaderSmokeTest](test/ReaderSmokeTest.kt) 8 项、共享端口 2 项与既有 31 项均通过，失败、错误和跳过均为 0。三组互斥配置均在 Gradle 配置阶段拒绝。

### 模拟器复现和观测

使用 T3 的 `device_open` 绑定专用模拟器，使用该次返回的 agent-device 命令安装 `app/src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk`，打开上述独立包。交互使用该命令的快照和点击，查看画面用 `device_screenshot`，留档用绑定命令的 `screenshot`。结束时用同一命令 `close`。本次使用 Chimera_API_37_ARM64，屏幕为 2076×2152px。

| 步骤 | 实际观测 |
| --- | --- |
| 冷启，查看阅读区 | 第 1 个 Activity 回报 attached、doc 1、shown、主题 1/1。正文跳过高度至少 120vh 的页首，顶部“松林尽头的湖泊”有黄色标记，下方显示山湖图和带样式的链接 |
| 换主题 | 同一文档回报 2/2，纸色变深，文字和链接变亮，高亮保留 |
| 连续两次点击正文链接 | doc 2 匹配原始查询 `view=2&x=a%23b`，doc 3 匹配尾部只有问号的空查询，各自收到定位成功与显示确认 |
| 取位卸载，再重新加载 | doc 3 回报 captured，正文层隐藏。doc 4 恢复空查询。captured 表示卸载期间收到当前端口的 position，协议没有逐次取位请求编号 |
| 取消在途，再重新加载 | doc 5 收到卸载确认，模拟请求返回 403。doc 6 重新显示空查询页，主题 6/6 |
| 重建 | Activity 代次增至 2，释放计数为 1。新端口 attached，doc 和主题序号从 1 开始。仍为深色，空查询匹配，“月光落在溪谷”高亮 |
| 点击正文链接，连续两次释放，再点取消在途 | 先返回无查询页。释放计数增至 2，端口关闭，后两次点击没有改变计数或文档代次 |

`attached` 证明原样父页的初始化条件通过，包括可信事件、空 source、一个端口及文档 complete。未单独测量事件的 origin。以上只覆盖该模拟器和 WebView 版本。资源服务为 Kotlin 合成响应，未接 Rust/JNI、真实 CHM、Range 与流量预算、产品导航授权、任意阅读位置或进程重启恢复，也未验收最低系统版本、真机及辅助功能。移动正文继续禁用。

## 普通包排除检查

```sh
(
  cd app
  pnpm dlx @tauri-apps/cli@2.13.0 android build --debug --target aarch64 --apk
)
bash tools/mobile-android/reader/check-apk.sh ordinary
(
  cd app/src-tauri/gen/android
  ./gradlew --no-watch-fs :app:testArm64DebugUnitTest
  grep -h '<testsuite ' app/build/test-results/testArm64DebugUnitTest/TEST-*.xml | cut -d' ' -f1-6
)
```

本次普通包为 `io.github.rene.chimera.debug`。清单无验收入口，DEX 无验收类和布局原型，无 `assets/reader/`。单测汇总为 31 项通过。无需在设备上安装普通包。
