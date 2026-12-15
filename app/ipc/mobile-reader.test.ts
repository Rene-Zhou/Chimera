import type { ContentToHost, Heading, PageLocator } from "../bridge/protocol";
import type { Commands, SessionId } from "./commands";
import type { MobileReaderCommands, ReaderChange, ReaderEvent, ReaderPage, ReaderUnload } from "./mobile-reader";

const session: SessionId = "s".repeat(43);
const current = { bind: "b".repeat(43), doc: 1, load: 1 };
const next = { ...current, doc: 2 };
const reload = { ...next, load: 2 };
const back = { kind: "back", id: "x".repeat(43) } as const;
const save = { kind: "save", id: "y".repeat(43) } as const;
const position = { path: "/index.htm", quote: { exact: "example" }, progress: 0.25 };
const theme = { css: "body{color:#123456}", remap: null, requestId: 1 };
const page = {
  locator: { book: "01".repeat(32), ...position, fragment: "part" },
  query: null, theme, background: "#ffffff", reveal: { requestId: 2, highlight: true },
} satisfies ReaderPage;
const viewport = { x: 0.5, y: 4.5, width: 390.5, height: 760.5 };
const layout = {
  viewport, rect: { ...viewport, y: 40.5, height: 724.5 },
  overlays: [{ x: 0.5, y: 712.5, width: 390.5, height: 52.5 }], visible: true,
};
const query = "color=%23blue&a=+%2B&b=%2523";
const ready = { path: position.path, query, title: "Example", headings: [
  { level: 2 as const, text: "Heading", locator: { path: position.path, css: "body>h2" } },
] };
const events = [
  back, save,
  { kind: "layout", current, seq: 1, visible: true },
  { kind: "layout", current, seq: 2, visible: false },
  { kind: "state", current: reload, seq: 8, state: { phase: "loading" } },
  { kind: "content", current: reload, seq: 9, message: { type: "ready", payload: ready } },
  { kind: "state", current: reload, seq: 10, state: { phase: "ready", match: false } },
  { kind: "content", current: reload, seq: 11, message: { type: "themeApplied", payload: { requestId: 4, large: false } } },
  { kind: "state", current: reload, seq: 12, state: { phase: "shown", via: "confirm", reveal: "none" } },
  { kind: "content", current: reload, seq: 13, message: { type: "position", payload: { locator: position } } },
  { kind: "content", current: reload, seq: 14, message: { type: "scroll", payload: { atTop: true, atEnd: false, direction: null } } },
  { kind: "content", current: reload, seq: 15, message: { type: "navigate", payload: { href: "https://example.invalid/", newTab: false } } },
  { kind: "content", current: reload, seq: 16, message: { type: "selection", payload: { text: "", locator: null } } },
  { kind: "content", current: reload, seq: 17, message: { type: "revealResult", payload: { requestId: 5, found: true, resolvedBy: "quote" } } },
  { kind: "content", current: reload, seq: 18, message: { type: "findResult", payload: { requestId: 6, index: 1, total: 2 } } },
  { kind: "content", current: reload, seq: 19, message: { type: "key", payload: { key: "f", meta: false, ctrl: true, shift: false, alt: false } } },
  { kind: "content", current: reload, seq: 20, message: { type: "swipe", payload: { deltaX: -65.5, end: true, wheel: true } } },
  { kind: "closed", current: reload },
] satisfies ReaderEvent[];

