/**
 * 书内路径与内容地址。
 *
 * 内容地址形如 `<内容会话前缀><path>`（见 app/src-tauri/SECURITY.md）。前缀含会话凭证，
 * 只能写入对应标签的 iframe `src`，不得出现在 DOM 属性、日志或其他标签中。
 */

/** 与 Rust `MAX_LINK` 相同：内容前缀之后的已编码地址（路径、查询与锚点）不超过 16 KiB 字节。 */
export const MAX_LINK_BYTES = 16 * 1024;
/** 与 Rust `page_url` 相同：锚点不超过 1024 个字符（Unicode 标量值）。 */
export const MAX_FRAGMENT_CHARS = 1024;

const UNRESERVED = /[A-Za-z0-9\-_.~]/;
const encoder = new TextEncoder();

/** 与 Rust `book.rs` 的 COMPONENT 编码集一致：只保留字母、数字与 `-_.~`，其余按 UTF-8 百分号编码。 */
export function encodeComponent(value: string): string {
  let out = "";
  for (const ch of value) {
    if (UNRESERVED.test(ch)) out += ch;
    else for (const byte of encoder.encode(ch)) out += "%" + byte.toString(16).toUpperCase().padStart(2, "0");
  }
  return out;
}

/** 把条目文件名编码成相对内容前缀的 URL 路径。 */
export function encodeBookPath(path: string): string {
  return path
    .replace(/^\/+/, "")
    .split("/")
    .map(encodeComponent)
    .join("/");
}

/** 还原 Locator 的井号与百分号写法。原始目录路径可直接使用。 */
export function entryPath(locatorPath: string): string {
  return locatorPath.replaceAll("%23", "#").replaceAll("%25", "%");
}

// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u001f\u007f]/;

/** 主界面生成地址时检查条目路径的结构。实际条目匹配由 Rust 完成。 */
export function isSafeBookPath(path: string): boolean {
  if (!path.startsWith("/") || path.includes("\\") || CONTROL.test(path)) return false;
  return path
    .slice(1)
    .split("/")
    .every((segment) => segment !== "" && segment !== "." && segment !== "..");
}

/** 路径是否落在应用保留目录 `_chimera/`（大小写不敏感）。 */
export function isReservedPath(path: string): boolean {
  return path.slice(1).split("/")[0]?.toLowerCase() === "_chimera";
}

/** 为用户选择的条目生成交给 Rust 解析的会话地址。 */
export function pageUrl(contentBase: string, path: string, fragment?: string | null, query?: string | null): string | null {
  if (!isSafeBookPath(path) || isReservedPath(path)) return null;
  if (fragment && [...fragment].length > MAX_FRAGMENT_CHARS) return null;
  const encodedPath = encodeBookPath(path);
  const relative = encodedPath + (query != null ? "?" + query : "") + (fragment ? "#" + encodeComponent(fragment) : "");
  if (encoder.encode(relative).length > MAX_LINK_BYTES) return null;
  return contentBase + relative;
}

/** 文档标识保留 Rust 生成的路径和查询串，只去掉锚点。 */
export function documentUrl(url: string): string {
  return url.split("#", 1)[0]!;
}

/** 路径的文件名部分，用作标题兜底。 */
export function fileName(path: string): string {
  return path.split("/").pop() || path;
}

/** 从 Rust 规范文档地址中取出原始查询串，保留空查询，不解码。 */
export function documentQuery(docUrl: string | null): string | null {
  if (!docUrl) return null;
  const q = docUrl.indexOf("?");
  return q < 0 ? null : docUrl.slice(q + 1);
}

/** 已编码的原始查询串可以为空，不能混入片段分隔符、空白或控制字符。 */
export function isDocumentQuery(value: unknown): value is string {
  return typeof value === "string" && value.length < MAX_LINK_BYTES && /^[!-~]*$/.test(value) && !value.includes("#");
}

/** 仅为检查还原百分号转义，避免将嵌入查询参数的会话凭证带入快照或其他标签。 */
export function queryContainsSession(query: string, session: string): boolean {
  return query.replace(/%([0-9a-f]{2})/gi, (_, hex: string) => String.fromCharCode(parseInt(hex, 16))).includes(session);
}
