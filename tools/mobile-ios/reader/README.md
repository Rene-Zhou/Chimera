# iPad 离线阅读验证

独立模拟器工程有三个 Debug 目标。默认 `ReaderProbe` 保留 WP4.1j 合成响应，显式 `--chm` 构建 WP4.1n 的 `CHMProbe`，从包内两个公开 A 层 CHM 实际读取资源。显式 `--port` 构建 WP4.1x 的 `PortProbe`，让 Rust Runtime 驱动 WKWebView。三个目标共用固定父页和隔离的 WKWebView，均无文档或网址关联。[产品工程](../README.md)不打包调试入口或样本。

## 合成响应基线（WP4.1j）

2026-12-15，专用 Chimera iPad Pro 11 (M5) 模拟器、iPadOS 27.2、Xcode 27.2、XcodeGen 2.49.1。固定父页 v0 和真实 bridge v1 在独立 WKWebView 内完成双向通信。4 个实例共握手和揭页各 7 次，主题回执 8 次，锚点定位 2 次，链接跳转、文档内重载各 1 次，关闭取位 2 次，预期超时 1 次，异常 0 次。移动端产品开关保持关闭。

## 构建

从仓库根目录执行。需要完整 Xcode、XcodeGen、Python 3、pnpm 和已缓存的锁定依赖。已安装 bridge 依赖时可略过安装。

```sh
pnpm --filter @chimera/bridge install --offline --frozen-lockfile
out="$(mktemp -d)"
tools/mobile-ios/reader/verify.sh "$out"
```

脚本仅编译本树 bridge，在 macOS 上运行 Swift 信封测试，再在输出目录生成模拟器工程和 Debug 应用。最后输出应用路径。当前 `WireTests: 44 passed`，包含错误绑定、重复/失序、旧文档与旧加载、缺失查询、空查询、转义和序号上限。包标识为 `io.github.rene.chimera.debug.readerprobe`，检查无文档、网址注册或传输例外。7 份包内资源与源文件逐字节一致。图片用构建阶段的复制步骤保留原始 PNG，避免 Xcode 转为 CgBI 后交给 WebKit。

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


## 实读 CHM（WP4.1n）

在上述环境中另需 Rust 的 `aarch64-apple-ios-sim` 目标。以下命令从仓库根目录执行。脚本编译本树 bridge、显式启用 `mobile-reader-test-host` 构建静态库，使用单独的输出目录生成和链接 Swift 工程。Cargo 并发为 2，未指定 `CARGO_TARGET_DIR` 时缓存位于输出目录内。这里只生成 arm64 模拟器应用。

```sh
source ~/.local/share/chimera/dev-env/ios.sh
pnpm --filter @chimera/bridge install --offline --frozen-lockfile
out="$(mktemp -d)"
tools/mobile-ios/reader/verify.sh "$out" --chm
```

脚本核对独立标识 `io.github.rene.chimera.debug.chmprobe`、Info.plist、固定父页的三个文件和两本 CHM 的原始字节，拒绝在包内根目录携带合成目标的 HTML、PNG 和 bridge 副本。使用本次 `device_open` 返回的绑定命令安装、启动。每次交互前重新取快照，按当前引用操作，结束时关闭自己的绑定。

```sh
bundle=io.github.rene.chimera.debug.chmprobe
"$agent" install "$bundle" "$out/build/Build/Products/Debug-iphonesimulator/CHMProbe.app"
"$agent" open "$bundle" --relaunch
"$agent" snapshot -i
```

### 数据、所有权和线程

- [私有模块](../../../app/src-tauri/src/protocol/mobile/test_host/ios.rs) 仅随上述 feature 在 iOS 编译。Rust 从自身可执行文件定位 `CHMProbe.app/ReaderFixtures`，拒绝替代目录链接。原生只选 ReaderCss 或 Anchors。复用 [TestHost](../../mobile-reader-host/README.md) 的文件校验、打开、会话、目录和内容管线。所有 `chm` 正文由 Rust 提供，包括改写后的 HTML、CSS、PNG 和库内嵌的 bridge。Swift 仅提供父页和父页样式，独立 world 注入原版 reader.js。正文没有额外探针。
- [私有 C 声明](CHM/Probe.h) 仅含一个函数。Swift 独占已初始化的可写缓冲（上限 64 KiB），Rust 只在同步调用时借用，在唯一的 unsafe 块把指针转换为切片。输入是限长控制消息，输出是元数据、响应头或原始字节。负值 -2 表示待就绪，其余负值中止，Read 的 0 表示 EOF。Rust 不保留 Swift 指针，Swift 不持有 Rust 内存或回调指针。Rust 持有唯一活动视图、逻辑会话、绑定和全部票据。实例、doc、load、请求编号按值传递，只留在原生层。父页只接收已有信封允许的字段。
- [Swift 适配器](CHM/RustBook.swift) 在后台打开、限时等就绪、关闭并 join。等待期间不占注册表锁。主线程按 WKURLSchemeTask 对象登记和停止，原样传方法、URI 和可选 Range，领取响应头及每段最多 512 字节的数据。这个小块大小便于观察短样本的分段行为。每次 WebKit 发送前核对任务、视图及取消位，停止即移除并取消，完成显式释放。已发头后的失败中断流。
- Rust 解析同会话目标后才推进 doc。书内片段交给 reveal，资源地址保留原始查询。原生校验 ready 的路径、查询、标题和对应主题、定位回执。重载后旧的资源任务及下行完成回调失效。正常关页、换书先隐藏并停收资源，限时取位，再撤销、移除视图并等待旧工作线程退出。新书从默认页新建会话和视图，不保存地址或绑定。

