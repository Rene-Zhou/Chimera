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

/**
 * 书内路径（Locator.path 形式，以 / 开头）编码为相对内容前缀的 URL 路径。
 * bridge 把文件名中的字面 `#` 上报为 `%23`（Locator 不允许 `#`），这里还原为 `%23` 而不是再次编码 `%`。
 */
export function encodeBookPath(path: string): string {
  return path
    .replace(/^\/+/, "")
    .split("/")
    .map((segment) => segment.split("%23").map(encodeComponent).join("%23"))
    .join("/");
}

/**
 * 由内容前缀、书内路径与可选锚点得到 iframe 地址。超过 Rust 的长度上限或路径落在应用保留目录 `_chimera/`
 * 时返回 null（协议层同样会拒绝）。
 */
export function pageUrl(contentBase: string, path: string, fragment?: string | null): string | null {
  if (!path.startsWith("/")) return null;
  if (path.slice(1).split("/")[0]?.toLowerCase() === "_chimera") return null;
  if (fragment && [...fragment].length > MAX_FRAGMENT_CHARS) return null;
  const relative = encodeBookPath(path) + (fragment ? "#" + encodeComponent(fragment) : "");
  if (encoder.encode(relative).length > MAX_LINK_BYTES) return null;
  return contentBase + relative;
}

/** 把内容前缀之后的相对地址（不含 ? 与 #）解码为 Locator.path 形式。解码失败时返回 null。 */
export function decodeRelativePath(relative: string): string | null {
  try {
    const decoded = relative
      .split("/")
      .map((segment) => decodeURIComponent(segment).replaceAll("#", "%23"))
      .join("/");
    return "/" + decoded.replace(/^\/+/, "");
  } catch {
    return null;
  }
}

/** CHM 路径大小写不敏感：比较用的键。 */
export function pathKey(path: string): string {
  return path.toLowerCase();
}

/** 路径的文件名部分，用作标题兜底。 */
export function fileName(path: string): string {
  return path.split("/").pop() || path;
}
