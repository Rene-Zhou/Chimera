# Chimera 书页桥接脚本

依赖和锁文件由仓库根的 pnpm workspace 统一管理。可在根目录执行以下命令。在 `app/bridge` 目录执行时，省略每条命令中的 `-C app/bridge` 即可。首次运行页面测试需安装两个浏览器。

```sh
pnpm install
pnpm -C app/bridge exec playwright install chromium webkit
pnpm -C app/bridge lint
pnpm -C app/bridge typecheck
pnpm -C app/bridge test
pnpm -C app/bridge build
```

`test` 先运行 Vitest，再构建脚本并运行 Playwright。页面测试使用合成书页和 A 层 anchors 样本，在进程内应答所有请求。大页用例要求从父页发出主题消息到第 10000 段前景色和背景色生效少于 1500 ms，包含端口传递和测试驱动轮询时间。

## 接入内容服务

- 在打包应用前构建，将单文件 IIFE `dist/_chimera/bridge.js` 作为应用资源嵌入。构建产物不入库。
- `chimera-content` 已在显式或隐式 head 的起始位置注入同步脚本。WP2.2 协议处理器应在查书内条目之前识别 `ServeOptions::bridge_script_url()` 对应的保留地址，以 JavaScript MIME 类型返回上述资源。保留地址为每本书的 `<origin_base>_chimera/bridge.js`，脚本从此地址推导书根。
- 触控板横滑由带有 `wheel: true` 的 swipe 消息逐帧上报，达到阈值时由外壳切页。end 只用于结束该轮滚动。
- 接到 ready 后可通过端口发送 theme。初次配色批次写入完成后，经原端口回传带请求号的 themeApplied。样式表追加到 documentElement 末尾。传入新 css 时替换旧样式，remap 为空时撤销颜色重映射，清空 css 且 remap 为空时一并撤销表格包裹。重映射也处理新增节点。深色方案下不读取纹理像素，统一隐藏背景图和渐变，图片与视频元素仅降亮度。
- 页内查找只标记前 5000 个命中，超出时 total 仍为 5000，在这些命中间循环。空 find 清除命中。reveal 和 find 共用一套命中标记。
- 消息长度按 UTF-16 码元计。标题至多 512，大纲至多 2000 条，每条文字至多 256，选区和引用正文至多 16384。id 或结构路径超过 1024 时省略该字段。协议要求大纲项携带 css，故跳过路径超限的大纲项。结构路径从 body 开始，保留浏览器自动插入的 tbody，跳过宽表格包裹器。

## 集成注意

- **WP2.2 / WP2.4 验收**须验证主界面 CSP 以 `frame-src` 将内容 iframe 限定在内容 origin。只有满足此前提，才能在 `sandbox="allow-scripts"` 产生不透明 origin 时，于 load 后向本次加载的 `contentWindow` 以 `"*"` 发送 hello 和端口。主界面应按本次加载绑定并撤销会话，逐条执行[协议](protocol.ts)的结构校验与授权。桥接脚本从不发送 BookId。
- **WP2.4** 按条目索引规范化 `ready.path`。它保留请求 URL 的原始大小写，CHM 路径大小写不敏感。导航时如立即关闭旧端口，可能收不到 pagehide 最后一次 position，需在切换前安排位置保存。
- 只有主界面直接承载的书页接管导航。嵌套 frameset 和 iframe 保留原生导航、开窗和表单行为，仍受 sandbox 及请求层限制。子框架的 `target="_top"` 和 `_parent` 可在后续由顶层书页代理。
- 点击与提交在 window 冒泡阶段处理，尊重页面已取消的事件。普通链接、中键、组合键及 window.open 交给主界面。放行 `javascript:` 链接，由浏览器决定能否执行。当前 Playwright 的不透明 sandbox 对照页中，WebKit 执行了脚本，Chromium 未执行。Chromium 也可能在产生 submit 事件前阻止表单提交，回归用例直接派发 submit 验证页面处理器。桥接脚本拦截未取消的提交和直接调用 submit，不传表单字段。
- 对 location 等脚本导航仅能在浏览器发出可取消的 Navigation API 事件时干预。不透明 origin 下可能没有此类事件。页面可以再次覆盖全局方法，仍须由外壳执行请求隔离和导航限制。
