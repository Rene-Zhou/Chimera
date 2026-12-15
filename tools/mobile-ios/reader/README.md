# iPad 离线阅读验证（WP4.1j）

2026-12-15，专用 Chimera iPad Pro 11 (M5) 模拟器、iPadOS 27.2、Xcode 27.2、XcodeGen 2.49.1。固定父页 v0 和真实 bridge v1 在独立 WKWebView 内完成双向通信。4 个实例共握手和揭页各 7 次，主题回执 8 次，锚点定位 2 次，链接跳转、文档内重载各 1 次，关闭取位 2 次，预期超时 1 次，异常 0 次。移动端产品开关保持关闭。

## 构建

从仓库根目录执行。需要完整 Xcode、XcodeGen、Python 3、pnpm 和已缓存的锁定依赖。已安装 bridge 依赖时可略过安装。

```sh
pnpm --filter @chimera/bridge install --offline --frozen-lockfile
out="$(mktemp -d)"
tools/mobile-ios/reader/verify.sh "$out"
```

脚本仅编译本树 bridge，在 macOS 上运行 Swift 信封测试，再在输出目录生成模拟器工程和 Debug 应用。最后输出应用路径。本次 `WireTests: 32 passed`，包含错误绑定、重复/失序、旧文档与旧加载、缺失查询、空查询、转义和序号上限。包标识为 `io.github.rene.chimera.debug.readerprobe`，检查无文档、网址注册或传输例外。7 份包内资源与源文件逐字节一致。图片用构建阶段的复制步骤保留原始 PNG，避免 Xcode 转为 CgBI 后交给 WebKit。

## 接入与断言

- 工程复用 [合成样例入口](../composition/Probe/App.swift) 和 [ReaderLayout、ReaderPresentation](../composition/Layout/ReaderLayout.swift)。原静态视图构造器禁用了脚本，本工程在 [ReaderAdapter](Adapter/ReaderAdapter.swift) 中单独创建配置、非持久数据存储、用户内容控制器和命名 world。初始化前先安装规则，主帧只允许首次加载固定地址，子帧只允许当前精确目标。拒绝新窗口、下载、媒体采集和方向与运动权限。重新导航时先隐藏，文档揭页且布局有效时才恢复命中和辅助功能。
- [父页](../../../app/mobile-reader/README.md) 的 iOS HTML、CSS、脚本原样使用。仅主帧注入独立 world，主帧 page world 仅执行固定的布尔检查，核对 CSS、没有子框架及专用收发入口不可见。等主帧完成且收到 boot 后才发送 init。原生下行以固定函数调用传入字符串，上行按视图、world、主帧、精确地址和[绑定及代次](Adapter/Wire.swift)核验。仅接收合成目标和测试所需的有限字段。主帧与沙箱间沿用每次加载新建的 MessagePort。
- [离线加载器](Adapter/OfflineScheme.swift) 用同一实例处理两个自定义协议。主线程以任务对象登记，异步领取受控响应，逐次复核后发送头、每段至多 16 KiB 的字节和完成事件。WebKit stop 和宿主主动撤销分开计数。替换或关闭时取消在途任务，关闭时移除脚本、处理器和视图。
- **平台差异**　实测给 WKURLSchemeTask 交付 HTTPURLResponse 后，导航回调里的对象无法转为 HTTPURLResponse。最初只判断回调状态码导致顶层被拒，错误码 102。现由加载器记录本次 GET 交付的 200 HTML 地址，导航回调必须一次性消费该记录，同时核对视图、目标、MIME 与可显示性。若回调携带 HTTP 状态，也必须为 200。
- [测试响应](Probe/SampleBook.swift) 按包内 A 层 anchors 文件的固定映射在内存中应答。模拟改写仅在样本 HTML 中插入首个 bridge 脚本、视口、测试查询、重载按钮和本地探针。正文响应使用 [iOS 会话 CSP](../../../app/src-tauri/SECURITY.md)，包含 sandbox、限定前缀和 frame-ancestors。正文探针核对不透明来源、读取父文档被拒、无 referrer 和无原生入口。两条会话内图片地址映射到相同字节，要求一条成功、另一条由 WKContentRuleList 阻断。会话外的本地图片必须触发强制执行的 img-src CSP 事件，加载器拒绝计数保持零。测试借用受控样本的标题传递固定结果，真实书页的声明不参与授权。

## 模拟器复测与证据

在 T3 里对专用模拟器调用 `device_open`。以下 `agent` 指本次返回的完整命令路径。只安装、打开和关闭本调试应用。按当前快照中的引用执行 `press`，用 `device_screenshot` 看屏幕，用绑定命令 `screenshot` 存证，结束执行 `"$agent" close`。

```sh
bundle=io.github.rene.chimera.debug.readerprobe
"$agent" install "$bundle" "$out/build/Build/Products/Debug-iphonesimulator/ReaderProbe.app"
"$agent" open "$bundle" --relaunch
"$agent" snapshot -i
```

本轮 14 张 PNG、相应快照和汇总在主仓忽略目录 `target/wp4-evidence/ios-reader/4.1j-HOZpei/`。第二行是本次启动累计事件，第三行按实例计数。关闭后文档与加载序号显示 0。

| 截图编号 | 操作 | 观察结果 |
| --- | --- | --- |
| 01、02 | 等首页出现，点「换色」 | 无查询，浅色转深色，主题 1 → 2，交付保持 5 |
| 03 | 点正文 Photo notes | doc 2 / load 1，匹配原始查询 `view=2&x=a%23b`，锚点 after-image 位于阅读区顶部 |
| 04、05 | 点正文「重新加载正文」，再点原生「定位」 | 同 doc 的 load 变 2，收到最新主题后显式 confirm，先显示章节顶部，定位计数仍为 1。手动定位后计数 2，回到 Photo notes |
| 06 | 点「空查询」 | doc 3 / load 1，末尾问号完整保留，与首页的 null 分开 |
| 07、08 | 点「超时」，等待父页 3 秒期限 | 模拟 12 秒读取，等待时已隐藏。在途 1 → 0，WebKit stop 1，交付保持 15，失败后整个绑定撤销 |
| 09、10 | 重建，再点「超时」，在途 1 时立即「关闭」 | 实例 2，宿主主动撤销 1，stop 0，在途归零，交付保持 5 |
| 11、12 | 重建，等待可见后「关闭」 | 实例 3，当前端口上报有效位置，收到 unloaded / captured，快照不再包含 WebView |
| 13、14 | 再次重建并正常关闭 | 实例 4，重新握手，doc 和 load 从 1 开始，累计取位 2 次，最终在途 0 |

本次各实例完成交付 15、5、5、5 次。懒加载图片的请求时机会影响中间计数。取位只断言当前端口在卸载期限内回报位置，bridge v1 没有用于取位的请求编号。设备面板的快照在 WebView 边界自动使用 XCTest。

## 未覆盖范围

仅验证该模拟器上的 WKWebView 与合成响应。未运行 iOS 17、物理设备、Tauri/Wry 主视图、真实 CHM 或 Rust 与 Swift 的资源接口。未测真实 Range 流、资源预算、切书恢复、渲染进程退出、嵌套框架、读屏、性能和内存。网络规则随配置安装，本轮只用自定义协议做本地对照，没有发出 HTTP(S) 探测或测量出站流量。接入正式工程仍需独立评审及分端验收。
