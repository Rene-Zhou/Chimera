# Android 同级阅读视图验证

## 原型单测（WP4.1g、4.1i）

在 Robolectric API 35 上，已有的主视图可以保留在原位，将唯一的阅读容器作为兄弟视图叠在上方。容器只占可见矩形，内部阅读视图维持整页视口的测量尺寸。Android 负责裁剪和触摸分发。遮罩出现前要主动取消已有手势，单靠改变可见区域无法结束已经分派的触摸。

[ReaderLayer](../../../app/src-tauri/gen/android/app/src/test/java/io/github/rene/chimera/debug/composition/prototype/ReaderLayer.kt) 和[测试](../../../app/src-tauri/gen/android/app/src/test/java/io/github/rene/chimera/debug/composition/ReaderLayerTest.kt) 在默认配置下只编入 JVM 单测。主视图用可聚焦的 View 代替，阅读视图用带合成文本的 ScrollView 代替。没有产品入口、正文加载、通信桥或权限变更。移动正文保持禁用。

### 单测复现

沿用[原生工程](../README.md)已生成的 Gradle 配置和 Wry 源码。在仓库根目录运行下列命令。全新工作树缺少生成文件时，先与编排者协调共享插件的构建窗口，按原生工程说明完成首次构建。

```sh
source ~/.local/share/chimera/dev-env/android.sh
export CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c
cd app/src-tauri/gen/android
./gradlew --no-watch-fs :app:testArm64DebugUnitTest
grep -h '<testsuite ' app/build/test-results/testArm64DebugUnitTest/TEST-*.xml | cut -d' ' -f1-6
```

本轮 XML 汇总为 ReaderLayerTest 11 项、AndroidBookFilesTest 19 项、AndroidFileHostTest 1 项，共 31 项通过，跳过、失败和错误均为 0。

### 单测结果和适用范围

- **放置与确认**。原型假设主视图直接挂在无变换的 FrameLayout 中，主视图和阅读层使用相同的默认绘制高度。按主视图局部可见像素和 CSS 视口分别计算横纵比例，先减视口偏移，再计入主视图位置与安全区。测试使用 2 倍横向和 3 倍纵向比例。拒绝空区域、非有限值、超大尺寸和过期序号。父容器的安全区内边距只计算一次。变更像素布局时先隐藏，完成布局并收到同序号的文档就绪确认才可见。已显示的同一文档重报完全相同的内外层像素边界时，仅更新序号，保留焦点和手势。换文档须先隐藏。主视图边界变化撤销待确认布局。
- **遮挡与手势**。外层裁剪向内取整，左上包含、右下排除。裁剪后的四边之外由主视图接收新触摸。无法表示为单矩形的遮罩先同步隐藏。真实 ScrollView 已发生位移的拖动，以及 TextView 已设选区并禁止父层拦截的拖动，都只收到一次取消。原手势尾部不会转交主视图，也不会在恢复后重新进入阅读视图。选区由测试设置，未模拟 Chromium 长按识别或系统选区手柄。
- **焦点与释放**。可见时检查阅读标签和主视图之后的遍历标记。隐藏时阻止后代聚焦，设置 NO_HIDE_DESCENDANTS，将已有键盘焦点交还主视图。恢复不抢焦点。销毁期间取消触摸，移除监听和阅读层，阅读视图脱离后只调用一次释放回调。测试未加载 WebView，未验证系统读屏或渲染进程释放。
- **测量与状态**。同一组视图反复执行 Android 的 measure 和 layout，读取主视图 measuredWidth、measuredHeight 和资源 density。按 [PRD U2](../../../docs/PRD.md) 构造示例外壳留白并核对实际阅读边界。检查实例、滚动偏移和文本选区始终保留。外壳分类只用于构造测试几何，不调用前端。滚动偏移是测试观察量，跨文档恢复仍需 Locator。

| 容器尺寸（dp） | 密度 | 主视图实测宽（px） | 验证点 |
| --- | --- | --- | --- |
| 599 × 800 → 600 × 800 | 2 | 1198 → 1200 | 手机进入中屏 |
| 840 × 800 → 841 × 800 | 1 | 840 → 841 | 840 仍属中屏，超过后进入宽屏 |
| 360 × 800 → 920 × 740 → 360 × 800 | 3 → 2 → 3 | 1080 → 1840 → 1080 | 窄宽往返和密度切换 |
| 860 × 390 | 2 | 1720 | 高度低于 480，采用手机横屏几何 |
| 840 × 480 | 2 | 1680 | 模拟键盘占用 180dp 后恢复，可见高度从 480 降到 300 再回到 480，外壳仍按完整容器分类 |

## 真实 WebView 合成（WP4.1i）

