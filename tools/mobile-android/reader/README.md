# Android 独立阅读验收包

普通包和三个 debug 验收包共享[固定父页](../../../app/mobile-reader/README.md)和原生布局。正文数据源由 Gradle 源集决定，运行时不能切换。书页使用独立、禁止联网的系统 WebView，Wry 主视图仅承载应用界面。

| 构建选项 | 包名 | 正文来源 |
| --- | --- | --- |
| 默认 | `io.github.rene.chimera.debug` | 原生阅读端口和固定父页，无验收入口、样本或验收 JNI |
| `chimeraReaderSmoke=true` | `io.github.rene.chimera.debug.reader` | Kotlin 合成响应和构建的 bridge |
| `chimeraReaderChmSmoke=true` 与 Rust feature `mobile-reader-test-host` | `io.github.rene.chimera.debug.readerchm` | [Rust 测试宿主](../../mobile-reader-host/README.md)读取 A 层 CHM 并交付改写结果和内嵌 bridge |
| `chimeraReaderRuntimeSmoke=true` 与 Rust 双 feature | `io.github.rene.chimera.debug.readerport` | [Runtime](../../../docs/WP4_READER.md) 与真实 Android 系统 WebView，仅打开 A 层 anchors |

## Runtime 原生端口验收包（WP4.1y）

### 构建与隔离

沿用下节的 Android 环境、独立 Gradle 缓存和已构建的同版 bridge。以下在仓库根目录执行。使用调试构建自带的主界面占位页，跳过前端构建。Tauri CLI 间接运行 Gradle 时关闭文件监听，直接运行时传 `--no-watch-fs`。

```sh
source ~/.local/share/chimera/dev-env/android.sh
export CARGO_TARGET_DIR="$PWD/target" CARGO_BUILD_JOBS=2
export CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c
export CHIMERA_STATE_DIR="$PWD/target/wp41y-state" CHIMERA_CACHE_DIR="$PWD/target/wp41y-cache"
export GRADLE_USER_HOME="$PWD/target/gradle-home" GRADLE_OPTS="-Dorg.gradle.vfs.watch=false -Dorg.gradle.workers.max=2"
export WRY_ANDROID_LIBRARY=chimera_app_lib
(
  cd app
  ORG_GRADLE_PROJECT_chimeraReaderRuntimeSmoke=true pnpm dlx @tauri-apps/cli@2.13.0 \
    android build --debug --target aarch64 --apk --features mobile-reader-runtime,mobile-reader-test-host \
    --config '{"build":{"beforeBuildCommand":"","frontendDist":"../../tools/mobile-android/composition/shell"}}'
)
bash tools/mobile-android/reader/check-apk.sh runtime
(
  export JAVA_TOOL_OPTIONS="-Dmaven.repo.local=$PWD/target/maven"
  cd app/src-tauri/gen/android
  ./gradlew --no-watch-fs --max-workers=2 -PchimeraReaderRuntimeSmoke=true :app:testArm64DebugUnitTest
  grep -h '<testsuite ' app/build/test-results/testArm64DebugUnitTest/TEST-*.xml | cut -d' ' -f1-6
)
```

专用开关与 SAF、组合、合成阅读、旧 CHM 验收和分发开关互斥。release 的 preBuild 拒绝执行。固定父页复制到独立的 `readerRuntimeAssets`。Rust [验收入口](../../../app/src-tauri/src/protocol/mobile/runtime/native/android/fixture.rs)受 Android、两个 feature、debug_assertions、指定包名和 FLAG_DEBUGGABLE 限制。没有匹配的 JNI 时启动失败。主窗口原有命令、权限、产品启动和移动正文开关均保持原状。

[检查脚本](check-apk.sh)使用 NDK 的 llvm-nm 检查实际 ARM64 动态导出，按完整字节检查 test-host 的全部六份样本。CI 的 Android 任务完整检出仓库并设置 NDK_HOME。任何样本缺失或为空都会失败。六份为 anchors、basic-utf8、cross-book-a/b、path-tolerance 和 reader-css。既有 test-host 的 Fixture 枚举使两种带它的调试库均内嵌六份。可打开范围由各自的独立原生入口决定。表中的 JNI 数量只统计阅读验收的两个注册符号，assets 只统计 `assets/reader/`。

