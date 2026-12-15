/**
 * 阅读位置持久化（F11、C9）：每本书的最后阅读位置（完整 Locator）经 `position_set` 写入，
 * 重新打开书时经 `position_get` 取回并定位到同一段落。
 *
 * - 位置只来自 `recordPosition()`（书页上报、导航与关闭标签前的有时限采集），每本书节流写入（1 秒）；
 * - 窗口隐藏或关闭（pagehide）、切换或关闭标签时立即写入；
 * - 预载会话首次进入正文时经 {@link commitFirstRead} 复用同一按 BookId 的串行队列立即提交
 *   `position_set({ locator, firstReadSession })`：在途期间保留最新有效位置并禁止同书普通写抢跑；
 *   `storage` 失败保留原会话与最新位置重试，绝不去掉 `firstReadSession` 静默降级；其余错误停止重试；
 * - 位置只按身份读取。用户选文件时由宿主先确认实际 BookId，同一路径的旧书不能提供位置。
 */
import type { Locator } from "../../../bridge/protocol";
import { errorCode, invokeCommand, type CommandErrorCode, type SessionId } from "../ipc/client";

/** 普通位置的节流间隔。 */
export const POSITION_THROTTLE_MS = 1000;
/** 首次提交回滚后按失败次数递增的重试间隔基数。 */
export const FIRST_READ_RETRY_MS = 250;
const MAX_FIRST_READ_ATTEMPTS = 5;
/** 主动关闭最多等待本书 1.5 秒，宿主无响应也要能释放标签。 */
export const POSITION_CLOSE_TIMEOUT_MS = 1500;

/** 预载会话在发起写入和处理回执时使用的归属校验与通知。 */
export interface FirstReadOptions {
  /** 是否仍允许发起或重试首次提交（核对会话归属与书库文件）。 */
  canCommit: () => boolean;
  /** 首次提交成功后触发一次（按原会话清除预载标记、刷新书库并提交快照）。 */
  onCommitted: () => void;
  /** 非 storage 终态失败时回调（例如 not_found 时刷新书库）。 */
  onRejected?: (code: CommandErrorCode) => void;
}

interface FirstReadEntry extends FirstReadOptions {
  session: SessionId;
  latest: Locator;
  attempts: number;
  retryTimer: ReturnType<typeof setTimeout> | null;
  exiting: boolean;
  finalAttempt: boolean;
  /** 仅用于登记已撤销并且关闭超时的请求，停止等待它的回执。 */
  release?: () => void;
}

interface BookQueue {
  // 首次资格属于会话，按最近一次可见的先后排列。pending 若存在，一定晚于所有首次采集。
  first: Map<SessionId, FirstReadEntry>;
  pending: Locator | null;
  writing: Locator | null;
  running: Promise<void> | null;
  flush: boolean;
}

const books = new Map<string, BookQueue>();
// 终态会话仍须保留预载标记，直到关闭前都不再接受它的位置。
const finished = new Set<SessionId>();
const failedBooks = new Set<string>();
let timer: ReturnType<typeof setTimeout> | null = null;

function queueFor(book: string): BookQueue {
  let queue = books.get(book);
  if (!queue) {
    queue = { first: new Map(), pending: null, writing: null, running: null, flush: false };
    books.set(book, queue);
  }
  return queue;
}

function removeFirst(queue: BookQueue, entry: FirstReadEntry) {
  if (entry.retryTimer !== null) clearTimeout(entry.retryTimer);
  queue.first.delete(entry.session);
}

function isLatest(queue: BookQueue, entry: FirstReadEntry) {
  return !queue.pending && [...queue.first.values()].at(-1) === entry;
}

async function writeFirst(queue: BookQueue, entry: FirstReadEntry) {
  const { session, latest: locator } = entry;
  entry.attempts++;
  try {
    const revoked = new Promise<void>(resolve => { entry.release = resolve; });
    await Promise.race([invokeCommand("position_set", { locator, firstReadSession: session }), revoked]);
  } catch (e) {
    if (queue.first.get(session) !== entry) return;
    failedBooks.add(locator.book);
    const code = errorCode(e);
    if (code === "storage" && !entry.finalAttempt && entry.attempts < MAX_FIRST_READ_ATTEMPTS && entry.canCommit()) {
      // 旧标签回滚后已有更新的阅读位置。保留其预载资格，切回它之前不再提交。
      if (!isLatest(queue, entry)) {
        removeFirst(queue, entry);
      } else if (entry.exiting) {
        entry.finalAttempt = true;
      } else {
        entry.retryTimer = setTimeout(() => {
          entry.retryTimer = null;
          pump(queue, locator.book);
        }, FIRST_READ_RETRY_MS * entry.attempts);
      }
      return;
    }
    removeFirst(queue, entry);
    finished.add(session);
    if (code !== "storage" && entry.canCommit()) entry.onRejected?.(code);
    return;
  }
  if (queue.first.get(session) !== entry) return;
  failedBooks.delete(locator.book);
  // 只有最后一次可见采集属于本会话，才允许补写。即便位置相同，切回本标签后
  // 若仍有同书的首次提交排在后面，也要把本次可见位置保留到队尾。
  const current = entry.canCommit();
  if (current && isLatest(queue, entry) &&
      (queue.first.size > 1 || JSON.stringify(entry.latest) !== JSON.stringify(locator))) {
    queue.pending = entry.latest;
    queue.flush = true;
  }
  removeFirst(queue, entry);
  finished.add(session);
  if (current) entry.onCommitted();
}

