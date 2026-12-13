/** 使用本次加载的脚本路径识别书根，兼容 chm:// 与共享 origin 的前缀。 */
export function pagePath(path: string, scriptPath: string) {
  const root = scriptPath.replace(/\/_chimera\/bridge\.js$/, "");
  const relative = path.startsWith(root + "/") ? path.slice(root.length) : path;
  try {
    // Locator v1 不允许字面 #。只转义会与该表示发生冲突的百分号序列。
    return decodeURIComponent(relative).replaceAll("%25", "%2525").replaceAll("%23", "%2523").replaceAll("#", "%23");
  } catch {
    return relative;
  }
}

/** 只拦截阅读器约定的操作，保留书页的输入、复制等常用键。 */
export function shortcut(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey">) {
  const key = e.key.toLowerCase();
  if (e.altKey) return !e.metaKey && !e.ctrlKey && !e.shiftKey && ["arrowleft", "arrowright"].includes(key);
  if (e.metaKey === e.ctrlKey) return false;
  if (e.shiftKey) return key === "+" || key === "=" || key === "g";
  return ["[", "]", "f", "g", "k", "t", "w", "0", "+", "=", "-"].includes(key);
}

/** 以 UTF-16 长度限制消息字段，不拆开代理对。 */
export function clipped(text: string, limit: number) {
  if (text.length <= limit) return text;
  return text.slice(0, /[\uD800-\uDBFF]/.test(text[limit - 1]) ? limit - 1 : limit);
}