| APK 检查模式 | 内嵌 CHM | 旧 / 新 JNI | DEX 阅读入口 | 阅读 assets |
| --- | --- | --- | --- | --- |
| runtime | 6 | 1 / 1 | 仅 RuntimeSmoke，固定 anchors | 3 件固定父页文件 |
| chm | 6 | 1 / 0 | ReaderSmoke + ChmNative | 3 件父页文件与逐字节核对的 anchors、reader-css |
| reader | 0 | 0 / 0 | ReaderSmoke + SampleResources | 3 件父页文件、bridge、样式、插图 |
| ordinary | 0 | 0 / 0 | 无 | 0 |

### 视图交接

- [原生适配器](../../../app/src-tauri/mobile-reader-android/AndroidPort.kt)与[私有 JNI](../../../app/src-tauri/src/protocol/mobile/runtime/native/android.rs)解耦于测试引导。主线程独占一个 `Runtime<Native<AndroidPort>>`。原生对象随窗口持有，绑定以私有数组按原值传递，窗口编号区分 Activity。同步控制期间拒绝重入，Handler 回传原绑定、原始上行文本或布局序号。独立 40 ms 计时器在失焦、没有视图、停轮询时仍调 tick。
- [专用 Application](runtime/RuntimeSmoke.kt)定位 Wry 主视图。后台核对内嵌 anchors 的 BookId，主线程先检查普通打开和主视图正文导航仍拒绝，再按当前代次在传给 Runtime 的同一个 Sessions 登记该书。没有第二个 TestHost、会话表或新命令。[主窗口替身](runtime/Probe.kt)用现有 mount、update、poll、unmount 走完整回路，后台等待挂载、卸载和 join。窗口退出先发失效，确认移除后才 shutdown，后台 clear 和 join 完成后才接下一窗口。
- 单独系统 WebView 不注册 JS 接口。仅第一次固定主帧 GET 和启动期的两个静态文件由本地 assets 提供。确认主帧完成后仅向精确的父页 origin 发送一次初始化文本与端口。随后只传 Control.text。禁止网络、文件、content、缓存、混合内容、下载、新窗口与权限授予。正文经 [BodyLoader](../../../app/src-tauri/mobile-reader-android/BodyLoader.kt) 和 [Source / Stream](../../../app/src-tauri/src/protocol/mobile/runtime/native/android/transfer.rs) 读取。头与每段均复核，等待最多 3 秒，只在后台进行。换绑、销毁先使交付对象失效，Rust 随后摘除并取消旧请求。
- Android 的拦截接口不提供子帧 ID。每次绑定仅接受一次成功的目标 HTML GET，按实际请求地址记录 document_url。额外 HTML 被拒绝。若系统先通知同目标导航，切换资源绑定后才允许继续。无法获得可信实际地址时保持关闭。验收未覆盖嵌套 HTML 或 iframe 自行重载。
- [放置](../../../app/src-tauri/mobile-reader-android/Placement.kt)复用 ReaderLayer。Prepare 只测量，Apply 复核尺寸并同步完成测量、布局及显示。每块遮挡取剩余面积最大的一侧作为保守矩形，可能多隐藏部分正文。隐藏同时撤销触摸与读屏。卸载取位仅在端口关闭、视图移除、销毁确认之后完成。

### 本次验收

正文可见时点“停轮询”，提交一次系统返回，等待显示 `disconnected`。此时不得补退。再点“停轮询”，成功收到下一批事件后显示“轮询已恢复”。再次提交系统返回应收到 `handled`，页面保持可见。无正文时“停轮询”仍自动暂停 1.6 秒，用于验证保存超时。

补充的两项 JVM 回归分别验证返回监听恢复及 HTML 区间请求。Rust 对 HTML 忽略 Range，加载器接受目标首次 GET 的完整 200 响应，仍拒绝错误目标和第二次 HTML。

