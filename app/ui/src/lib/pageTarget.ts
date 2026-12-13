/**
 * 同一会话内页面地址的解析（书页链接、目录项、书签、历史）：交给 Rust `resolve_page_target`
 * 按书的编码解码、规范化，并按“精确匹配优先”解析到实际条目，返回条目的规范路径与可直接设为 iframe src 的地址。
 * 前端不再自行规范化书内路径；只做结构性的快速拒绝（跨会话前缀、`_chimera/`）与结果核对。
 *
 * 过渡：`resolve_page_target` 由 WP2.2c 提供。本次运行第一次调用时探测：命令不存在（internal / forbidden）
 * 时退回 WP2.4 评审过的前端解码（`legacy`），之后不再探测。WP2.2c 合入后退回路径不再触发，可以删除。
 */
import { errorCode, invokeCommand, type PageTarget } from "../ipc/client";
import { isReservedPath, MAX_LINK_BYTES, pageUrl } from "./paths";

export type { PageTarget };

export type ResolveResult = { ok: true; target: PageTarget } | { ok: false; code: string };

let mode: "unknown" | "rust" | "legacy" = "unknown";

/** 当前解析方式（测试与走查用）。 */
export function resolverMode() {
  return mode;
}

/** 测试用：重新探测。 */
export function resetResolver(next: "unknown" | "rust" | "legacy" = "unknown") {
  mode = next;
}

/** 文档身份：（规范路径，查询参数）。锚点不同仍是同一文档。 */
export function sameDocumentTarget(a: { path: string | null; query: string | null }, b: { path: string | null; query: string | null }): boolean {
  return a.path !== null && a.path === b.path && (a.query ?? null) === (b.query ?? null);
}

/** 内容地址的锚点之前部分。 */
function withoutHash(url: string): string {
  const i = url.indexOf("#");
  return i < 0 ? url : url.slice(0, i);
}

/** 核对 Rust 的结果：地址在本会话前缀之内，路径不在保留目录，长度在上限内。 */
function checked(target: PageTarget, contentBase: string): ResolveResult {
  if (typeof target.url !== "string" || !target.url.startsWith(contentBase) || typeof target.path !== "string" || !target.path.startsWith("/")) return { ok: false, code: "invalid_input" };
  if (isReservedPath(target.path) || isReservedPath("/" + withoutHash(target.url.slice(contentBase.length)))) return { ok: false, code: "forbidden" };
  if (new TextEncoder().encode(target.url.slice(contentBase.length)).length > MAX_LINK_BYTES) return { ok: false, code: "invalid_input" };
  return { ok: true, target };
}

/** WP2.4 的前端规则（过渡）：路径与锚点 → 地址。 */
function legacyResolve(contentBase: string, legacy: { path: string; fragment: string | null; url?: string } | null): ResolveResult {
  if (!legacy) return { ok: false, code: "invalid_input" };
  const url = legacy.url ?? pageUrl(contentBase, legacy.path, legacy.fragment);
  if (!url || !url.startsWith(contentBase)) return { ok: false, code: "invalid_input" };
  let query: string | null = null;
  try {
    const q = new URL(url).search;
    query = q ? q.slice(1) : null;
  } catch {
    return { ok: false, code: "invalid_input" };
  }
  return { ok: true, target: { path: legacy.path, query, fragment: legacy.fragment, url, exists: true } };
}

/**
 * 解析一个本会话内的地址。`legacy` 是退回前端规则时使用的路径与锚点（书页链接由 navigation.ts 解码，
 * 目录项与书签直接用它们的路径）。
 */
export async function resolvePageHref(
  session: string,
  contentBase: string,
  href: string,
  legacy: { path: string; fragment: string | null; url?: string } | null,
): Promise<ResolveResult> {
  if (!href.startsWith(contentBase)) return { ok: false, code: "forbidden" };
  if (mode === "legacy") return legacyResolve(contentBase, legacy);
  try {
    const target = await invokeCommand("resolve_page_target", { session, href });
    mode = "rust";
    return checked(target, contentBase);
  } catch (e) {
    const code = errorCode(e);
    if (mode === "unknown" && (code === "internal" || code === "forbidden")) {
      mode = "legacy";
      return legacyResolve(contentBase, legacy);
    }
    return { ok: false, code };
  }
}

/**
 * 解析书内路径（目录项、书签、搜索命中、历史项：路径来自 Rust 的数据）。先按路径生成本会话的地址，
 * 再交给 Rust 解析；路径无法编码为地址时（例如含字面 `%`）把路径原文按 UTF-8 百分号编码后交给 Rust。
 */
export function resolveBookPath(session: string, contentBase: string, path: string, fragment: string | null): Promise<ResolveResult> {
  const url = pageUrl(contentBase, path, fragment) ?? rawPathUrl(contentBase, path, fragment);
  if (!url) return Promise.resolve({ ok: false, code: "invalid_input" });
  return resolvePageHref(session, contentBase, url, { path, fragment, url });
}

/** 不经前端安全检查的编码（只编码，不判断），交给 Rust 判断。 */
function rawPathUrl(contentBase: string, path: string, fragment: string | null): string | null {
  if (!path.startsWith("/")) return null;
  const encoded = path
    .slice(1)
    .split("/")
    .map((s) => encodeURIComponent(s))
    .join("/");
  const url = contentBase + encoded + (fragment ? "#" + encodeURIComponent(fragment) : "");
  return new TextEncoder().encode(url.slice(contentBase.length)).length > MAX_LINK_BYTES ? null : url;
}

/** 把本会话地址的相对部分（路径、查询、锚点原文）移到另一个会话前缀下（新标签保留查询参数与锚点）。 */
export function rebaseUrl(url: string, fromBase: string, toBase: string): string | null {
  if (!url.startsWith(fromBase)) return null;
  return toBase + url.slice(fromBase.length);
}

/** 替换地址的锚点（不改变路径与查询）。 */
export function withFragment(url: string, fragment: string | null): string {
  const base = withoutHash(url);
  return fragment ? base + "#" + encodeURIComponent(fragment) : base;
}
