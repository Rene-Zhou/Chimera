# Chimera 书页桥接脚本

在本目录使用 pnpm。锁文件随包维护，首次运行页面测试需安装两个浏览器。

```sh
pnpm install
pnpm exec playwright install chromium webkit
pnpm lint
pnpm typecheck
pnpm test
pnpm build
```

`test` 先运行 Vitest，再构建脚本并运行 Playwright。页面测试使用合成书页和 A 层 anchors 样本，在进程内应答所有请求。大页用例打印从父页发出主题消息到末段前景色和背景色生效的耗时，包含端口传递和测试驱动轮询时间。

## 接入内容服务

- 在打包应用前运行 `pnpm build`，将单文件 IIFE `dist/_chimera/bridge.js` 作为应用资源嵌入。构建产物不入库。
- `chimera-content` 已在显式或隐式 head 的起始位置注入同步脚本。WP2.2 协议处理器应在查书内条目之前识别 `ServeOptions::bridge_script_url()` 对应的保留地址，以 JavaScript MIME 类型返回上述资源。保留地址为每本书的 `<origin_base>_chimera/bridge.js`，脚本从此地址推导书根。
- 内容 iframe 使用 `sandbox="allow-scripts"` 时目标 origin 不透明。页面测试在 iframe 的 load 回调中向本次加载的 contentWindow 以 `"*"` 发送 hello 和一个端口。主界面应按本次加载绑定并撤销会话，逐条执行 [协议](protocol.ts) 的结构校验与授权。桥接脚本从不发送 BookId。
- 接到 ready 后可通过端口发送 theme。传入新 css 时替换旧样式，remap 为空时撤销颜色重映射。清空 css 且 remap 为空时一并撤销表格包裹。空 find 清除命中。reveal 和 find 共用一套命中标记，切换时会先还原上次的 DOM。

## 导航范围

链接点击、中键、组合键及 window.open 交给主界面。拦截表单提交事件及直接调用 submit，不传表单字段。对 location 等脚本导航仅能在浏览器发出可取消的 Navigation API 事件时干预。不透明 origin 下可能没有此类事件。页面可以再次覆盖全局方法，不能依赖桥接脚本阻止所有导航，仍须由外壳执行请求隔离和导航限制。
