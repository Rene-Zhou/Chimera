/**
 * 书页会话凭证的清除（docs/WP5_AGENT.md §2 第 11 条）。书页脚本能读到自己的地址，因此选区、锚点等由书页上报的文字
 * 都可能带上凭证。问答要发送或保存的文字先在这里去除，Rust 再做最终检查。
 */
import type { Locator } from "../../../bridge/protocol";
import type { OpenSession } from "./books";

/** Rust 生成的凭证有 43 个字符。过短的值不可能是凭证，避免误删普通文字。 */
const MIN_LENGTH = 16;

/** 当前全部有效会话的凭证：会话编号，以及内容前缀 `<origin>/<BookId>/<凭证>/` 的最后一段。 */
export function sessionCredentials(sessions: Readonly<Record<string, OpenSession>>): string[] {
  const out = new Set<string>();
  for (const [id, s] of Object.entries(sessions)) {
    for (const value of [id, s.contentBase.replace(/\/+$/, "").split("/").at(-1) ?? ""]) if (value.length >= MIN_LENGTH) out.add(value);
  }
  return [...out];
}

/** 以空格取代凭证，前后文字不会拼成新的凭证。 */
export function withoutCredentials(text: string, credentials: readonly string[]): string {
  return credentials.reduce((rest, c) => rest.replaceAll(c, " "), text);
}

/** 清理书页上报的位置。路径含凭证时整个位置不可用，返回 null。 */
export function cleanLocator(locator: Locator, credentials: readonly string[]): Locator | null {
  const dirty = (text: string) => credentials.some((c) => text.includes(c));
  if (dirty(locator.path)) return null;
  const { book, path, fragment, css, quote, progress } = locator;
  const clean = (text: string | undefined) => (text === undefined ? "" : withoutCredentials(text, credentials));
  const exact = clean(quote?.exact);
  const prefix = clean(quote?.prefix), suffix = clean(quote?.suffix);
  return {
    book,
    path,
    // 锚点与选择器去掉一部分就不再指向原处，直接省略。
    ...(fragment !== undefined && !dirty(fragment) && { fragment }),
    ...(css !== undefined && !dirty(css) && { css }),
    ...(exact.trim() && { quote: { exact, ...(prefix.trim() && { prefix }), ...(suffix.trim() && { suffix }) } }),
    ...(progress !== undefined && { progress }),
  };
}
