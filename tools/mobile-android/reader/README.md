# Android 固定父页与真实 bridge 联调（WP4.1k）

在专用 Android 17 / API 37 ARM64 模拟器、System WebView 145.0.7632.218 上，保持 `blockNetworkLoads=true` 和清单 `usesCleartextTraffic=false`，进程内的两个 HTTP 虚拟地址可以加载。固定父页接受了原生端口。正文从首屏之外滚到引用，显示高亮、独立样式表和图片，点击链接后能区分转义查询、空查询和无查询。

仅 `chimeraReaderSmoke=true` 将此目录编入 debug 包 `io.github.rene.chimera.debug.reader`。与 `chimeraSafSmoke`、`chimeraCompositionSmoke`、`chimeraDistribution` 任一同时开启均会拒绝配置。主视图仍由 Wry 创建，验收构建为它嵌入已有的[静态页](../composition/shell/index.html)。产品入口、主视图 client、应用命令、权限和移动正文开关没有改动。

## 实现范围

- [ReaderSmoke](java/ReaderSmoke.kt) 等待主视图就位，在同一父容器中复用 [ReaderLayer](../../../app/src-tauri/gen/android/app/src/test/java/io/github/rene/chimera/debug/composition/prototype/ReaderLayer.kt) 放置独立系统 WebView。布局和文档同时确认后才允许显示与触摸。
- [SampleResources](java/SampleResources.kt) 仅为首次主帧 GET 提供 `http://reader.localhost/index.html`，父页加载期间仅提供固定 JS 和 CSS。正文仅接受本次绑定下的确切合成目标、`_chimera/bridge.js`、`trail.css`、`ridge.svg`。收到的其他请求返回本地空响应。只实现验收所需 GET，其他方法返回 405。保持 [Android 隔离约束](../../../app/src-tauri/SECURITY.md) 和正文的会话前缀 CSP、`sandbox allow-scripts`，禁止文件、content、网络加载、混合内容和缓存复用。
- [ReaderProbe](java/ReaderProbe.kt) 在顶层加载完成后只向 `http://reader.localhost` 交付一次端口。[ReaderChannel](java/ReaderChannel.kt) 核对随机绑定、递增序号和文档代次。只接受首次 iframe 加载和已知的下一页链接。定位必须收到相符的 `revealResult(found=true, resolvedBy=quote)`，再收到 `shown`。未改动[固定父页](../../../app/mobile-reader/README.md)或共享桥。没有注入额外观察脚本。
- 取消场景令一个独立的合成页 GET 在资源回调线程等待，进入等待流程后通知主线程卸载、撤销。最长等待 2.5 秒，撤销返回空 403，超时返回空 503。旧响应流在关闭、换页或销毁后停止读取。重建时只保留合成页枚举和主题选择，重新生成绑定、地址前缀及端口，再发该页预置的引用。未保存 WebView 历史。

## 构建和单测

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

[APK 检查](check-apk.sh)用 Android SDK 的 `apkanalyzer` 核对包名、清单和 DEX。验收包中的 `index.android.html`、`reader.js`、`reader.css` 和实际构建的 `bridge.js` 与工作树文件逐字节相同。Robolectric API 35 下 [ReaderSmokeTest](test/ReaderSmokeTest.kt) 7 项与既有 31 项均通过，失败、错误和跳过均为 0。三组互斥配置均在 Gradle 配置阶段拒绝。

## 模拟器复现和观测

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
