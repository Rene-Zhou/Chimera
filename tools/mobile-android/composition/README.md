# Android 同级阅读视图验证（WP4.1g）

在 Robolectric API 35 上，已有的主视图可以保留在原位，将唯一的阅读容器作为兄弟视图叠在上方。容器只占可见矩形，内部阅读视图维持整页视口的测量尺寸。Android 负责裁剪和触摸分发。遮罩出现前要主动取消已有手势，单靠改变可见区域无法结束已经分派的触摸。

[ReaderLayer](../../../app/src-tauri/gen/android/app/src/test/java/io/github/rene/chimera/debug/composition/ReaderLayer.kt) 和[测试](../../../app/src-tauri/gen/android/app/src/test/java/io/github/rene/chimera/debug/composition/ReaderLayerTest.kt) 只编入 JVM 单测。主视图用可聚焦的 View 代替，阅读视图用带合成文本的 ScrollView 代替。没有产品入口、正文加载、通信桥或权限变更。移动正文保持禁用。

## 复现

沿用[原生工程](../README.md)已生成的 Gradle 配置和 Wry 源码。在仓库根目录运行下列命令。全新工作树缺少生成文件时，先与编排者协调共享插件的构建窗口，按原生工程说明完成首次构建。

```sh
source ~/.local/share/chimera/dev-env/android.sh
export CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c
cd app/src-tauri/gen/android
./gradlew :app:testArm64DebugUnitTest
grep -h '<testsuite ' app/build/test-results/testArm64DebugUnitTest/TEST-*.xml | cut -d' ' -f1-6
```

本轮 XML 汇总为 ReaderLayerTest 9 项、既有 AndroidBookFilesTest 12 项，共 21 项通过，跳过、失败和错误均为 0。

## 验证结果和适用范围

- **放置与确认**。原型假设主视图直接挂在无内边距、无变换的 FrameLayout 中，主视图和阅读层使用相同的默认绘制高度。按主视图局部可见像素和 CSS 视口分别计算横纵比例，先减视口偏移，再计入主视图位置与安全区。测试使用 2 倍横向和 3 倍纵向比例。拒绝空区域、非有限值、超大尺寸和过期序号。新放置先隐藏，完成布局并收到同序号的文档就绪确认才可见。主视图边界变化撤销待确认布局。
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

## 后续专用 AVD 验收建议

另获授权后，在单独的调试验收入口中核对实际 Wry 父容器、绘制顺序和窗口坐标。保持主视图及其 client 不动，另建一个只显示包内合成静态页的系统 WebView。使用应用内可调整的容器重复上表，记录实测像素、密度、遮挡绘制、滚动和选区取消、系统键盘、焦点及 TalkBack 遍历。再核对隐藏恢复、原生销毁和 Activity 重建。沿用 T3 设备面板分配的专用设备与绑定命令，不操作系统分屏，不复用 SAF 入口。

应用内调宽与系统折叠分别报告。真实内外屏切换、折痕、窗口 inset 回调、系统边缘手势、实际 WebView 合成及移动隔离验收仍待完成。本轮未操作设备，不能据此启用移动正文。
