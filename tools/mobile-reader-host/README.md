# 公开合成书的移动阅读测试宿主

要通过实际应用的书库和系统选择器阅读，请使用[独立移动调试包](READING_FLOW.md)。下文的测试库与该包分开构建。

`chimera_app_lib::mobile_reader_test_host` 仅在显式启用 `mobile-reader-test-host` 时导出，供后续独立原生测试工程的 Rust 适配层链接。移动端 Tauri 主窗口继续禁用内容协议、导航和会话打开。测试库没有 C ABI、JNI、IPC、原生视图或产品入口。平台接入仍须分别评审和实测，参见[隔离方案](../../app/src-tauri/SECURITY.md)与[固定父页协议](../../app/mobile-reader/README.md)。

## 构建与样本

在仓库根目录使用同一版本预先构建的 `app/bridge/dist/_chimera/bridge.js`。现有应用构建脚本将它嵌入库，文件缺失或为空时 `TestHost::start` 返回 `MissingBridge`。显式联调测试会核对实际交付的脚本与该构建产物逐字节一致。

```sh
test -s app/bridge/dist/_chimera/bridge.js
cargo build -p chimera-app --lib --features mobile-reader-test-host
cargo test -p chimera-app --lib --features mobile-reader-test-host protocol::
cargo test -p chimera-app --doc --features mobile-reader-test-host
cargo clippy -p chimera-app --lib --tests --features mobile-reader-test-host -- -D warnings
```

可信 Rust 测试程序向 `TestHost::start(platform, root)` 提供测试包的只读目录。将下列所需的 CHM 按原文件名平铺，整个会话期间保持只读。Swift、Kotlin 和书页均不能提供路径或任意文件。Rust 在解析前核对固定文件名、普通文件、大小和全部字节，在解析后复核 BookId。通过 `FileSource`、`Book::from_source`、共享会话构造和 `ContentService` 读取真实 CHM，不登记产品书库。

| Fixture | 相对仓库根目录的文件 | 建议验证 |
| --- | --- | --- |
| BasicUtf8 | `fixtures/chm-built/chmcmd/basic-utf8.chm` | 默认页、目录与同书换页 |
| Anchors | `fixtures/chm-built/chmcmd/anchors.chm` | 目录锚点、图片与取消 |
| PathTolerance | `fixtures/chm-built/chmcmd/path-tolerance.chm` | 大小写、空格、空查询与无查询 |
| CrossBookA、CrossBookB | `fixtures/chm-built/chmcmd/cross-book-a.chm`、`cross-book-b.chm` | 撤销、切书、旧凭证拒绝 |
| ReaderCss | `tools/mobile-reader-host/fixtures/reader-css/reader-css.chm` | 外部 CSS、图片、Range、带 query 和 fragment 的目录 |

新增样本的 [expected.json](fixtures/reader-css/expected.json) 与工程一同保存，`tall.png` 复用公开的 `anchors` 图片。用 Free Pascal 3.2.2 的 `chmcmd` 在该工程目录重建。

```sh
cd tools/mobile-reader-host/fixtures/reader-css
chmcmd --no-html-scan reader-css.hhp
```

编译时间会改变 CHM 字节和 BookId。重建后应使用同一份产物重新编译测试库并更新设备测试包。其他样本的复现方法见[合成工程说明](../build-fixtures/README.md)。

## 绑定和换页

1. 设备侧创建独立、隐藏、仅使用包内资源的系统 WebView。在后台打开测试宿主，`open(Fixture)` 返回逻辑会话、BookId、书名与按先序排列的目录。宿主只保留一个活动视图。原生适配层保存会话、绑定和请求对象，向平台暴露私有句柄，禁止向 WebView 传入句柄或任意调用入口。
2. `mount(&opened)` 绑定默认页。原生将返回的 `bind` 和 `prefix` 交给固定父页一次性 `init`。核对 `attached` 后才下发 `load`，其 `doc` 为 `page.binding.doc()`，`url` 为 `page.url`。独立随机的 `bind` 与 URL 凭证分开。上下行各自核对视图对象、精确父页、绑定、递增的 `seq` 和文档身份。
3. 宿主换页或主动重载用 `navigate(previous, href)`。传目录生成的 URL 或本次会话的完整目标，保留原始转义、空查询和锚点。成功后旧任务全部撤销，先替换原生持有的绑定，再下发新的 `load`。旧实例的迟到回调不得套用新绑定。无效地址不会推进代次。
4. 固定父页的同一 iframe 自行重载时，核对其 `state(loading)` 中的 `doc` 和 `load`，调用 `iframe_reload(previous, load)`。原生先隐藏并停用旧端口的数据，换绑后再核对新 `ready.path` 与 `ready.query`。逐字区分缺失、null、空串和非空查询。只有目标获授权才发送对应 `doc` 和 `load` 的 `confirm`，不重放旧定位。收到加载事件之前可能已有资源请求，身份不能确定时取消并重建，不能凭 URL 猜测归属。

| 事件 | doc | load | 原生动作 |
| --- | --- | --- | --- |
| 初次挂载并下发 load | 1 | 1 | 记录首次加载的预期身份，首次 iframe load 事件无需再推进 |
| 宿主主动换页或重载 | 加 1 | 回到 1 | navigate，替换 iframe |
| 同一 iframe 自行重载或导航 | 不变 | 只接受紧接的下一次 | iframe_reload，撤销旧资源请求，不再下发 load |
| 重新挂载 | 回到 1 | 回到 1 | 使用新视图实例和新 bind |

## 资源领取与释放

