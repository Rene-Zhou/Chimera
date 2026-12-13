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

// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u001f\u007f]/;

/**
 * 书内路径（Locator.path 形式）是否可以无歧义地映射到内容地址：以 / 开头，各段非空、不是 `.` / `..`，
 * 不含反斜杠、控制字符与字面 `%`（`%23` 是 Locator 对文件名中 `#` 的写法，除外）。
 * Rust 的内容管线会把反斜杠当分隔符、解析点段，前端不做这类规范化，遇到一律拒绝。
 */
export function isSafeBookPath(path: string): boolean {
  if (!path.startsWith("/") || path.includes("\\") || path.includes("#") || CONTROL.test(path)) return false;
  return path
    .slice(1)
    .split("/")
    .every((segment) => segment !== "" && segment !== "." && segment !== ".." && !segment.replaceAll("%23", "").includes("%"));
}

/** 路径是否落在应用保留目录 `_chimera/`（大小写不敏感）。 */
export function isReservedPath(path: string): boolean {
  return path.slice(1).split("/")[0]?.toLowerCase() === "_chimera";
}

/**
 * 由内容前缀、书内路径与可选锚点得到 iframe 地址。路径不安全、落在保留目录、超过 Rust 的长度上限时返回 null
 * （协议层同样会拒绝）。生成后再核对一次：地址以完整会话前缀开头，且解码回来正好是原路径。
 */
export function pageUrl(contentBase: string, path: string, fragment?: string | null): string | null {
  if (!isSafeBookPath(path) || isReservedPath(path)) return null;
  if (fragment && [...fragment].length > MAX_FRAGMENT_CHARS) return null;
  const encodedPath = encodeBookPath(path);
  const relative = encodedPath + (fragment ? "#" + encodeComponent(fragment) : "");
  if (encoder.encode(relative).length > MAX_LINK_BYTES) return null;
  const url = contentBase + relative;
  if (!url.startsWith(contentBase) || decodeRelativePath(encodedPath) !== path) return null;
  return url;
}

/**
 * 把内容前缀之后的相对地址（不含 ? 与 #）解码为 Locator.path 形式。无法安全规范化时返回 null：
 * 反斜杠、编码的分隔符（`%2f` / `%5c`）、解码后的点段或空段、控制字符、解码失败。
 */
export function decodeRelativePath(relative: string): string | null {
  if (relative.includes("\\") || /%(2f|5c)/i.test(relative)) return null;
  let decoded: string;
  try {
    decoded = relative
      .split("/")
      .map((segment) => {
        const d = decodeURIComponent(segment);
        if (d.includes("%")) throw new Error("literal %");
        return d.replaceAll("#", "%23");
      })
      .join("/");
  } catch {
    return null;
  }
  const path = "/" + decoded;
  return isSafeBookPath(path) ? path : null;
}

/** 去掉锚点后的规范地址（`URL.href`）；无法解析时返回 null。 */
export function documentUrl(url: string): string | null {
  try {
    const u = new URL(url);
    u.hash = "";
    return u.href;
  } catch {
    return null;
  }
}

/**
 * 大小写不敏感比较用的键（近似 Rust `PathIndex` 的 Unicode 简单大小写折叠）。
 * 查找时应先精确匹配，再用它做大小写不敏感匹配。
 */
export function pathKey(path: string): string {
  return path.toLowerCase();
}

/** 两个书内路径是否指向同一条目：精确相同，或大小写折叠后相同。 */
export function samePath(a: string, b: string): boolean {
  return a === b || pathKey(a) === pathKey(b);
}

/** 路径的文件名部分，用作标题兜底。 */
export function fileName(path: string): string {
  return path.split("/").pop() || path;
}

/**
 * 同文档比较用的键：会话前缀之后的路径按 {@link decodeRelativePath} 解码（区分大小写），保留查询参数原文，
 * 去掉锚点。不在该前缀下或无法安全解码时返回 null（不走同文档快捷路径）。
 * 这样 `(`、中文等字符的不同百分号写法不会被当成不同文档，大小写或查询参数不同则视为不同文档。
 */
export function documentKey(url: string, contentBase: string): string | null {
  const doc = documentUrl(url);
  if (!doc || !doc.startsWith(contentBase)) return null;
  const rest = doc.slice(contentBase.length);
  const q = rest.indexOf("?");
  const path = decodeRelativePath(q < 0 ? rest : rest.slice(0, q));
  return path === null ? null : path + (q < 0 ? "" : rest.slice(q));
}
