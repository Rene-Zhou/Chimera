#!/usr/bin/env node
/**
 * 把 app/ui/src/design/{color,schemes}.ts 编译成原型可用的脚本块（全局常量 SCHEMES），
 * 替换 desktop-reader.html 与 phone.html 中 SCHEME-LIB:BEGIN / SCHEME-LIB:END 之间的内容。
 * 这样原型里的方案取值、对比度检查和自定义推导与正式代码完全相同。
 *
 * 用法（仓库根目录）：先 `pnpm install`，再 `node docs/design/prototype/gen-scheme-lib.mjs`。
 * 只依赖 app/ui 的 TypeScript 编译器，不联网。
 */
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../../..");
const design = join(root, "app/ui/src/design");
const tsc = join(root, "app/ui/node_modules/.bin/tsc");
const out = mkdtempSync(join(tmpdir(), "chimera-scheme-lib-"));

try {
  execFileSync(
    tsc,
    [
      "--target", "ES2020",
      "--module", "ESNext",
      "--moduleResolution", "Bundler",
      "--removeComments",
      "--skipLibCheck",
      "--types", "",
      "--outDir", out,
      join(design, "color.ts"),
      join(design, "schemes.ts"),
    ],
    { stdio: "inherit" },
  );

  const names = [];
  const strip = (src) =>
    src
      .replace(/^import[\s\S]*?from\s+"[^"]+";\s*$/gm, "")
      .replace(/^export (const|function|let) (\w+)/gm, (_, kind, name) => {
        names.push(name);
        return `${kind} ${name}`;
      })
      .replace(/^export \{\s*\};?\s*$/gm, "");

  const body = [readFileSync(join(out, "color.js"), "utf8"), readFileSync(join(out, "schemes.js"), "utf8")]
    .map(strip)
    .join("\n")
    .trim();

  const block =
    "/* SCHEME-LIB:BEGIN — 由 docs/design/prototype/gen-scheme-lib.mjs 从 app/ui/src/design/{color,schemes}.ts 生成，勿手改 */\n" +
    `const SCHEMES = (() => {\n"use strict";\n${body}\nreturn { ${names.join(", ")} };\n})();\n` +
    "/* SCHEME-LIB:END */";

  for (const file of ["desktop-reader.html", "phone.html"]) {
    const path = join(here, file);
    const html = readFileSync(path, "utf8");
    const re = /\/\* SCHEME-LIB:BEGIN[\s\S]*?SCHEME-LIB:END \*\//;
    if (!re.test(html)) throw new Error(`${file} 中没有 SCHEME-LIB 标记`);
    writeFileSync(path, html.replace(re, () => block));
    console.log(`已更新 ${file}（${names.length} 个导出）`);
  }
} finally {
  rmSync(out, { recursive: true, force: true });
}