/** 双端共用的线格式向量。各例独立，不代表同一轮调用顺序。 */
export const samples = {
  reader_mount: {
    args: [null, "", query].map(query => ({ request: { session, page: { ...page, query } } })),
    result: [current],
  },
  reader_update: {
    args: [
      { request: { current, seq: 1, change: { kind: "layout", layout } } },
      { request: { current, seq: 2, change: { kind: "layout", layout: null } } },
      { request: { current, seq: 3, change: { kind: "load", page: {
        ...page, query, locator: { book: page.locator.book, path: position.path }, theme: { ...theme, requestId: 3 }, reveal: null,
      } } } },
      { request: { current: next, seq: 4, change: { kind: "theme", background: "#101010", theme: {
        css: "", requestId: 4, remap: { paper: "#101010", ink: "#dddddd", link: "#aaaaff", dark: true },
      } } } },
      { request: { current: reload, seq: 5, change: { kind: "confirm" } } },
      { request: { current: reload, seq: 6, change: { kind: "content", message: {
        type: "reveal", payload: { requestId: 5, locator: position, highlight: false },
      } } } },
      { request: { current: reload, seq: 7, change: { kind: "content", message: {
        type: "find", payload: { requestId: 6, query: "text", direction: "prev" },
      } } } },
      { request: { current: reload, seq: 8, change: { kind: "content", message: { type: "requestPosition", payload: {} } } } },
    ],
    result: [next, reload],
  },
  reader_poll: {
    args: [{ request: { reply: null } }, { request: { reply: { ...back, handled: false } } }, { request: { reply: { ...save, saved: true } } }],
    result: [
      [], events,
      [{ kind: "state", current, seq: 6, state: { phase: "degraded", reveal: "timeout", via: "target" } }],
    ],
  },
  reader_unmount: {
    args: [{ request: { current: reload, capture: true } }],
    result: [{ position: "captured", locator: position }, { position: "timeout" }, { position: "none" }, { position: "aborted" }],
  },
} satisfies { [K in keyof MobileReaderCommands]: {
  args: MobileReaderCommands[K]["args"][];
  result: MobileReaderCommands[K]["result"][];
} };

// Rust 和主窗口校验器共用的字段向量。NaN 和无穷值无法用 JSON 表示，另在两侧直接传值。
const at = { path: position.path, css: "h1" };
const heading = { level: 1, text: "Example", locator: at } as const;
type Swipe = Extract<ContentToHost, { type: "swipe" }>["payload"];
export const bridge = {
  valid: {
    locators: [{ ...at, progress: 0 }, { ...at, progress: 1, quote: { exact: "字" } }] satisfies PageLocator[],
    headings: [heading, { ...heading, level: 6 }] satisfies Heading[],
    swipes: [{ deltaX: -100000, end: true }, { deltaX: 100000, end: false, wheel: true }] satisfies Swipe[],
  },
  invalid: {
    locators: [
      [position.path, "part", "h1", { exact: "x" }, 0.25],
      { ...at, progress: -0.00000001 }, { ...at, progress: 1.00000001 }, { ...at, progress: null },
      { ...at, quote: { exact: "" } }, { ...at, css: "" }, { ...at, path: "relative" },
    ],
    headings: [
      // @ts-expect-error 按字段顺序排列的数组不能代替标题对象
      [1, "x", at],
      // @ts-expect-error 标题级别只允许 1 到 6
      { ...heading, level: 0 },
      // @ts-expect-error 超过六级
      { ...heading, level: 7 },
      // @ts-expect-error 标题必须带 css
      { ...heading, locator: { path: position.path } },
      { ...heading, locator: { ...at, css: "" } },
    ] satisfies Heading[],
    swipes: [
      // @ts-expect-error 触摸手势须省略 wheel
      { deltaX: 1, end: false, wheel: false },
      { deltaX: 100001, end: true },
    ] satisfies Swipe[],
  },
};

// @ts-expect-error 不向现有客户端增加命令
const registered: keyof Commands = "reader_mount";
// @ts-expect-error 不接受由主窗口指定的加载地址
const url: ReaderPage = { ...page, url: "file:///example" };
// @ts-expect-error 必须显式区分无查询和空查询
const missing: ReaderPage = { locator: page.locator, theme, background: page.background, reveal: null };
// @ts-expect-error 主题必须携带 requestId 并走独立更新
const nested: ReaderChange = { kind: "content", message: { type: "theme", payload: theme } };
// @ts-expect-error 书页不能构造系统返回
const forged: ReaderEvent = { kind: "content", current, seq: 1, message: { type: "back", payload: {} } };
// @ts-expect-error 取位成功必须返回位置
const empty: ReaderUnload = { position: "captured" };
void [registered, url, missing, nested, forged, empty];
