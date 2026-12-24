import { expect, test } from "@playwright/test";
import { readFileSync } from "node:fs";

const offline = readFileSync(new URL("../offline.js", import.meta.url), "utf8");

// 补充原生验收。使用封闭路由，让嵌套页和主动替换的文档确实执行首段脚本。
test("嵌套页与 document.open 后保留限制和旧式脚本能力", async ({ page, browserName }) => {
  await page.addInitScript({ content: offline });
  const policy = "default-src http://127.0.0.1/ 'unsafe-inline' 'unsafe-eval'; worker-src 'none'; " +
    (browserName === "chromium" ? "require-trusted-types-for 'script'; trusted-types default" : "");
  await page.route("**/*", async route => {
    const { pathname } = new URL(route.request().url());
    if (pathname === "/") {
      return route.fulfill({ contentType: "text/html", body: `<body>
        <script>
          window.addEventListener("message", event => {
            const output = document.createElement("p");
            output.textContent = event.data;
            document.body.append(output);
          });
        </script>
        <iframe sandbox="allow-scripts" src="/outer"></iframe>` });
    }
    if (pathname !== "/outer" && pathname !== "/inner") return route.abort();
    const probe = (label: string) => `<script>
      (() => {
        const blocked = ["RTCPeerConnection", "webkitRTCPeerConnection", "mozRTCPeerConnection"]
          .every(name => {
            const d = Object.getOwnPropertyDescriptor(window, name);
            return d && !d.configurable && !d.writable && d.value === undefined;
          });
        if (blocked && !window.chimeraInvoke && eval("1+1") === 2)
          top.postMessage("${label}", "*");
      })();
    </script>`;
    const next = pathname === "/outer"
      ? '<iframe src="/inner"></iframe>'
      : `<script>
          addEventListener("load", () => setTimeout(() => {
            document.open();
            document.write(${JSON.stringify(probe("rewritten")).replaceAll("<", "\\u003c")});
            document.close();
          }, 0), { once: true });
        </script>`;
    await route.fulfill({
      headers: { "Content-Type": "text/html", "Content-Security-Policy": policy },
      body: `<body>${probe(pathname)}${next}`,
    });
  });
  await page.goto("http://127.0.0.1/");
  await expect(page.locator("p")).toHaveText(["/outer", "/inner", "rewritten"]);
});
