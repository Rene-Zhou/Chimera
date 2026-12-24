// 在内存中模拟界面的动态导入，不修改主入口；首屏只统计静态可达的 JS。
import { gzipSync } from "node:zlib";
import { build } from "vite";

for (const probe of [false, true]) {
  const { output } = await build({
    logLevel: "error",
    build: { write: false },
    plugins: probe ? [{
      name: "measure-agent",
      transform(code, id) {
        if (id.endsWith("/src/main.tsx")) {
          return code + '\nwindow.loadAgent = () => import("./agent/runtime");';
        }
      },
    }] : [],
  });
  const scripts = output.filter(chunk => chunk.type === "chunk");
  const initial = new Set();
  function visit(chunk) {
    if (initial.has(chunk)) return;
    initial.add(chunk);
    for (const path of chunk.imports) visit(scripts.find(c => c.fileName === path));
  }
  visit(scripts.find(c => c.isEntry));
  const lazy = scripts.filter(c => !initial.has(c));
  if (probe && !lazy.some(c => Object.keys(c.modules).some(id => id.includes("/ai/dist/")))) {
    throw Error("未定位到按需加载的 SDK");
  }
  if ([...initial].some(c => Object.keys(c.modules).some(id => /\/(?:@ai-sdk|ai|zod)\//.test(id)))) {
    throw Error("SDK 进入首屏包");
  }
  function total(chunks) {
    let bytes = 0, gzip = 0;
    for (const c of chunks) {
      bytes += Buffer.byteLength(c.code);
      gzip += gzipSync(c.code).length;
    }
    return { bytes, gzip };
  }
  console.log(probe ? "模拟界面动态导入" : "当前入口", { initial: total(initial), lazy: total(lazy) });
}
