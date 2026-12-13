/**
 * 阅读位置持久化（F11、C9）：每本书的最后阅读位置（完整 Locator）经 `position_set` 写入，
 * 重新打开书时经 `position_get` 取回并定位到同一段落。
 *
 * - 位置只来自 `recordPosition()`（书页上报、导航与关闭标签前的有时限采集），每本书节流写入（1 秒）；
 * - 窗口隐藏或关闭（pagehide）、标签关闭时立即写入；
 * - 打开书时（书库、文件选择、系统打开请求，均为用户操作）先按文件路径在书库中找到 BookId，
 *   有保存的位置就把它交给 `open_book`，由 Rust 校验后在该页打开。
 */
import type { Locator } from "../../../bridge/protocol";
import { invokeCommand } from "../ipc/client";
import { useLibrary } from "../state/library";

export const POSITION_THROTTLE_MS = 1000;

const pending = new Map<string, Locator>();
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
  const list = [...pending.values()];
  pending.clear();
  await Promise.all(
    list.map((locator) =>
      invokeCommand("position_set", { locator }).catch(() => {
        // 存储失败不影响阅读；下一次位置变化时再写。
      }),
    ),
  );
}

/** 一本书保存的位置（没有或读取失败时为 null）。尚未写入的位置优先。 */
export async function savedPosition(book: string): Promise<Locator | null> {
  const local = pending.get(book);
  if (local) return local;
  try {
    const locator = await invokeCommand("position_get", { book });
    return locator && locator.book === book ? locator : null;
  } catch {
    return null;
  }
}

/** 打开文件时要恢复的位置：文件在书库中且有保存的位置。 */
export async function positionForFile(file: string): Promise<Locator | null> {
  let entry = useLibrary.getState().books.find((b) => b.file === file);
  if (!entry && useLibrary.getState().status !== "ready") {
    await useLibrary.getState().refresh();
    entry = useLibrary.getState().books.find((b) => b.file === file);
  }
  return entry ? savedPosition(entry.book) : null;
}

/** 测试用。 */
export function resetPositions() {
  if (timer) clearTimeout(timer);
  timer = null;
  pending.clear();
}
