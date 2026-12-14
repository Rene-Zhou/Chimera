/**
 * `navigate` 消息的授权（protocol.ts “主界面的授权规则”）。纯函数，不做任何副作用。
 *
 * 先把 href 解析为结构化目标，再**按顺序**判断：
 * 1. `<内容会话前缀>_chimera/open-book?…` → 跨书（只交给 `resolve_open_book`，原样传完整地址）；
 * 2. `<内容会话前缀>_chimera/klink?…` → 只读 `keywords` 与 `type`；
 * 3. 其他 `_chimera/`（含编码写法）→ 拒绝；
 * 4. 内容地址 → 必须以**当前标签**的内容会话前缀开头；
 * 5. http / https / mailto → 外链，由主界面交给 `prepare_external_link` / `open_external_link`；
 * 6. 其他一律拒绝。
 * 顺序重要：在共享 origin 的平台上，跨书与保留地址必须先于普通同源规则匹配。
 */
import { LIMITS } from "./validate";
import { isReservedPath, MAX_LINK_BYTES } from "../lib/paths";

export const KLINK_LIMITS = { totalLength: 1024, maxKeywords: 32 } as const;

export type RejectReason =
  | "malformed"
  | "reserved"
  | "other-session"
  | "klink-params"
  | "external-host"
  | "scheme";

export type NavDecision =
  /** 跨书：把完整 URL（保持传输层编码）交给 resolve_open_book。 */
  | { kind: "open-book"; href: string }
  /** HHCtrl ALink/KLink 降级链接：只能在当前书的索引中查询关键词。 */
  | { kind: "klink"; type: "alink" | "klink"; keywords: string[] }
  /** 当前标签同一会话内的地址，原样交给 Rust 解析。 */
  | { kind: "page"; href: string }
  /** 外部链接：只交给 Rust 的确认流程。 */
  | { kind: "external"; url: string }
  | { kind: "reject"; reason: RejectReason };

const reject = (reason: RejectReason): NavDecision => ({ kind: "reject", reason });

function isLocalHost(host: string): boolean {
  const h = host.toLowerCase().replace(/\.$/, "");
  return h === "localhost" || h.endsWith(".localhost") || h === "127.0.0.1" || h === "[::1]" || h === "0.0.0.0";
}

/** 解析 klink 参数。不合法（超长、超过 32 个、类型未知）时返回 null。 */
export function parseKlink(search: string): { type: "alink" | "klink"; keywords: string[] } | null {
  const params = new URLSearchParams(search);
  const type = params.get("type");
  const raw = params.get("keywords");
  if ((type !== "alink" && type !== "klink") || raw === null || raw.length > KLINK_LIMITS.totalLength) return null;
  const keywords = raw.split(";").map((k) => k.trim()).filter(Boolean);
  if (keywords.length === 0 || keywords.length > KLINK_LIMITS.maxKeywords) return null;
  return { type, keywords };
}

/**
 * 按授权规则对 href 分类。
 * @param href bridge 上报的绝对地址（不可信）。
 * @param contentBase 当前标签的内容会话前缀（以 / 结尾，含凭证）。
 */
export function classifyNavigate(href: string, contentBase: string): NavDecision {
  if (href.length > LIMITS.href) return reject("malformed");
  if (href.startsWith(contentBase)) {
    const rest = href.slice(contentBase.length);
    const rawPath = rest.split(/[?#]/, 1)[0] ?? "";
    if (!rawPath || new TextEncoder().encode(rest).length > MAX_LINK_BYTES) return reject("malformed");
    if (rest.startsWith("_chimera/open-book?")) return { kind: "open-book", href };
    if (rest.startsWith("_chimera/klink?")) {
      const parsed = parseKlink(rest.split("#", 1)[0]?.slice("_chimera/klink".length) ?? "");
      return parsed ? { kind: "klink", ...parsed } : reject("klink-params");
    }
    if (isReservedPath("/" + rawPath)) return reject("reserved");
    // 包括编码或点段写法在内的保留目录由 Rust 在解码后再检查。
    return { kind: "page", href };
  }
  let url: URL;
  let base: URL;
  try {
    url = new URL(href);
    base = new URL(contentBase);
  } catch {
    return reject("malformed");
  }
  const normalized = url.href;
  // 与内容地址同一 scheme 与 host、但前缀不同：另一本书或另一个会话（共享 origin 平台）。
  if (url.protocol === base.protocol && url.host === base.host) return reject("other-session");
  // 规则 5：外链。
  if (url.protocol === "http:" || url.protocol === "https:") {
    if (!url.host || isLocalHost(url.hostname) || url.username || url.password) return reject("external-host");
    if (normalized.length > MAX_LINK_BYTES) return reject("malformed");
    return { kind: "external", url: normalized };
  }
  if (url.protocol === "mailto:") {
    if (normalized.length > MAX_LINK_BYTES) return reject("malformed");
    return { kind: "external", url: normalized };
  }
  // 规则 6。
  return reject("scheme");
}

/** 两个地址是否只在锚点上不同（同文档导航不会触发 load）。 */
export function sameDocument(a: string, b: string): boolean {
  return a.split("#", 1)[0] === b.split("#", 1)[0];
}