在同一独立工作树按 runtime、chm、reader、ordinary 顺序分别构建 ARM64 调试 APK，运行上表四种模式的检查和各自的 `:app:testArm64DebugUnitTest`。四组实测分别通过 76、76、78、67 项，均无失败、错误和跳过。runtime 含 [9 项新增 Robolectric 测试](runtimeTest/RuntimePortTest.kt)，覆盖原绑定和查询、拒绝响应、后台等待中撤销、读取完成后撤销、EOF、关闭、主线程不得等待、同步布局与过期版本。五个互斥开关逐一与专用开关组合执行 `:app:tasks`，均在配置阶段拒绝。单开专用开关执行 `:app:preArm64ReleaseBuild` 同样拒绝。

使用 T3 绑定的 Chimera_API_37_ARM64（Android 17）仅安装并打开 `io.github.rene.chimera.debug.readerport`。以下 9 次观测均来自系统 WebView 与真实 JNI。主窗口用调试占位页，验收按钮模拟可信主窗口，不接用户书库。

| 操作 | 观测 |
| --- | --- |
| 首次打开 | Anchors 高亮，doc 1、load 1、上行 8、主题 1/1、首次显示 10 段，收到可见布局确认 |
| 点击正文 Photo notes | doc 2、上行 18、主题 2/2、首次显示 12 段，固定目标的原始查询 `a=+%2B&b=%2523` 通过核对 |
| Range | 原生经同一加载器读取图片 7–789 字节，206、5 段、783 B，SHA-256 与 HEAD 206 通过，倒序区间 416 |
| 取消流 | 读完 64 B 换绑，旧流中断，旧绑定直接调用 JNI 返回 403。人工补送旧绑定 lost 后，doc 3、上行 25、主题 3/3 正常显示 |
| 系统返回 | 主窗口替身回执 handled，当前页保持可见 |
| 取位卸载 | 收到 captured，阅读层移除 |
| 停轮询 | 无视图且暂停轮询 1.6 秒时，独立 tick 触发保存超时，未回报保存成功 |
| 重挂 | 同一窗口重新握手，doc 1、上行 8 |
| 重建 | Activity 窗口 2、后台 join 1，重新显示首页与高亮 |

本次仅验证该模拟器和固定 A 层样本。系统返回只验证提交与回执。产品授权、就绪租约、真实持久化、最低系统版本和真机验收仍待后续接入。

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

- [ReaderSmoke](java/ReaderSmoke.kt) 等待主视图就位，在同一父容器中复用 [ReaderLayer](../../../app/src-tauri/mobile-reader-android/composition/ReaderLayer.kt) 放置独立系统 WebView。布局和文档同时确认后才允许显示与触摸。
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

## 普通包检查

```sh
(
  cd app
  WRY_ANDROID_LIBRARY=chimera_app_lib pnpm dlx @tauri-apps/cli@2.13.0 android build --debug --target aarch64 --apk
)
bash tools/mobile-android/reader/check-apk.sh ordinary
(
  cd app/src-tauri/gen/android
  ./gradlew --no-watch-fs :app:testArm64DebugUnitTest
  grep -h '<testsuite ' app/build/test-results/testArm64DebugUnitTest/TEST-*.xml | cut -d' ' -f1-6
)
```

普通调试包为 `io.github.rene.chimera.debug`。DEX 必须含 AndroidPort、ReadingFlow 和 ReaderLayer，`assets/reader/` 仅含与源码逐字节一致的三个父页文件。拒绝验收入口、测试宿主 JNI、CHM 样本与 VIEW 关联。普通包和[回环验收包](../../mobile-reader-host/README.md)只允许 INTERNET、ACCESS_LOCAL_NETWORK 和应用自己的签名级动态接收器权限。reader、chm、runtime 三种独立验收宿主只保留签名权限。所有模式检查禁止备份、禁止明文、AgentKeys 的 JNI 构造器与方法签名。只有 network 模式可在 Rust 库中包含回环探针。
