# iOS 同级 WebView 合成验证

这个 iOS 17+ 调试工程只验证 UIKit 和 WebKit 的视图合成。两个 WKWebView 在同一个 UIView 中，外壳在下，阅读视图在上。各自使用非持久存储、独立配置和无脚本的静态色块与文字。加载前先安装网络阻断规则，规则失败则保持空白。工程不链接 Tauri，不注册协议、脚本、消息处理器或文档类型。

## 构建与本机断言

从仓库根目录执行，需要完整 Xcode、XcodeGen 和 Python 3。已验证 Xcode 27.2、XcodeGen 2.49.1。

```sh
source ~/.local/share/chimera/dev-env/ios.sh
out="$(mktemp -d)"
tools/mobile-ios/composition/verify.sh "$out"
```

脚本在 macOS 上运行 21 项几何和时序断言，在输出目录生成 Xcode 工程，编译 Debug 模拟器包并检查成品 Info.plist。最后一行是应用路径。脚本不连接设备。

在 T3 设备服务中只选专用的 **Chimera iPad Pro 11 (M5)** 模拟器。使用本次设备面板返回的 `agent-device` 路径执行以下操作。若设备服务未就绪，保留构建结果。

```sh
bundle=io.github.rene.chimera.debug.composition
"$agent" install "$bundle" "$out/build/Build/Products/Debug-iphonesimulator/CompositionProbe.app"
"$agent" open "$bundle" --relaunch
"$agent" snapshot
```

## 复测顺序

1. 点击左侧橙色外壳和右侧蓝色阅读视图的复选框。右缘绿色条位于两个 WebView 下方，透过透明区域可见。点状态行「核验命中」，检查阅读区中心和外壳区的 UIKit 命中对象。
2. 点「裁剪」。阅读视口上方 88 pt 露出外壳。点刚才右侧复选框的同一位置，只有橙色复选框应变化。再次核验命中。调试断言同时检查阅读视口尺寸不变。
3. 在右侧向上滑动，长按单词观察选区及系统菜单。记下状态行的 y 值。点「遮罩」，分别在两侧点按并滑动，观察遮罩计数。取完整快照，检查没有 WebView、底层按钮或选词菜单。「关闭遮罩」后核对同一实例、勾选状态、偏移和触摸。
4. 点「尺寸」改变控制器的附加安全区。取消裁剪，检查滚动位置。点「销毁」应只剩外壳。「重建」会创建全新实例，起点为 0。旧实例的弱引用清空后状态行会标明已释放。
5. 恢复默认尺寸并再次滚动。拖动右下角缩小 iPad 窗口，点按阅读视图，再用系统窗口按钮恢复全屏。每次调整结束后点状态行核验，比较实例、可见区域和偏移。

## 复用边界

- [ReaderLayout.swift](Layout/ReaderLayout.swift) 接收同一 CSS 坐标系的可视视口、阅读框和裁剪框，以及父视图点坐标系的主视图范围和安全区。先扣视口偏移，再分别换算横纵比例。安全区只参与求交一次。遮挡只改变可见范围，保留完整排版尺寸。样例限制单边不超过 32768 pt。
- [ReadingWebView.swift](Layout/ReadingWebView.swift) 使用同一矩形设置图层遮片和触摸命中。实例初始隐藏，文档完成后仍需新布局。无效布局和隐藏推进版本，销毁永久拒绝后续更新。场景失焦和转场时宿主先隐藏，恢复后重测。调试断言检查矩形内外、视图数量、独立配置与隐藏状态。完整 `hitTest` 由状态行按键触发，窗口拖动过程中无法据此断言稳定的交互状态。
- 局部图层裁剪仍可在 XCTest 树中看到被裁掉的网页控件。真实外壳应留空阅读矩形，避免两层同时放可聚焦控件。模态遮罩需要完整隐藏阅读视图，禁用背景交互和无障碍遍历，并把焦点交给对话框。关闭后再交回触发按钮。仍需用 VoiceOver 验证实际焦点。
- 样例由原生代码合成矩形，静态短行只比较 UIScrollView 偏移。真实 Wry 挂载、外壳坐标同步、离线父页与沙箱、桥接、语义位置恢复和正文授权均未接入。
