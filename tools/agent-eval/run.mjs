// macOS 真实调试宿主。Vite 仅在本进程的临时资源中附加验收入口。
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as delay } from "node:timers/promises";
import { createRequire } from "node:module";
import { PRESETS } from "../../app/ui/src/agent/presets.ts";
import { listen, sampleBook } from "./server.mjs";

process.chdir(resolve(import.meta.dirname, "../.."));
if (process.platform !== "darwin") throw Error("独立设置窗口验收需要 macOS");
const { build } = await import(createRequire(resolve("app/ui/package.json")).resolve("vite"));
const root = mkdtempSync(join(tmpdir(), "chimera-agent-"));
const guard = randomUUID();
const fixture = resolve("fixtures/chm-built/chmcmd/basic-utf8.chm");

const dist = join(root, "dist");
const mock = await listen(PRESETS);
let child;
let db;
try {
  if (PRESETS.length !== 11 || new Set(PRESETS.map(p => p.id)).size !== 11) throw Error("预设表有变化");
  execFileSync("pnpm", ["build"], { stdio: "inherit" });
  await build({
    root: resolve("app/ui"),
    build: { outDir: dist },
    define: {
      __ORIGIN__: JSON.stringify("http://127.0.0.1:" + mock.port),
      __GUARD__: JSON.stringify(guard),
      __BOOK__: JSON.stringify(sampleBook),
    },
    plugins: [{
      name: "agent-eval", enforce: "pre",
      transform(code, id) {
        // 只统计真实 IPC 返回的非空块。内容、完成标志及错误不作任何改动。
        if (id === resolve("app/ipc/agent.ts")) {
          const call = "return await invoke(command, args[0]);";
          if (!code.includes(call)) throw Error("找不到 IPC 计数位置");
          return code.replace(call, `
            const result = await invoke(command, args[0]);
            if (command === "ai_fetch_poll" && result.data) {
              window.dispatchEvent(new CustomEvent("agent-data", { detail: args[0].requestId }));
            }
            return result;
          `);
        }
        if (id === resolve("app/ui/src/main.tsx")) {
          return code + '\nvoid import("../../../tools/agent-eval/desktop.js");';
        }
      },
    }],
  });
  const env = { ...process.env, TAURI_CONFIG: JSON.stringify({ build: { frontendDist: dist } }) };
  const target = process.env.CHIMERA_EVAL_TARGET ? resolve(process.env.CHIMERA_EVAL_TARGET) : join(root, "target");
  execFileSync("cargo", ["build", "--locked", "-p", "chimera-app", "--target-dir", target], { env, stdio: "inherit" });
  const names = execFileSync("ps", ["-axo", "comm="], { encoding: "utf8" }).split("\n");
  if (names.some(n => !n.includes("/CoreSimulator/Devices/") && /^(chimera-app|chimera|chimeraapp)$/i.test(basename(n.trim())))) throw Error("已有 Chimera 实例");
  const home = join(root, "home");
  mkdirSync(home);
  const state = join(root, "state");
  child = spawn(join(target, "debug/chimera-app"), [fixture], {
    cwd: root, stdio: "ignore", env: {
      HOME: home, CFFIXED_USER_HOME: home, TMPDIR: root, PATH: "/usr/bin:/bin",
      CHIMERA_STATE_DIR: state, CHIMERA_CACHE_DIR: join(root, "cache"),
    },
  });
  console.log("PID", child.pid);
  const path = join(state, "store.sqlite");
  let last;
  let reported = 0;
  let initialized = false;
  const end = Date.now() + 150000;
  while (Date.now() < end) {
    await delay(50);
    if (child.exitCode !== null || child.signalCode) throw Error("应用提前退出");
    if (!existsSync(path)) continue;
    db ??= new DatabaseSync(path, { timeout: 3000 });
    if (!initialized) {
      if (!db.prepare("SELECT 1 FROM sqlite_master WHERE name='settings'").get()) continue;
      db.prepare(`INSERT INTO settings(id,data) VALUES(1,json_object('dev.agent.guard',?))
      ON CONFLICT(id) DO UPDATE SET data=json_patch(data,excluded.data)
      WHERE json_extract(data,'$."dev.agent.guard"') IS NULL`).run(guard);
      initialized = true;
    }
    const data = JSON.parse(db.prepare("SELECT data FROM settings WHERE id=1").get().data);
    const result = data["dev.agent.status"];
    if (!result || result === last) continue;
    const passed = data["dev.agent.passed"] ?? [];
    while (reported < passed.length) {
      const { id, counts } = passed[reported];
      if (PRESETS[reported]?.id !== id) throw Error("预设顺序错误");
      console.log("pass", id, "polls", counts);
      reported++;
    }
    if (result === "preferences" || result === "cancelled") console.log(result);
    last = result;
    if (result.startsWith("FAIL")) throw Error(result);
    if (result === "cancelled") break;
  }
  for (let i = 0; i < 50 && !mock.passed(); i++) await delay(50);
  if (last !== "cancelled" || reported !== PRESETS.length || !mock.passed()) throw Error("问答或取消未完成");
  console.log("PASS 11/11，独立设置同步，取消断流");
} finally {
  db?.close();
  if (child?.pid && child.exitCode === null && !child.signalCode) {
    const exited = new Promise(resolve => child.once("exit", resolve));
    child.kill();
    await exited;
  }
  mock.close();
  rmSync(root, { recursive: true, force: true });
}
