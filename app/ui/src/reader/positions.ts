/**
 * 阅读位置持久化（F11、C9）：每本书的最后阅读位置（完整 Locator）经 `position_set` 写入，
 * 重新打开书时经 `position_get` 取回并定位到同一段落。
 *
 * - 位置只来自 `recordPosition()`（书页上报、导航与关闭标签前的有时限采集），每本书节流写入（1 秒）；
 * - 窗口隐藏或关闭（pagehide）、切换或关闭标签时立即写入；
 * - 位置只按身份读取。用户选文件时由宿主先确认实际 BookId，同一路径的旧书不能提供位置。
 */
import type { Locator } from "../../../bridge/protocol";
import { invokeCommand } from "../ipc/client";

export const POSITION_THROTTLE_MS = 1000;

const pending = new Map<string, Locator>();
const writing = new Map<string, { locator: Locator; done: Promise<void> }>();
let timer: ReturnType<typeof setTimeout> | null = null;

/** 记录一本书的位置（节流写入）。 */
export function rememberPosition(locator: Locator) {
  pending.set(locator.book, locator);
  if (!timer) timer = setTimeout(() => void flushPositions(), POSITION_THROTTLE_MS);
}

/** 立即写入尚未保存的位置。 */
export async function flushPositions(): Promise<void> {
  if (timer) clearTimeout(timer);
  timer = null;
  // 不同书可以并发，同一本书按提交顺序写，直到完成都可用于继续阅读。
  for (const [book, locator] of pending) {
    const previous = writing.get(book);
    const save = () => invokeCommand("position_set", { locator }).catch(() => {
      // 存储失败不影响阅读；下一次位置变化时再写。
    });
    const done = (previous ? previous.done.then(save) : save()).then(() => {
      if (writing.get(book)?.done === done) writing.delete(book);
    });
    writing.set(book, { locator, done });
  }
  pending.clear();
  await Promise.all([...writing.values()].map(w => w.done));
}

/** 一本书保存的位置（没有或读取失败时为 null）。尚未写入的位置优先。 */
export async function savedPosition(book: string): Promise<Locator | null> {
  const local = pending.get(book) ?? writing.get(book)?.locator;
  if (local) return local;
  try {
    const locator = await invokeCommand("position_get", { book });
    return locator && locator.book === book ? locator : null;
  } catch {
    return null;
  }
}

/** 测试用。 */
export function resetPositions() {
  if (timer) clearTimeout(timer);
  timer = null;
  pending.clear();
  writing.clear();
}
