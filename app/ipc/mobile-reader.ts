/**
 * WP4.1p 移动阅读视图线格式。仅供后续接入，未加入 Commands 或 window.chimeraInvoke。
 * 生命周期、复核与上限见 docs/WP4_READER.md。书页不能调用下列操作。
 */
import type { ContentToHost, HostToContent, Locator, PageLocator } from "../bridge/protocol";
import type { SessionId } from "./commands";

/** Rust 分配的视图和当前加载。bind 独立于会话凭证，doc、load 从 1 开始。 */
export interface ReaderId {
  bind: string;
  doc: number;
  load: number;
}

type Theme = Required<Extract<HostToContent, { type: "theme" }>["payload"]>;
type Reveal = Extract<HostToContent, { type: "reveal" }>["payload"];
// 旧 bridge 缺少 query 时无法确定文档身份，移动端须在发布 ready 前关闭该视图。
type ReaderMessage =
  | Exclude<ContentToHost, { type: "ready" }>
  | { type: "ready"; payload: Required<Extract<ContentToHost, { type: "ready" }>["payload"]> };

/** 已由宿主解析的书内目标。初始定位直接复用 locator，发到正文前去掉 book。 */
export interface ReaderPage {
  locator: Locator;
  /** 必填。null 为无查询，"" 保留问号，非空串保留原始转义。 */
  query: string | null;
  theme: Theme;
  background: string;
  reveal: Pick<Reveal, "requestId" | "highlight"> | null;
}

/** 相对主窗口布局视口的 CSS 像素矩形。 */
export interface ReaderRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 可见视口、完整阅读区域及需让出的覆盖区。visible 为 false 时只预排版。 */
export interface ReaderLayout {
  viewport: ReaderRect;
  rect: ReaderRect;
  overlays: ReaderRect[];
  visible: boolean;
}

/** 同一绑定上的有序更新。layout 为 null 时立即隐藏并停用输入。 */
export type ReaderChange =
  | { kind: "load"; page: ReaderPage }
  | { kind: "layout"; layout: ReaderLayout | null }
  | { kind: "theme"; theme: Theme; background: string }
  | { kind: "confirm" }
  | { kind: "content"; message: Exclude<HostToContent, { type: "theme" }> };

/** 固定父页的文档状态。失败统一关闭，卸载结果由 reader_unmount 返回。 */
export type ReaderState =
  | { phase: "loading" }
  | { phase: "ready"; match: boolean }
  | { phase: "shown"; via: "target" | "confirm"; reveal: "none" | "found" }
  | { phase: "degraded"; via: "target" | "confirm"; reveal: "not-found" | "timeout" };

/** 主窗口回执。id 仅属于本次窗口加载，不依赖阅读视图。 */
export type WindowReply =
  | { kind: "back"; id: string; handled: boolean }
  | { kind: "save"; id: string; saved: boolean };

/**
 * 轮询事件。layout 回显更新序号，state/content 保留父页上行序号。
 * content 仍须经 parseContentMessage 和当前标签授权，不能作为原生控制事件。
 */
export type ReaderEvent =
  | { kind: "back"; id: string }
  | { kind: "save"; id: string }
  | { kind: "layout"; current: ReaderId; seq: number; visible: boolean }
  | { kind: "state"; current: ReaderId; seq: number; state: ReaderState }
  | { kind: "content"; current: ReaderId; seq: number; message: ReaderMessage }
  | { kind: "closed"; current: ReaderId };

/** captured 仅表示在期限内收到当前端口的位置，由主窗口核对后补 book。 */
export type ReaderUnload =
  | { position: "captured"; locator: PageLocator }
  | { position: "timeout" | "none" | "aborted" };

/** 仅限获授权的本地主窗口。每个命令仅接收一个 request，失败沿用 CommandError。 */
export interface MobileReaderCommands {
  /** 建立唯一隐藏视图并预留 doc。当前隐藏布局生效后才向父页下发 load。 */
  reader_mount: { args: { request: { session: SessionId; page: ReaderPage } }; result: ReaderId };
  /** seq 在整个 bind 内递增。仅接受换页请求时返回新预留的 doc。 */
  reader_update: { args: { request: { current: ReaderId; seq: number; change: ReaderChange } }; result: ReaderId };
  /** 按窗口单飞轮询，即使未挂载也继续接收和确认系统事件。 */
  reader_poll: { args: { request: { reply: WindowReply | null } }; result: ReaderEvent[] };
  /** 预留期取消布局并销毁，返回 none。已下发 load 时限时收尾。逻辑会话另行关闭。 */
  reader_unmount: { args: { request: { current: ReaderId; capture: boolean } }; result: ReaderUnload };
}