- 在原生实例内串行登记 `submit(binding, number, method, uri, range)`。同一加载内编号严格递增，不复用。输入为方法、未经解码的完整 URI、可选单段 Range，长度分别最多 16 字节、前缀加 16 KiB、128 字节。适配层先限长，异步使用前复制。不传其他头、文件名、授权值或回调地址。
- 拒绝时直接按 `Err(Head)` 的状态和响应头构造空响应，没有句柄。接受时保存 `Pending` 和可复制的 `ticket`。只有非 UI 线程可在限时内调用 `wait_ready`。收到通知后，在交付处调用 `claim_head(ticket)` 一次。未领取即被撤销时按空 403 处理，已停止的任务不再回调。
- 复核任务仍有效后交付状态码和全部响应头。GET 对非空缓冲调用 `read_chunk`，每次最多 64 KiB。`Pending` 表示在后台等待下一次通知后重试。`Ready(n)` 只交付前 n 字节，`Ready(0)` 才是 EOF。HEAD 只交付响应头。HTML 与 CSS 完整改写，图片支持 200、206、416。保留 Content-Length、Content-Range、Accept-Ranges 与全部隔离头。
- Rust 在领取时复核绑定。原生将失效通知与每次实际发送串行化，不能把后台就绪或排入 UI 队列当成交付。超时、停止、读取中断均 `cancel(ticket)`。连接断开或读到 None 时中止，已发过头的流不能再换状态码或伪装成 EOF。正常结束或关闭流时 `release(ticket)`。取消和释放幂等。单个视图最多 32 个槽，保留数据预算 16 MiB，平台按需拉取，避免整份缓存或经 JSON 传输正文。

### Swift

使用独立的非持久 WKWebView、离线规则和仅主帧的独立 WKContentWorld。固定顶层 `chimera-reader://localhost/index.html` 与样式由原生包提供，`reader.js` 注入独立世界。收到该世界主帧的 `boot` 后才发 `init`。仅当前绑定的 `chm://localhost/` 资源交给 Rust。主线程按 WKURLSchemeTask 对象登记、领取、逐次复核并发送 HTTPURLResponse、数据和完成。stop 同步移除任务再取消，不再回调。后台只等待就绪，不预取头或整份正文。

### Kotlin

独立 WebView 禁止网络、文件和 content 访问。固定顶层 `http://reader.localhost/index.html` 及其脚本、样式由包内提供。页面完成且尚无 iframe 时，通过精确 origin 的 postWebMessage 一次性交付原生端口与 `init`。只在本视图的 shouldInterceptRequest 中把 `http://chm.localhost/` 当前绑定资源交给 Rust。非 UI 线程限时等头，分开设置 MIME、字符集、状态、非空原因短语和响应头。InputStream 按需分段读取，close 释放。等头超时取消并返回本地空 503，拒绝时不得返回 null 或回退网络。

## 撤销与重建

卸载时先隐藏、停止新请求并限时收取位置，关闭端口，`unmount(binding)` 撤销当前加载，再销毁视图。切书重新挂载，逻辑会话不再使用时 `close(&opened)`。窗口重载调用 `clear()` 撤销所有会话。退出或重建服务时调用 `shutdown()`，在后台 join 完成后再启动替代宿主。按合成书枚举重新打开并复核 BookId，只用新前缀和已核对的位置、原始查询恢复。内容 URL、响应头、凭证、端口和握手值不写入日志或持久化。

桌面 Rust 检查只覆盖库链接和两种平台的资源策略。私有 C/JNI 适配层、设备离线策略、消息信道、实际任务竞态和进程重建仍待原生工作包验证。

## 完整应用的书页网络验收

在仓库根目录按 [DEV_ENV](../../docs/DEV_ENV.md) 准备工具链与依赖。每端用单独的模拟器，安装会替换同标识的调试包。验收构建启用 `reader-network-smoke`，使用完整 UI、内存书库、真实问答设置命令、真实书页协议和原生视图。它只登记 [network.chm](fixtures/network/network.chm) 这一份合成书，不经系统选书器。修改样本后在该目录运行 `chmcmd network.hhp` 一并提交产物。

| 平台 | 构建 | 验收输出 |
| --- | --- | --- |
| Android | `bash tools/mobile-reader-host/network.sh build-android` | `bash tools/mobile-reader-host/network.sh android "$SERIAL"` |
| iOS | `bash tools/mobile-reader-host/network.sh build-ios` | `bash tools/mobile-reader-host/network.sh ios "$UDID"` |
| 桌面 | `pnpm build` | `cargo run -p chimera-app --features reader-network-smoke`，再用 `python3 tools/mobile-reader-host/check-network.py desktop` 检查本次标准输出 |

移动端在构建与验收之间安装刚生成的完整 APK 或模拟器归档内的 Chimera.app。先运行表中的验收命令，脚本会记录旧报告时间。看到等候提示后，用 T3 的 device_list、device_open 和返回的绑定命令执行 `open io.github.rene.chimera.debug`。界面从 off 进入 on 并显示完整结论，脚本只接受 60 秒内更新的报告。任何启动失败、崩溃或超时都算失败，不能沿用前一次日志。验收后恢复普通包。独立 reader、chm、runtime 宿主没有网络权限，不能替代本项。

每轮监听设备 127.0.0.1 的两个随机端口，先分别用原生 TCP 与 UDP 验证收包和来源，再打开合成书。每轮约 7 秒。两轮分别关闭、开启问答，不添加提供方或密钥。测试通过要求两次问答状态复核成功、脚本完成且两轮收包均为零。旧页面兼容对照覆盖内联处理器、eval 和 document.write。输出的 checks 顺序为正文、同步空框架、嵌套、document.open/write、弹窗、Worker、同书子页、srcdoc、blob、data、javascript。closed 表示接口不可用，denied 表示操作被拒绝，silent 仅表示观察期内没有回执。TCP 为接受的连接数，UDP 为数据报数。本测试不统计 DNS、未完成连接或其他端口的包。