async function writeOrdinary(locator: Locator) {
  try {
    await invokeCommand("position_set", { locator });
    failedBooks.delete(locator.book);
  } catch {
    failedBooks.add(locator.book);
    // 存储失败不影响阅读；下一次位置变化时再写。
  }
}

// 每次回执后重新取待写内容，不把旧位置捕获进 Promise 链。
function pump(queue: BookQueue, book: string) {
  if (queue.running) return;
  let next: Promise<void> | undefined;
  for (const entry of queue.first.values()) {
    if (!entry.canCommit() || (entry.retryTimer !== null && !isLatest(queue, entry))) {
      removeFirst(queue, entry);
      continue;
    }
    if (entry.retryTimer !== null) return;
    next = writeFirst(queue, entry);
    break;
  }
  if (!next) {
    if (!queue.pending) {
      books.delete(book);
      return;
    }
    if (!queue.flush) return;
    queue.writing = queue.pending;
    queue.pending = null;
    queue.flush = false;
    next = writeOrdinary(queue.writing);
  }
  queue.running = next.finally(() => {
    queue.running = null;
    queue.writing = null;
    if (books.get(book) === queue) pump(queue, book);
  });
}

/**
 * 预载会话首次进入正文时立即提交。只有可见位置会进入这里，按采集顺序更新待写顺序。
 * 重试沿用同一会话；成功之前的任何更新均不能成为普通写入。
 */
export function commitFirstRead(book: string, session: SessionId, locator: Locator, opts: FirstReadOptions): void {
  if (locator.book !== book || finished.has(session) || !opts.canCommit()) return;
  const queue = queueFor(book);
  const entry = queue.first.get(session) ?? {
    ...opts, session, latest: locator, attempts: 0, retryTimer: null, exiting: false, finalAttempt: false,
  };
  entry.latest = locator;
  queue.first.delete(session);
  queue.first.set(session, entry);
  queue.pending = null;
  queue.flush = false;
  pump(queue, book);
}

/** 收尾只更新已经由可见正文发起的首次写入，不能给隐藏预载创建首次资格。 */
export function updateFirstReadPosition(session: SessionId, locator: Locator) {
  const queue = books.get(locator.book);
  const entry = queue?.first.get(session);
  if (queue && entry && isLatest(queue, entry) && entry.canCommit()) entry.latest = locator;
}

/** 记录普通标签的可见位置，节流期间只保留最后一处。 */
export function rememberPosition(locator: Locator) {
  const queue = queueFor(locator.book);
  queue.pending = locator;
  if (!timer) timer = setTimeout(() => void flushPositions(), POSITION_THROTTLE_MS);
  // 新位置也会使旧标签尚未执行的 storage 重试过期。
  if (queue.first.size) pump(queue, locator.book);
}

function expedite(entry: FirstReadEntry) {
  entry.exiting = true;
  if (entry.retryTimer !== null) {
    clearTimeout(entry.retryTimer);
    entry.retryTimer = null;
    entry.finalAttempt = true;
  }
}

async function drain(queue: BookQueue, book: string) {
  queue.flush = true;
  pump(queue, book);
  while (queue.running) await queue.running;
}

/** 主动关闭先完成本书提交，回滚等待中或在途失败时至多再试一次。超时后撤销本会话的排队资格。 */
export async function waitForSessionPosition(book: string, session: SessionId, opts?: { registrationRevoked: true }): Promise<void> {
  const queue = books.get(book);
  if (!queue) return;
  const entry = queue.first.get(session);
  if (entry) expedite(entry);
  let timeout: ReturnType<typeof setTimeout> | undefined;
  try {
    await Promise.race([
      drain(queue, book),
      new Promise<void>(resolve => { timeout = setTimeout(resolve, POSITION_CLOSE_TIMEOUT_MS); }),
    ]);
  } finally {
    clearTimeout(timeout);
    if (entry && queue.first.get(session) === entry) removeFirst(queue, entry);
    // 宿主已确认新登记，旧会话不可能再提交。先撤销回调资格，再解除同书队列的等待。
    if (opts?.registrationRevoked) entry?.release?.();
  }
}

/** 宿主会话即将释放，清理该会话的终态记录。 */
export function forgetPositionSession(session: SessionId) {
  finished.delete(session);
}

/** 立即写入尚未保存的位置。退出时同步唤醒回滚重试，不依赖页面卸载后的定时器。 */
export async function flushPositions(exiting = false): Promise<boolean> {
  if (timer) clearTimeout(timer);
  timer = null;
  await Promise.all([...books].map(([book, queue]) => {
    if (exiting) for (const entry of queue.first.values()) expedite(entry);
    return drain(queue, book);
  }));
  return !failedBooks.size && ![...books.values()].some(queue => queue.first.size);
}

/** 一本书保存的位置（没有或读取失败时为 null）。尚未写入的普通位置优先。 */
export async function savedPosition(book: string): Promise<Locator | null> {
  const queue = books.get(book);
  const local = queue?.pending ?? queue?.writing;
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
  for (const queue of books.values()) {
    for (const entry of queue.first.values()) removeFirst(queue, entry);
  }
  books.clear();
  finished.clear();
  failedBooks.clear();
}
