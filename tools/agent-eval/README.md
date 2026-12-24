# 内置问答集成验收

## macOS 调试宿主与 11 个预设

按 [开发环境](../../docs/DEV_ENV.md) 安装工具，使用 Node 26 和 pnpm 11。在仓库根目录退出其他桌面 Chimera 实例后运行。脚本要写普通前端构建目录，请与使用该目录的 Playwright 测试串行执行。

```sh
pnpm install --frozen-lockfile
CHIMERA_UI_PORT=4373 node tools/agent-eval/run.mjs
```

[run.mjs](run.mjs) 先执行含类型检查的普通构建，再用 Vite 插件将 [走查入口](desktop.js) 和 IPC 计数器加到临时资源。Cargo 默认使用独立临时目标目录。多次复跑可将 `CHIMERA_EVAL_TARGET` 指向专用临时目录复用编译缓存，勿与普通构建共用。调试程序只打开仓库的 A 层 basic-utf8.chm。HOME、状态、缓存均在临时目录内。主窗口核对临时库的随机标记和样本 BookId。独立设置窗口核对本次回环服务的随机端口，点击「启用问答」。主窗口等配置同步并显示输入框后才继续。

逐项读取 [预设](../../app/ui/src/agent/presets.ts)，保存时仅将 origin 改为本机 HTTP 回环地址，保留路径前缀、协议和模型。每次都由 Rust 为新建提供方分配独立编号。无需 Key，服务拒绝鉴权头。测试使用原有界面、动态加载的 SDK、真实 IPC 和 Rust 代理。插件只统计每个请求收到非空数据的轮询次数，不替换 fetch，也不改动 IPC 返回值。

[服务端](server.mjs) 复用[三种 SSE 样本](../../app/ui/tests/agent/fixtures.ts)，核对请求方法、路径、模型、流式标记、Messages 版本头及两次工具结果。每个预设先 read，再 cite，最后分两次写入正文。主窗口检查工具顺序、最终回答、引用编号、书和页。每条通过记录的 polls 分别对应三个 POST，第三项至少为 2。第 34 次请求只发送前半句，收到数据后点击停止，要求运行时报告取消且服务端观察到连接提前关闭。成功输出 `PASS 11/11`。锁屏时 WebKit 可能暂停动画帧，分块计数只证明传输，逐帧显示及窗口焦点需另行观察。

## 移动端模拟服务

每台设备各启动一次下列命令。服务绑定 127.0.0.1，按 Qwen 新加坡预设接收一轮问答和一次取消。每次重测先退出旧服务，清空计数。

```sh
node tools/agent-eval/server.mjs 39461
```

1. 使用独立模拟器和完整调试应用，只加载上面同一份合成书。移动端忽略 CHIMERA_STATE_DIR，请隔离书库与历史。iOS 模拟器须有读取自己钥匙串的应用标识。Android 模拟器使用 `adb -s "$SERIAL" reverse tcp:39461 tcp:39461`，结束后用 `adb -s "$SERIAL" reverse --remove tcp:39461` 移除。
2. 选择 Qwen 新加坡，地址为 `http://127.0.0.1:39461/compatible-mode/v1`，无需 Key。打开 Signal Station 默认页，问答选本书并附上当前页，使用默认的发送确认设置。
3. 发送 `What controls the beacon?`。应显示阅读、核对引文、前半句，约 4 秒后出现完整回答和 Beacon 引用 1。若另行启用了发送确认，每轮按实际提示确认。
4. 在同一会话发送 `Stop this answer`，看到前半句后点停止。核对界面显示已停止，服务输出「客户端已断流」。本测试不覆盖真实云服务、模型可用性或凭据写入。
5. 书页隔离单独使用 [network.sh](../mobile-reader-host/README.md#完整应用的书页网络验收) 构建及计量。不要用问答服务请求数代替书页探针的 TCP 和 UDP 计数。