在 Chimera_API_37_ARM64 上，Wry 的 RustWebView 直接挂在有安全区内边距的 ContentFrameLayout 中。保留其父节点和 client，追加一个 ReaderLayer，可以裁剪、滚动和隐藏其中的系统 WebView。只在验收包内给主视图嵌入[本地静态页](shell/index.html)，用整页复选框的颜色和底部文字表示点击。阅读视图的[专用 client](java/SamplePage.kt)只为固定顶层 GET 提供合成文本，禁止网络、脚本、文件和 content 访问。无书籍、授权值、消息桥或新增权限。移动正文开关保持关闭。

### 构建与隔离

默认关闭。显式选择 `chimeraCompositionSmoke` 时，只有 debug 源集加入 [Application](java/CompositionSmoke.kt)、[验收控件](java/CompositionProbe.kt) 和单独目录下的 ReaderLayer。不能与 `chimeraSafSmoke` 或 `chimeraDistribution` 同用。包名为 `io.github.rene.chimera.debug.composition`，Kotlin/JNI 命名空间不变。下列命令在本工作树嵌入静态主页面，无需开发服务器。只在这次验收构建传入临时 Tauri 配置。

```sh
source ~/.local/share/chimera/dev-env/android.sh
export CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c
export CHIMERA_STATE_DIR="$PWD/target/composition-state" CHIMERA_CACHE_DIR="$PWD/target/composition-cache"
export CARGO_TARGET_DIR="$PWD/target" GRADLE_OPTS="-Dorg.gradle.vfs.watch=false"
pnpm install --frozen-lockfile
cd app
ORG_GRADLE_PROJECT_chimeraCompositionSmoke=true WRY_ANDROID_LIBRARY=chimera_app_lib \
  pnpm dlx @tauri-apps/cli@2.13.0 android build --debug --target aarch64 --apk \
  --config '{"build":{"frontendDist":"../../tools/mobile-android/composition/shell"}}'
```

在 T3 设备面板用 `device_list` 和 `device_open` 绑定专用模拟器。使用返回的 agent-device 命令安装上述 APK 并打开独立包。完成后用同一命令 `close` 释放会话。普通包按[原生工程](../README.md)重新构建，省略验收属性和临时配置。无需覆盖设备上的普通包。

### 复现与判读

1. 检查顶部的 Activity 代次、主视图 M 和阅读视图 R 的实例标记、父容器、系统 inset、主视图窗口原点和实测尺寸。阅读层坐标相对父容器。第一排调主视图宽度，第二排“横屏容器”在全宽下切换 390dp 高度和完整高度。超出安全区的尺寸按可用空间限制。dp 显示值四舍五入，600 档向上取整到物理像素，840 档向下取整，避免越过中屏边界。
2. 点击阅读页复选框，再点击底部露出的 Wry 区域。两页独立响应。向上滑动阅读页，检查滚动偏移 y 增长。拖动中每帧重报一次相同布局，same 计成功确认次数，↓、↑ 和 cancel 分别为阅读视图收到的 DOWN、UP 和 CANCEL 次数。
3. 点阅读页取得焦点，按“拖动遮挡”后在页内滑动。检测到滚动后先撤销手势、隐藏阅读层，再显示原生浮层。检查只增加一次 cancel，焦点交回 Wry。点浮层和旁边原阅读区，分别检查浮层文字、Wry 状态及阅读计数。“显隐”恢复时不得抢焦点。
4. 依次切换 599、600、840、841、横屏容器，恢复后反向操作。观察同一对实例及 y，回到全宽再次滚动。按“重建”调用 Activity.recreate，确认释放计数增加、实例更新。点击新阅读页，连续两次按“销毁”，检查只再释放一次，原阅读区可点击 Wry。

### API 37 模拟器观测

窗口 2076×2152px，密度 2.4375，安全区左上右下为 0、59、0、137px。全宽主视图原点 (0,59)，大小 2076×1956px，阅读层原点 (54,455)。拖动中相同布局确认 6 次，滚动从 0 至 1587px，未取消。下一次拖动中遮挡，滚到 1977px，出现一次取消，阅读视图没有收到对应 UP。恢复、调宽及反向操作均保留 1977px。重建和显式销毁各释放一次。

| 应用内目标 | 主视图实测 px | 阅读层裁剪后 px |
| --- | --- | --- |
| 599dp | 1460×1956 | 1352×1438 |
| 600dp | 1463×1956 | 1355×1438 |
| 840dp | 2047×1956 | 1939×1438 |
| 841dp | 2050×1956 | 1942×1438 |
| 全宽、390dp 高 | 2076×951 | 1968×433 |
| 全宽、完整高度 | 2076×1956 | 1968×1438 |

以上仅覆盖应用内调宽和缩短高度。未验证系统旋转、分屏、真实折叠和折痕、键盘、系统边缘手势、TalkBack、Chromium 选区和渲染进程回收。验收页直接使用原生实测像素构造示例布局，未接入产品 DOM 测量、Locator 恢复或移动内容隔离流程。
