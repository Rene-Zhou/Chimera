# Tauri 外壳安全设计

## 请求归属与撤销

主界面通过 `open_book` 打开一个本地文件。Rust 计算 BookId，并为每次打开生成独立的 256 位随机地址凭证。协议地址为 `chm://<book-id>/<凭证>/<path>`，Windows 和 Android 映射为 `http://chm.localhost/<book-id>/<凭证>/<path>`。BookId 可以公开。凭证只交给对应的主界面标签，书页能读到自己的地址。主界面不得把其他标签的地址或凭证经消息、DOM 可见数据、链接或日志传给任何内容页。

Tauri 提供可信的 WebView 标签，但没有可靠的请求发起 frame 标识。处理器校验 WebView 标签、URL 中的完整 BookId 和地址凭证，并只向该记录绑定的 `ContentService` 转发书内路径。请求头只用于读取 Range。即使两本书同时打开，去掉凭证、用 A 的凭证请求 B、修改 BookId 或伪造请求头，均无法取得 B 的内容。凭证是持有者凭证，必须保持跨标签保密。拒绝响应没有重定向、CORS 放行或书页内容。所有协议响应禁止缓存，文档与 iframe 均采用 `no-referrer`。关闭标签时，主界面移除 iframe 并调用 `close_session`。队列中的请求在读取前和交付响应前都检查登记。已交付的响应随 iframe 移除而丢弃。主界面重载时也清空登记。固定数量的工作线程执行读取和改写，队列满时返回 503。

## WebView 和 IPC

正文 iframe 的 sandbox 值恰为 `allow-scripts`。浏览器给文档分配不透明 origin，隔离 DOM、存储和父界面，禁止弹窗、表单、下载和顶层导航。内容 CSP 仅允许当前会话的资源地址以及必要的 data/blob 资源，禁止 fetch/XHR、对象与表单。应用 WebView 的导航回调拒绝站外导航，并拒绝新窗口。外链命令只接受 http、https 或 mailto，且须由应用界面确认后才能调用。

Tauri ACL 只启用本地 `main` WebView 的应用命令。因为 Linux 和 Android 的 Tauri IPC 可能无法区分 iframe 与主页面，Rust 的入口额外要求进程随机生成的授权值。初始化脚本只在地址匹配且 `window === window.top` 的应用文档中封装该值。正文 URL、消息端口和内容脚本均不持有 IPC 授权值。插件只由 Rust 调用，前端 capabilities 不授予插件权限。

| 平台 | 边界与验证 |
| --- | --- |
| macOS WKWebView | 正文使用 `chm://`，应用使用 `tauri://localhost`。用本机 WebView 冒烟验证实际 IPC 拒绝、正文脚本执行和协议回调。 |
| Windows WebView2 | 正文使用共享的 `http://chm.localhost`。BookId 及凭证仍逐请求校验，不透明 origin 阻止同 host 的 DOM 与存储共享。Wry 的导航回调在 WebView2 上接入顶层导航事件，子框架的站外导航还须在实机验证 CSP 和 sandbox 的拦截行为。 |
| Linux WebKitGTK | 正文使用 `chm://`。IPC 授权值独立于 Tauri 报告的 frame 来源。与 Windows 一样，在本机 WebView 执行冒烟程序。 |
| Android | URL 采用与 Windows 相同的映射。初始化脚本的顶层和应用地址检查独立于平台的注入范围。移动端应用和 SAF 文件接入由第 4 阶段验证。 |

## 提议给 WP2.3 / WP2.4 的握手调整

不透明 origin 序列化为 `"null"`。父界面应向刚触发 load 的 iframe 的 `contentWindow` 发送 hello，使用 `targetOrigin = "*"` 并转移新端口。内容侧仍检查 `event.source === window.parent`、父界面 origin 和结构。主界面把端口绑定到 iframe 元素、加载代次和 Rust 登记的 BookId，导航或删除 iframe 时立即销毁旧端口。只发送端口及随机握手 ID，且依然逐条校验端口消息。握手 ID 与 URL 凭证、IPC 授权值互相独立。正因 hello 可能到达 iframe 导航后的文档，端口不证明文档地址或消息的用户意图，外链与跨书操作始终走主界面的授权规则。请同时把协议文档的地址匹配从 origin 扩展成完整的会话地址前缀。