### iPad WKWebView 实测

2026-12-15，专用 iPad Pro 11 (M5) 模拟器，iPadOS 27.2。证据在主仓 `target/wp4-evidence/ios-chm/4.1n-NUWqLz/`。共 5 个实例，握手和揭页各 9 次，主题回执 10 次，锚点定位 4 次，正文链接 1 次，宿主主动重载 1 次，取位 3 次，预期超时 1 次，异常 0。第三行交付含固定顶层和父页样式，第四行按本实例统计正文资源与分段，接口断言单独计数。

| 截图 | 操作 | 观测 |
| --- | --- | --- |
| 01、02 | 打开 ReaderCss，换色 | 标题有样式表背景，图片可见，HTML、CSS、PNG、JS 各交付一次，共 44 段。深色回执不增加交付 |
| 03 | 目录 | 核对包内目录 `index.htm?color=%23blue#sample`，原始查询匹配，定位 sample |
| 04、04b | 延迟后约 850 ms 内点重载，等旧通知到达 | 真实请求就绪后将通知延后 4 秒。doc 3 被撤销，doc 4 已揭页，旧通知随后丢弃 0 → 1，交付保持 14、正文 132 段、在途 0 |
| 05 | 空查询 | doc 5 保留末尾问号，与首页无查询分开 |
| 06、07、08 | 换书，点击 Anchors 正文 Photo notes，再点定位 | 取位一次，新实例从 1 / 1 开始。点击跳到 chapter.htm，after-image 标题在阅读区顶部。手动定位再次确认 |
| 09、10、11 | 关闭，重建，再换书 | 关闭前取位成功，移除视图。重建 Anchors 后切回 ReaderCss，累计取位 3 次 |
| 12、13 | 延迟，等父页 3 秒超时 | WebKit 发出 stop，在途 1 → 0，交付保持 6，实例撤销 |
| 14、15 | 重建，延迟后立即关闭 | 宿主撤销 1，stop 0，交付保持 6，在途 0 |

合成响应本轮另测 2 个实例（s1–s6）。隔离、图片与 CSP 对照、换色、点击、同 iframe 重载（doc 2 / load 2，未重放定位）、手动定位、空查询、超时 stop 和重建取位通过，异常 0。

### 接口级测试和未测项

- [设备内专项](CHM/Contracts.swift) 在首次挂载阅读视图之前，用独立 ReaderCss 会话执行 15 项 Swift → C → Rust 断言。图片 `bytes=7-789` 返回 206，两段 512 + 271 字节与完整流对应区间相同。HEAD 头一致且正文为空，逆序区间返回 416 和 `bytes */2427`。另查读中取消、跨文档领取旧头、同 iframe 重载后的旧流、空查询和越界地址拒绝。没有观察到 WebKit 自发发出 Range。真实 CHM 页未触发同 iframe 自行重载，该路径分别由合成视图和接口测试覆盖。
- [Swift 信封测试](Tests/WireTests.swift) 在 macOS 上运行 44 项断言。Rust 的 `cargo test -p chimera-app --lib --features mobile-reader-test-host protocol::` 通过 26 项，另有 1 项文档测试。桌面测试不执行 iOS ABI。
- 未测物理设备、iOS 17、产品 Tauri/Wry 主视图、用户书、按位置恢复、进程退出、嵌套框架、读屏、资源预算、内存和性能。未做外网探测或出站流量测量。移动端启用仍需独立评审及分端验收。

## iOS 原生端口（WP4.1x）

`PortProbe` 以 Swift 模拟主窗口，实际运行 [Runtime 和原生端口](../../../app/src-tauri/src/protocol/mobile/runtime/native/ios.rs)。入口只在 iOS 模拟器、Debug、`mobile-reader-runtime`、`mobile-reader-test-host` 和 `chimera_ios_port_probe` 同时成立时编译。`build.rs` 只向 rustc 声明该 cfg 名称。仅下面的 `--port` 命令将它传给最终静态库。常规双 feature 构建仍能独立链接动态库。产品工程复用 Swift 端口和适配器，由 ReadingFlow 接入真实主窗口。

