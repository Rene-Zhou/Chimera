/**
 * 一个内容 iframe 元素与 bridge 的连接（protocol.ts “握手”）。
 *
 * - 每次 iframe 的 `load` 后：加载代次 +1，关闭旧端口，新建 MessageChannel，把 port2 以 `"*"` 发给
 *   **刚触发 load 的那次加载**的 `contentWindow`（sandbox 不透明 origin 无法指定目标；主界面 CSP 以
 *   `frame-src` 把 iframe 限定为内容 origin）。hello 的 `session` 是新的随机值，与地址凭证、IPC 授权值无关。
 * - 端口绑定到（iframe 元素、加载代次、BookId、会话凭证）。每条消息先经 {@link parseContentMessage}
 *   结构校验，再连同绑定交给处理函数；处理函数仍须按授权规则逐条判断。
 * - 主界面发起的跨文档导航：先关闭旧端口再设置 `src`（调用方负责在此之前用 `requestPosition` 取回位置，
 *   见 bridge README“导航时如立即关闭旧端口，可能收不到 pagehide 最后一次 position”）。
 *   只改锚点的同文档导航不会触发 `load`，调用方必须改用 `reveal`，不得调用 {@link navigate}。
 * - 主界面忽略 window 上的所有 message 事件：这里只监听端口。
 */
import { BRIDGE_PROTOCOL_VERSION, type ContentToHost, type HostToContent, type PageLocator } from "../../../bridge/protocol";
import { parseContentMessage } from "./validate";

export interface FrameBinding {
  readonly tabId: string;
  readonly bookId: string;
  readonly session: string;
  /** 加载代次：每次 load 与主界面发起的导航都递增。 */
  readonly generation: number;
  /** 发出消息的连接实例（iframe 元素换掉后是另一个实例）。 */
  readonly connection: FrameConnection;
}

export type MessageHandler = (message: ContentToHost, binding: FrameBinding) => void;

function handshakeId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

let nextRequestId = 1;
/** 全局递增的请求号（reveal / find）。 */
export function requestId(): number {
  nextRequestId = nextRequestId >= 2 ** 31 - 2 ? 1 : nextRequestId + 1;
  return nextRequestId;
}

export class FrameConnection {
  private port: MessagePort | null = null;
  private generation = 0;
  private closed = false;
  private readyGeneration = -1;
  private positionWaiters: ((locator: PageLocator | null) => void)[] = [];
  private readonly onLoad = () => this.handshake();

  constructor(
    private readonly iframe: HTMLIFrameElement,
    private readonly binding: Omit<FrameBinding, "generation" | "connection">,
    private readonly handler: MessageHandler,
  ) {
    iframe.addEventListener("load", this.onLoad);
  }

  /** 当前加载是否已收到 ready。 */
  get isReady(): boolean {
    return !this.closed && this.port !== null && this.readyGeneration === this.generation;
  }

  get currentGeneration(): number {
    return this.generation;
  }

  /** 已关闭（iframe 被移除、标签关闭或换书）。 */
  get isClosed(): boolean {
    return this.closed;
  }

  private handshake() {
    if (this.closed) return;
    this.generation += 1;
    this.closePort();
    const peer = this.iframe.contentWindow;
    if (!peer) return;
    const generation = this.generation;
    const channel = new MessageChannel();
    const port = channel.port1;
    port.onmessage = (event: MessageEvent) => {
      if (this.closed || this.port !== port || generation !== this.generation) return;
      const message = parseContentMessage(event.data);
      if (!message) return;
      if (message.type === "ready") this.readyGeneration = generation;
      if (message.type === "position") this.resolvePosition(message.payload.locator);
      this.handler(message, { ...this.binding, generation, connection: this });
    };
    this.port = port;
    peer.postMessage({ chimera: "hello", v: BRIDGE_PROTOCOL_VERSION, session: handshakeId() }, "*", [channel.port2]);
  }

  private closePort() {
    this.resolvePosition(null);
    this.port?.close();
    this.port = null;
    this.readyGeneration = -1;
  }

  private resolvePosition(locator: PageLocator | null) {
    const waiters = this.positionWaiters;
    this.positionWaiters = [];
    for (const w of waiters) w(locator);
  }

  /** 经端口发给本次加载的书页；未就绪时丢弃并返回 false。 */
  send(message: HostToContent): boolean {
    if (!this.isReady || !this.port) return false;
    this.port.postMessage(message);
    return true;
  }

  /** 请求书页立即上报位置，最多等待 `timeoutMs`。 */
  requestPosition(timeoutMs = 150): Promise<PageLocator | null> {
    if (!this.send({ type: "requestPosition", payload: {} })) return Promise.resolve(null);
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        this.positionWaiters = this.positionWaiters.filter((w) => w !== done);
        resolve(null);
      }, timeoutMs);
      const done = (locator: PageLocator | null) => {
        clearTimeout(timer);
        resolve(locator);
      };
      this.positionWaiters.push(done);
    });
  }

  /**
   * 主界面决定跨文档导航时（更新标签状态的同时）立即调用：关闭旧端口并递增加载代次，
   * 旧文档此后发来的消息与以旧代次为绑定的异步结果都失效，不必等到设置 src。
   */
  invalidate() {
    if (this.closed) return;
    this.closePort();
    this.generation += 1;
  }

  /** 跨文档导航：立即关闭旧端口，再设置 src；新文档 load 后重新握手。 */
  navigate(url: string) {
    if (this.closed) return;
    this.closePort();
    this.generation += 1;
    this.iframe.src = url;
  }

  /** iframe 被移除或换书：关闭端口，不再处理任何消息。 */
  close() {
    if (this.closed) return;
    this.closePort();
    this.closed = true;
    this.iframe.removeEventListener("load", this.onLoad);
  }
}
