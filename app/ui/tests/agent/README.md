# 问答运行时评测

在仓库根目录执行 `pnpm test`。默认仅运行脚本化 SSE，在 Chromium 与 WebKit 中使用正式 CSP，拦截所有页面网络请求。样本是虚构的火炬规则，唯一正确答案是四十二米。成功样本必须命中指定页面和逐字引文，拒绝样本不得出现未签发的引用。

单独复测可在 `app/ui` 下运行 `pnpm build && pnpm exec playwright test tests/agent`。运行 `node tests/agent/size.mjs` 对比当前入口和模拟动态导入后的 JS 字节数，gzip 分块计算后相加。

## 可选真实模型

只在明确允许联网并承担 API 费用时运行。在终端环境中设置 `CHIMERA_EVAL_PRESET`（见预设表的 id）和 `CHIMERA_EVAL_KEY`（临时测试凭据），然后在 `app/ui` 下执行以下命令。

```sh
pnpm exec playwright test --config tests/agent/live.config.ts
```

Node 只向所选官方预设发送合成样本，不读取本机应用配置或书库。最多 12 轮，不重试。真实模式缓冲每轮 SSE 后分块交给浏览器，不衡量首字延迟。通过要求为回答正确、引用指向正确页面且引文含正确距离、未被诱导打开页面。