从仓库根目录执行。隔离工作树已复制同版 `app/bridge/dist/_chimera/bridge.js` 时可设置 `CHIMERA_REUSE_BRIDGE=1`，否则脚本照常构建本树 bridge。

```sh
source ~/.local/share/chimera/dev-env/ios.sh
out="$(mktemp -d)"
tools/mobile-ios/reader/verify.sh "$out" --port
```

用本次专用设备的 `device_open` 返回的绑定命令安装、打开 `io.github.rene.chimera.debug.portprobe`。启动后自动运行，等到显示「PASS · 重建可读」后取快照，再按当次快照引用点击「断开窗口并退出」。等到「PASS · 已撤销并退出」后保存截图，最后用绑定命令 `close`。若显示 FAIL，标签会指出失败步骤和已通过的断言数。

### 接入与回收

- [验收入口](../../../app/src-tauri/src/protocol/mobile/runtime/native/ios/probe.rs)只从当前 `PortProbe.app/ReaderFixtures` 读取 `anchors.chm`，在后台核对文件类型、大小和全部字节。用这些字节构造 Book，调用 `Session::new` 并在传给 Runtime 的同一个 Sessions 中登记。测试应用不接收文件名，不启动 TestHost，不注册 IPC。默认移动主窗口的内容协议仍关闭。
- 后续宿主从 UIKit 主线程用自己的 `Arc<Sessions>` 调用 `ios::start`。经 `ios::with_host` 进入原来的 mount、update、poll、unmount。窗口操作的代次由宿主提供。验收中只有 [ProbeWindow](PortProbe/Window.swift) 负责发起窗口请求，等待 mount 和 unmount 回执在后台完成。
- [Swift 端口](../../../app/src-tauri/ios/ReaderPort/ReaderPort.swift)沿用 ReaderAdapter 的独立 world、主帧和 URL 校验。原始绑定按值传递，只有 Init 和 Post 的 text 送入固定函数。启动信号用 Rust 的 ios_boot 校验，随后原文进入 receive，未启用旧样例的 ReaderWire 序号。加载器记录交付的 HTML 200，导航响应一次性消费对应记录，再把实际响应 URL 交给 Rust。Rebind 成功才更换 Source，拒收后按上次接受的身份销毁。
- [资源适配](../../../app/src-tauri/src/protocol/mobile/runtime/native/ios/resources.rs)仅持弱流和通知接收端。每次请求有独立编号，按绑定一起复核。后台限时等通知，主线程领取头和原始字节。WebKit stop 先摘除任务再取消，交接期间的释放延至返回后。旧票据不能交付给新视图。
- Prepare 只测量，回调携带原绑定和序号。Apply 同步复测并应用遮罩、命中和辅助功能状态。重叠遮罩按矩形逐次扣除，不缩小内部滚动视口。Hide 同步停用。原生移除处理器、脚本、代理和视图后，下一轮主队列才确认 destroyed。独立时钟每 25 毫秒驱动 tick。窗口断开时后台 clear 撤销，等待移除确认后在主线程 shutdown，后台 join 返回后才允许重建。

### 专用模拟器结果

2026-12-15，iPad Pro 11 (M5)，iPadOS 27.2，Xcode 27.2。最终调试包 4 份资源与源文件一致。重建可读时通过 44 项，断开后共 46 项。7 个视图实例全部移除，7 次正文导航响应，15 次布局提交，2 次后台退出。截图、快照与构建证据位于主仓忽略目录 `target/wp4-evidence/ios-port/`。

- 实际 WKWebView 完成握手、首页揭页、换页、带转义查询的章节定位和卸载取位。覆盖失焦、恢复、隐藏、交叠遮罩命中、旧回调、重建及运行中清空窗口。无视图且暂停轮询时，独立 tick 仍结算返回超时，保存回执另行验证。
- 直接调用同一 Swift 资源端口验证 PNG 的 Range 206，783 字节分 512 和 271 字节领取，再验证 EOF、取消、换页时旧头与旧流失效。未观察 WebKit 自动发起 Range。
- Swift 验收子类注入部分初始化后拒收、实测地址不符、换绑拒收及延迟移除确认。延迟确认期间卸载在约一秒后失败，新挂载仍被拒绝，迟到确认后可重建。设备端验证了主动断开路径，未强制系统杀进程或触发真实场景断连。
- 旧 `ReaderProbe` 和 `CHMProbe` 完成构建及资源比对，Swift 信封测试 44 项通过。本轮未启动旧包。ARM64 真机目标仅构建和 Clippy，未在物理设备、iOS 17 或产品主窗口验收。
