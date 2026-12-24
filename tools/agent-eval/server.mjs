// 只绑定回环。不输出请求、原文、响应或头。复用浏览器测试的三套 SSE 线格式。
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { setTimeout as delay } from "node:timers/promises";
import { PRESETS } from "../../app/ui/src/agent/presets.ts";
import { sse } from "../../app/ui/tests/agent/fixtures.ts";

/** 仓库合成书 basic-utf8.chm 的 BookId。 */
export const sampleBook = "44f1b5a8f61208d14e7529651a1ed474f64e879aefe1785a0bf62087a1510279";
const target = { book: sampleBook, path: "/beacon.htm" };
const exact = "A brass shutter controls the hilltop beacon.";
const prefix = "The beacon is controlled";
const suffix = " by a brass shutter.[^1]";
const turns = [{ name: "read", args: target }, { name: "cite", args: { ...target, exact } }];
const endpointPath = { responses: "/responses", messages: "/messages", chat: "/chat/completions" };

// 两个文本事件间故意延迟。主窗口须从多次轮询取得数据。
function splitText(kind) {
  const lines = sse(kind, 3, prefix).split("\r\n\r\n");
  const index = lines.findIndex(line => line.includes(prefix));
  assert(index >= 0);
  const first = lines.slice(0, index + 1).join("\r\n\r\n") + "\r\n\r\n";
  const rest = [lines[index].replace(prefix, suffix), ...lines.slice(index + 1)]
    .join("\r\n\r\n").replace(prefix, prefix + suffix);
  return [first, rest];
}

/** 每次服务只接受指定顺序的预设和最后一次未完成的取消请求。 */
export async function listen(presets, port = 0) {
  assert(presets.length > 0);
  let count = 0;
  let cancelled = false;
  let failed = false;
  const server = createServer(async (req, res) => {
    try {
      const preset = presets[Math.min(Math.floor(count / 3), presets.length - 1)];
      const { endpoint, model, baseUrl, id } = preset;
      const cancel = count === presets.length * 3;
      const step = count % 3;
      assert(count <= presets.length * 3);
      assert(req.method === "POST" && !("authorization" in req.headers) && !("x-api-key" in req.headers));
      assert(req.url === new URL(baseUrl).pathname.replace(/\/$/, "") + endpointPath[endpoint]);
      if (endpoint === "messages") assert(req.headers["anthropic-version"] === "2023-06-01");
      let raw = "";
      req.setEncoding("utf8");
      for await (const chunk of req) {
        raw += chunk;
        assert(raw.length <= 2 * 1024 * 1024);
      }
      const body = JSON.parse(raw);
      assert(body.model === model && body.stream === true);
      const messages = endpoint === "responses" ? body.input : body.messages;
      assert(Array.isArray(messages) && messages.length);
      const result = JSON.stringify(messages.at(-1));
      if (!cancel && step === 1) assert(result.includes(exact));
      if (!cancel && step === 2) assert(result.includes(JSON.stringify('"number":1').slice(1, -1)));
      count++;
      res.writeHead(200, { "Content-Type": "text/event-stream" });
      if (!cancel && step < 2) {
        res.end(sse(endpoint, step + 1, turns[step]));
        return;
      }
      const [first, rest] = splitText(endpoint);
      res.write(first);
      if (cancel) {
        console.log(id, "等待中止");
        res.once("close", () => {
          cancelled = !res.writableEnded;
          if (cancelled) console.log(id, "客户端已断流");
        });
        return;
      }
      await delay(port ? 4000 : 160);
      res.end(rest);
      console.log(id, endpoint, "3 POST");
    } catch {
      failed = true;
      console.error("协议检查失败，第", count + 1, "次请求");
      res.writeHead(400).end();
    }
  });
  await new Promise((resolve, reject) => server.once("error", reject).listen(port, "127.0.0.1", resolve));
  return {
    port: server.address().port,
    passed: () => !failed && count === 3 * presets.length + 1 && cancelled,
    close() { server.close(); server.closeAllConnections(); },
  };
}

if (import.meta.main) {
  const port = Number(process.argv[2] ?? 39461);
  assert(Number.isInteger(port) && port > 0 && port <= 65535);
  const service = await listen(PRESETS.filter(p => p.id === "qwen"), port);
  console.log("移动验收端口", service.port);
}
