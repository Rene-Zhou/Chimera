// @ts-check
/**
 * Chimera 移动端阅读容器的固定顶层脚本（WP4.2b 原型，产品未启用）。
 *
 * 本脚本只在固定顶层（iOS 的独立 WKContentWorld，Android 的 `http://reader.localhost` 页）运行，
 * 承载一个 `sandbox="allow-scripts"` 的正文 iframe，在原生信道与 bridge v1 的 MessagePort 之间转交消息。
 * - 原生信道（JSON 文本信封，带 bind 与单向递增 seq）与正文信道（每次 iframe load 新建的 MessagePort）分开，
 *   正文永远拿不到原生信道；Android 初始化之外，父页不监听 window message。
 * - 同一时刻只有一个活动文档。宿主每次 `load` 新建 iframe，先关闭旧端口、移除旧 iframe，
 *   旧文档代次（doc）与旧加载序号（load）的上下行消息一律丢弃。
 * - 只有宿主请求的首次加载、且 ready 的 path/query 与宿主已解析的目标一致时才自动揭页；
 *   书页自行导航或重新加载后保持隐藏，等宿主 `confirm`。主题可重发，旧 reveal 不重放。
 * 协议、时序和待原生验证项见 ../README.md。这里的检查是纵深防御，主界面仍按 bridge 协议逐条校验和授权。
 */
(() => {
  "use strict";

  /** @typedef {import("../../bridge/protocol").ContentToHost} ContentToHost */
  /** @typedef {import("../../bridge/protocol").HostToContent} HostToContent */
  /** @typedef {import("../../bridge/protocol").Hello} Hello */
  /** @typedef {import("../../bridge/protocol").ContentRemap} ContentRemap */
  /** @typedef {Record<string, unknown>} Obj */
  /** @typedef {{ css: string, remap: ContentRemap | null, requestId: number }} Theme */
  /** @typedef {{ requestId: number, locator: Obj, highlight: boolean }} Reveal */
  /** @typedef {{ type: string, payload: Obj }} Message */
  /** @typedef {{ last: number, timer: number, message: Message | null }} Slot */
  /** @typedef {"pending" | "found" | "not-found" | "timeout" | "none"} RevealState */
  /**
   * 当前活动文档。`load` 是本 iframe 的 load 事件计数（从 1 起），书页自行导航或重新加载都会递增。
   * @typedef {object} Frame
   * @property {number} doc
   * @property {HTMLIFrameElement} iframe
   * @property {{ path: string, query: string | null }} expect
   * @property {number} load
   * @property {MessagePort | null} port
   * @property {boolean} ready
   * @property {boolean} matched
   * @property {boolean} confirmed
   * @property {Theme | null} theme
   * @property {boolean} themeAcked
   * @property {Reveal | null} reveal
   * @property {RevealState} revealState
   * @property {boolean} shown
   * @property {Set<number>} reveals
   * @property {Set<number>} finds
   * @property {number} positionWanted
   * @property {Map<string, Slot>} slots
   * @property {Map<string, number>} timers
   * @property {boolean} unloading
   * @property {boolean} dead
   */

  /** 原生信道协议版本。 */
  const SHELL = 1;
  /** @type {Hello["v"]} */
  const BRIDGE = 1;
  const MAX_ID = 2 ** 31 - 1;

  /** 父页地址决定平台和唯一的内容源。其他地址不启动。 */
  const ORIGINS = {
    "http://reader.localhost": { platform: "android", content: "http://chm.localhost" },
    "chimera-reader://localhost": { platform: "ios", content: "chm://localhost" },
  };

  /** 长度按 UTF-16 码元计。 */
  const LIMIT = {
    down: 1 << 20,
    ready: 4 << 20,
    up: 256 << 10,
    css: 512 << 10,
    url: 16 * 1024 + 512,
    label: 128,
    find: 4096,
    locator: 64 << 10,
    outstanding: 32,
    positionWanted: 4,
    coalesceMs: 100,
  };
  const TIMEOUTS = { readyMs: 15000, themeMs: 5000, revealMs: 3000, confirmMs: 10000, captureMs: 200 };
  const ENVELOPE = ["r", "bind", "seq", "kind"];
  /** 内容 → 主界面消息只转发这些顶层字段，深层结构由主界面 validate.ts 校验。 */
  const FIELDS = {
    ready: ["path", "query", "title", "headings"],
    themeApplied: ["requestId", "large"],
    navigate: ["href", "newTab"],
    position: ["locator"],
    selection: ["text", "locator"],
    revealResult: ["requestId", "found", "resolvedBy"],
    findResult: ["requestId", "index", "total"],
    key: ["key", "meta", "ctrl", "shift", "alt"],
    swipe: ["deltaX", "end", "wheel"],
    scroll: ["atTop", "atEnd", "direction"],
  };

  const now = () => performance.now();
  const own = Object.prototype.hasOwnProperty;

  /** @param {unknown} v @returns {v is Obj} */
  function isObj(v) {
    return typeof v === "object" && v !== null && Object.getPrototypeOf(v) === Object.prototype;
  }
  /** @param {unknown} v @param {number} max @param {number} [min] @returns {v is string} */
  function str(v, max, min = 0) {
    return typeof v === "string" && v.length >= min && v.length <= max;
  }
  /** @param {unknown} v @param {number} min @param {number} max @returns {v is number} */
  function int(v, min, max) {
    return typeof v === "number" && Number.isInteger(v) && v >= min && v <= max;
  }
  /** @param {unknown} v @returns {v is boolean} */
  function bool(v) {
    return typeof v === "boolean";
  }
  /** @param {Obj} o @param {readonly string[]} keys */
  function onlyKeys(o, keys) {
    return Object.keys(o).every(k => keys.includes(k));
  }
  /** @param {unknown} v */
  function color(v) {
    return typeof v === "string" && /^#[0-9a-fA-F]{6}$/.test(v);
  }

  /**
   * 估算 JSON 文本长度。只接受普通对象、数组、字符串、有限数字、布尔和 null，层级不超过 12；
   * 超过上限或含其他值（Map、ArrayBuffer、循环引用等）时返回 -1，避免序列化前先复制超大值。
   * @param {unknown} value @param {number} limit
   */
  function measure(value, limit) {
    let total = 0;
    /** @param {unknown} v @param {number} depth @returns {boolean} */
    const walk = (v, depth) => {
      if (total > limit || depth > 12) return false;
      if (v === null || typeof v === "boolean") total += 5;
      else if (typeof v === "number") {
        if (!Number.isFinite(v)) return false;
        total += 24;
      } else if (typeof v === "string") total += v.length + 2;
      else if (Array.isArray(v)) {
        total += 2;
        for (let i = 0; i < v.length; i++) {
          total += 1;
          if (!walk(v[i], depth + 1)) return false;
        }
      } else if (isObj(v)) {
        total += 2;
        for (const k of Object.keys(v)) {
          if (v[k] === undefined) continue;
          total += k.length + 4;
          if (!walk(v[k], depth + 1)) return false;
        }
      } else return false;
      return total <= limit;
    };
    return walk(value, 0) ? total : -1;
  }

  /** 令牌桶：容量 capacity，每秒补充 rate。 */
  /** @param {number} capacity @param {number} rate */
  function bucket(capacity, rate) {
    let tokens = capacity, last = now();
    /** @param {number} [cost] */
    return (cost = 1) => {
      const t = now();
      tokens = Math.min(capacity, tokens + (t - last) * rate / 1000);
      last = t;
      if (tokens < cost) return false;
      tokens -= cost;
      return true;
    };
  }

  function token() {
    const bytes = crypto.getRandomValues(new Uint8Array(16));
    return Array.from(bytes, b => b.toString(16).padStart(2, "0")).join("");
  }

  /** 与 bridge 的 pagePath 相同：书根之后的路径解码一次，再转义会与 Locator 表示冲突的序列。 */
  /** @param {string} relative */
  function pagePath(relative) {
    try {
      return decodeURIComponent(relative).replaceAll("%25", "%2525").replaceAll("%23", "%2523").replaceAll("#", "%23");
    } catch {
      return relative;
    }
  }

  const where = location.protocol + "//" + location.host;
  const origin = own.call(ORIGINS, where) ? ORIGINS[/** @type {keyof typeof ORIGINS} */ (where)] : null;
  if (!origin || window !== window.top || location.pathname !== "/index.html" || location.search !== "") return;
  const CONTENT = origin.content;

  const S = {
    /** @type {string | null} */
    bind: null,
    prefix: "",
    /** 书根的路径部分，不含末尾斜杠，例如 `/<BookId>/<凭证>`。 */
    root: "",
    label: "Chimera",
    t: { ...TIMEOUTS },
    inSeq: 0,
    outSeq: 0,
    /** 宿主最近一次 load 的文档代次。 */
    doc: 0,
    /** @type {Frame | null} */
    frame: null,
    /** @type {(text: string) => void} */
    post: () => {},
    navigate: bucket(8, 2),
    key: bucket(30, 15),
    swipe: bucket(120, 120),
    bytes: bucket(2 << 20, 1 << 20),
    /** 书页自行导航与重新加载（不含宿主发起的加载）。 */
    selfLoads: bucket(8, 1),
  };

  /** @type {HTMLElement} */
  let stage;

  // ───────────────────────── 原生信道 ─────────────────────────

  /**
   * 发送一条上行信封。seq 只在实际发出时递增。`budget` 为 true 时计入书页主动消息的字节预算。
   * @param {string} kind @param {Obj} fields @param {number} [limit] @param {boolean} [budget]
   */
  function emit(kind, fields, limit = LIMIT.up, budget = false) {
    if (S.bind === null || S.outSeq >= Number.MAX_SAFE_INTEGER) return false;
    let text;
    try {
      text = JSON.stringify({ r: SHELL, bind: S.bind, seq: S.outSeq + 1, kind, ...fields });
    } catch {
      return false;
    }
    if (text.length > limit || (budget && !S.bytes(text.length))) return false;
    S.outSeq += 1;
    S.post(text);
    return true;
  }

  /** 解析下行信封：结构完整、bind 格式正确、seq 为正的安全整数。 */
  /** @param {unknown} text @returns {Obj | null} */
  function envelope(text) {
    if (!str(text, LIMIT.down, 2)) return null;
    let m;
    try {
      m = JSON.parse(text);
    } catch {
      return null;
    }
    if (!isObj(m) || m.r !== SHELL || !str(m.kind, 32, 1) || !int(m.seq, 1, Number.MAX_SAFE_INTEGER)) return null;
    if (typeof m.bind !== "string" || !/^[A-Za-z0-9_-]{16,128}$/.test(m.bind)) return null;
    return m;
  }

  /**
   * 只接受一次完整合法的 init。prefix 必须属于本平台的内容源，形如 `<内容源>/<BookId>/<凭证>/`。
   * @param {unknown} text @param {(text: string) => void} post
   */
  function acceptInit(text, post) {
    if (S.bind !== null || S.frame || stage.childElementCount || window.length) return false;
    const m = envelope(text);
    if (!m || m.kind !== "init" || m.seq !== 1 || !onlyKeys(m, [...ENVELOPE, "prefix", "label", "timeouts"])) return false;
    if (!str(m.prefix, 256) || !m.prefix.startsWith(CONTENT + "/")) return false;
    const rest = m.prefix.slice(CONTENT.length);
    if (!/^\/[0-9a-f]{64}\/[A-Za-z0-9_-]{43}\/$/.test(rest)) return false;
    if (m.label !== undefined && !str(m.label, LIMIT.label, 1)) return false;
    const t = { ...TIMEOUTS };
    if (m.timeouts !== undefined) {
      const given = m.timeouts;
      if (!isObj(given) || !onlyKeys(given, Object.keys(TIMEOUTS))) return false;
      for (const k of /** @type {(keyof typeof TIMEOUTS)[]} */ (Object.keys(given))) {
        const v = given[k];
        if (!int(v, 50, 60000)) return false;
        t[k] = v;
      }
    }
    S.bind = /** @type {string} */ (m.bind);
    S.inSeq = /** @type {number} */ (m.seq);
    S.prefix = m.prefix;
    S.root = rest.slice(0, -1);
    S.label = m.label === undefined ? S.label : m.label;
    S.t = t;
    S.post = post;
    emit("attached", { bridge: BRIDGE });
    return true;
  }

  /** 处理 init 之后的下行信封。返回是否接受。 */
  /** @param {unknown} text */
  function receive(text) {
    if (S.bind === null) return false;
    const m = envelope(text);
    if (!m || m.bind !== S.bind || /** @type {number} */ (m.seq) <= S.inSeq) return false;
    S.inSeq = /** @type {number} */ (m.seq);
    switch (m.kind) {
      case "load": return onLoad(m);
      case "theme": return onTheme(m);
      case "confirm": return onConfirm(m);
      case "content": return onContentCommand(m);
      case "unload": return onUnload(m);
      default: return false;
    }
  }

  // ───────────────────────── 下行命令 ─────────────────────────

  /**
   * 宿主已解析的目标。原样设置 src，保留原始转义与查询；规范化后仍须位于本会话前缀下。
   * @param {unknown} url
   * @returns {{ url: string, expect: { path: string, query: string | null } } | undefined}
   */
  function target(url) {
    // eslint-disable-next-line no-control-regex
    if (!str(url, LIMIT.url, 1) || !url.startsWith(S.prefix) || /[\u0000- \u007f\\]/.test(url)) return undefined;
    let parsed;
    try {
      parsed = new URL(url);
    } catch {
      return undefined;
    }
    if (parsed.username || parsed.password) return undefined;
    const doc = parsed.href.split("#", 1)[0];
    if (!doc.startsWith(S.prefix) || !parsed.pathname.startsWith(S.root + "/")) return undefined;
    const relative = parsed.pathname.slice(S.root.length);
    if (relative === "/" || relative.toLowerCase().startsWith("/_chimera/")) return undefined;
    const q = doc.indexOf("?");
    return { url, expect: { path: pagePath(relative), query: q < 0 ? null : doc.slice(q + 1) } };
  }

  /** @param {unknown} v @returns {Theme | null | undefined} null 表示未提供，undefined 表示不合法 */
  function parseTheme(v) {
    if (v === undefined) return null;
    if (!isObj(v) || !onlyKeys(v, ["css", "remap", "requestId"]) || !str(v.css, LIMIT.css) || !int(v.requestId, 1, MAX_ID)) return undefined;
    const r = v.remap;
    if (r === null) return { css: v.css, remap: null, requestId: v.requestId };
    if (!isObj(r) || !onlyKeys(r, ["paper", "ink", "link", "dark"]) || !color(r.paper) || !color(r.ink) || !color(r.link) || !bool(r.dark)) return undefined;
    return { css: v.css, remap: { paper: /** @type {string} */ (r.paper), ink: /** @type {string} */ (r.ink), link: /** @type {string} */ (r.link), dark: r.dark }, requestId: v.requestId };
  }

  /** @param {unknown} v @returns {Reveal | null | undefined} */
  function parseReveal(v) {
    if (v === undefined) return null;
    if (!isObj(v) || !onlyKeys(v, ["requestId", "locator", "highlight"]) || !int(v.requestId, 1, MAX_ID) || !bool(v.highlight)) return undefined;
    const l = v.locator;
    if (!isObj(l) || !str(l.path, 4096, 1) || !l.path.startsWith("/") || "book" in l || measure(l, LIMIT.locator) < 0) return undefined;
    return { requestId: v.requestId, locator: l, highlight: v.highlight };
  }

  /** @param {unknown} v @returns {string | null | undefined} */
  function parseBackground(v) {
    if (v === undefined) return null;
    return color(v) ? /** @type {string} */ (v) : undefined;
  }

  /** @param {string | null} paper */
  function paint(paper) {
    if (paper) document.documentElement.style.setProperty("--chimera-reader-paper", paper);
  }

  /** @param {Obj} m */
  function onLoad(m) {
    if (!int(m.doc, 1, Number.MAX_SAFE_INTEGER) || m.doc <= S.doc) return false;
    const doc = m.doc;
    if (S.frame) supersede(S.frame);
    S.doc = doc;
    const t = target(m.url), theme = parseTheme(m.theme), reveal = parseReveal(m.reveal), paper = parseBackground(m.background);
    if (!onlyKeys(m, [...ENVELOPE, "doc", "url", "theme", "background", "reveal"]) || !t || theme === undefined || reveal === undefined || paper === undefined) {
      emit("state", { doc, phase: "failed", reason: "bad-load" });
      return true;
    }
    paint(paper);
    create(doc, t, theme, reveal);
    return true;
  }

  /** @param {Obj} m */
  function onTheme(m) {
    const frame = S.frame;
    if (!frame || m.doc !== frame.doc || frame.unloading || !onlyKeys(m, [...ENVELOPE, "doc", "theme", "background"])) return false;
    const theme = parseTheme(m.theme), paper = parseBackground(m.background);
    if (!theme || paper === undefined) return false;
    paint(paper);
    frame.theme = theme;
    if (frame.ready) sendTheme(frame);
    return true;
  }

  /** 宿主确认书页自行导航或与目标不符的文档可以揭页。确认只对当前 load 有效，不触发旧 reveal。 */
  /** @param {Obj} m */
  function onConfirm(m) {
    const frame = S.frame;
    if (!frame || m.doc !== frame.doc || m.load !== frame.load || !onlyKeys(m, [...ENVELOPE, "doc", "load"])) return false;
    if (!frame.ready || frame.matched || frame.confirmed || frame.unloading) return false;
    frame.confirmed = true;
    disarm(frame, "confirm");
    advance(frame);
    return true;
  }

  /** 宿主经父页发给当前文档的 bridge v1 消息。主题走 theme 命令。 */
  /** @param {Obj} m */
  function onContentCommand(m) {
    const frame = S.frame;
    if (!frame || m.doc !== frame.doc || m.load !== frame.load || !frame.ready || !frame.port || frame.unloading) return false;
    if (!onlyKeys(m, [...ENVELOPE, "doc", "load", "message"]) || !isObj(m.message) || !onlyKeys(m.message, ["type", "payload"])) return false;
    const { type, payload } = m.message;
    /** @type {HostToContent} */
    let message;
    if (type === "reveal") {
      const reveal = parseReveal(payload);
      if (!reveal) return false;
      track(frame.reveals, reveal.requestId);
      message = { type, payload: { requestId: reveal.requestId, locator: /** @type {never} */ (reveal.locator), highlight: reveal.highlight } };
    } else if (type === "find") {
      if (!isObj(payload) || !onlyKeys(payload, ["requestId", "query", "direction"]) || !int(payload.requestId, 1, MAX_ID)
        || !str(payload.query, LIMIT.find) || (payload.direction !== "next" && payload.direction !== "prev")) return false;
      track(frame.finds, payload.requestId);
      message = { type, payload: { requestId: payload.requestId, query: payload.query, direction: payload.direction } };
    } else if (type === "requestPosition") {
      if (!isObj(payload) || Object.keys(payload).length) return false;
      frame.positionWanted = Math.min(frame.positionWanted + 1, LIMIT.positionWanted);
      message = { type, payload: {} };
    } else return false;
    frame.port.postMessage(message);
    return true;
  }

  /**
   * 隐藏并卸载当前文档。capture 时先取回位置（最多 captureMs），应答不受限频影响；收尾状态总会上报。
   * @param {Obj} m
   */
  function onUnload(m) {
    if (m.doc !== S.doc || !onlyKeys(m, [...ENVELOPE, "doc", "capture"]) || (m.capture !== undefined && !bool(m.capture))) return false;
    const frame = S.frame;
    if (!frame) {
      emit("state", { doc: S.doc, phase: "unloaded", position: "none" });
      return true;
    }
    if (frame.unloading) return false;
    frame.unloading = true;
    hide(frame);
    for (const name of ["ready", "theme", "reveal", "confirm"]) disarm(frame, name);
    for (const slot of frame.slots.values()) clearTimeout(slot.timer);
    frame.slots.clear();
    if (m.capture && frame.ready && frame.port) {
      frame.positionWanted = Math.min(frame.positionWanted + 1, LIMIT.positionWanted);
      frame.port.postMessage({ type: "requestPosition", payload: {} });
      arm(frame, "capture", S.t.captureMs, () => finishUnload(frame, "timeout"));
    } else finishUnload(frame, "none");
    return true;
  }

  /** @param {Set<number>} set @param {number} id */
  function track(set, id) {
    set.delete(id);
    set.add(id);
    if (set.size > LIMIT.outstanding) set.delete(/** @type {number} */ (set.values().next().value));
  }

  // ───────────────────────── 活动文档 ─────────────────────────

  /**
   * @param {number} doc
   * @param {{ url: string, expect: { path: string, query: string | null } }} t
   * @param {Theme | null} theme @param {Reveal | null} reveal
   */
  function create(doc, t, theme, reveal) {
    const iframe = document.createElement("iframe");
    iframe.setAttribute("sandbox", "allow-scripts");
    iframe.setAttribute("referrerpolicy", "no-referrer");
    iframe.title = S.label;
    /** @type {Frame} */
    const frame = {
      doc, iframe, expect: t.expect, load: 0, port: null, ready: false, matched: false, confirmed: false,
      theme, themeAcked: false, reveal, revealState: "none", shown: false, reveals: new Set(), finds: new Set(),
      positionWanted: 0, slots: new Map(), timers: new Map(), unloading: false, dead: false,
    };
    hide(frame);
    iframe.addEventListener("load", () => onFrameLoad(frame));
    // 插入前设置 src，避免先为初始 about:blank 触发 load。
    iframe.src = t.url;
    stage.append(iframe);
    S.frame = frame;
    emit("state", { doc, phase: "loading" });
    arm(frame, "ready", S.t.readyMs, () => fail(frame, "ready-timeout"));
  }

  /** 每次 iframe load 都是一份新文档：关闭旧端口，新建端口并重新握手。 */
  /** @param {Frame} frame */
  function onFrameLoad(frame) {
    if (frame.dead || S.frame !== frame) return;
    if (frame.unloading) return finishUnload(frame, "none");
    if (frame.load >= 1 && !S.selfLoads()) return fail(frame, "load-limit");
    frame.load += 1;
    resetLoad(frame);
    if (frame.load > 1) emit("state", { doc: frame.doc, load: frame.load, phase: "loading" });
    const peer = frame.iframe.contentWindow;
    if (!peer) return fail(frame, "no-window");
    const channel = new MessageChannel();
    const port = channel.port1;
    const load = frame.load;
    port.onmessage = event => onContentMessage(frame, load, port, event.data);
    frame.port = port;
    /** @type {Hello} */
    const hello = { chimera: "hello", v: BRIDGE, session: token() };
    peer.postMessage(hello, "*", [channel.port2]);
    arm(frame, "ready", S.t.readyMs, () => fail(frame, "ready-timeout"));
  }

  /** @param {Frame} frame */
  function resetLoad(frame) {
    frame.port?.close();
    frame.port = null;
    hide(frame);
    frame.ready = frame.matched = frame.confirmed = frame.themeAcked = frame.shown = false;
    if (frame.load > 1) frame.reveal = null;
    frame.revealState = "none";
    frame.reveals.clear();
    frame.finds.clear();
    frame.positionWanted = 0;
    for (const slot of frame.slots.values()) clearTimeout(slot.timer);
    frame.slots.clear();
    for (const name of ["ready", "theme", "reveal", "confirm"]) disarm(frame, name);
  }

  /** @param {Frame} frame */
  function hide(frame) {
    const el = frame.iframe;
    el.dataset.state = "hidden";
    el.setAttribute("inert", "");
    el.setAttribute("aria-hidden", "true");
  }

  /** @param {Frame} frame @param {string} name @param {number} ms @param {() => void} fire */
  function arm(frame, name, ms, fire) {
    disarm(frame, name);
    frame.timers.set(name, window.setTimeout(() => {
      frame.timers.delete(name);
      if (!frame.dead) fire();
    }, ms));
  }

  /** @param {Frame} frame @param {string} name */
  function disarm(frame, name) {
    const id = frame.timers.get(name);
    if (id !== undefined) clearTimeout(id);
    frame.timers.delete(name);
  }

  /** @param {Frame} frame */
  function destroy(frame) {
    if (frame.dead) return;
    frame.dead = true;
    for (const id of frame.timers.values()) clearTimeout(id);
    frame.timers.clear();
    for (const slot of frame.slots.values()) clearTimeout(slot.timer);
    frame.slots.clear();
    frame.port?.close();
    frame.port = null;
    frame.iframe.remove();
    if (S.frame === frame) S.frame = null;
  }

  /** @param {Frame} frame @param {string} reason */
  function fail(frame, reason) {
    if (frame.unloading) return finishUnload(frame, "none");
    const load = frame.load;
    destroy(frame);
    emit("state", { doc: frame.doc, ...(load ? { load } : {}), phase: "failed", reason });
  }

  /** 新的 load 替换当前文档。正在卸载时补发收尾状态。 */
  /** @param {Frame} frame */
  function supersede(frame) {
    if (frame.unloading) finishUnload(frame, "aborted");
    else destroy(frame);
  }

  /** @param {Frame} frame @param {"captured" | "timeout" | "none" | "aborted"} position */
  function finishUnload(frame, position) {
    if (frame.dead) return;
    const load = frame.load;
    destroy(frame);
    emit("state", { doc: frame.doc, ...(load ? { load } : {}), phase: "unloaded", position });
  }

  /** @param {Frame} frame */
  function sendTheme(frame) {
    if (!frame.port || !frame.theme) return;
    frame.themeAcked = false;
    const { css, remap, requestId } = frame.theme;
    frame.port.postMessage({ type: "theme", payload: { css, remap, requestId } });
    if (!frame.shown) arm(frame, "theme", S.t.themeMs, () => fail(frame, "theme-timeout"));
  }

  /** 揭页条件：ready、主题已确认、（宿主目标一致或已确认）、初次定位已结束。 */
  /** @param {Frame} frame */
  function advance(frame) {
    if (frame.dead || frame.shown || frame.unloading || !frame.ready || !frame.themeAcked) return;
    if (!frame.matched && !frame.confirmed) return;
    if (frame.revealState === "pending") {
      if (frame.timers.has("reveal") || !frame.reveal || !frame.port) return;
      const { requestId, locator, highlight } = frame.reveal;
      track(frame.reveals, requestId);
      frame.port.postMessage({ type: "reveal", payload: { requestId, locator, highlight } });
      arm(frame, "reveal", S.t.revealMs, () => {
        frame.reveals.delete(requestId);
        frame.reveal = null;
        frame.revealState = "timeout";
        advance(frame);
      });
      return;
    }
    show(frame);
  }

  /** found / none 计为揭页成功（shown）；定位失败或超时为降级显示（degraded），不计入可读时间。 */
  /** @param {Frame} frame */
  function show(frame) {
    if (frame.shown || frame.unloading || frame.dead) return;
    for (const name of ["theme", "reveal", "confirm"]) disarm(frame, name);
    frame.shown = true;
    const el = frame.iframe;
    el.dataset.state = "shown";
    el.removeAttribute("inert");
    el.removeAttribute("aria-hidden");
    const reveal = frame.revealState === "pending" ? "none" : frame.revealState;
    const ok = reveal === "found" || reveal === "none";
    emit("state", { doc: frame.doc, load: frame.load, phase: ok ? "shown" : "degraded", reveal, via: frame.matched ? "target" : "confirm" });
  }

  // ───────────────────────── 正文信道（bridge v1 端口）─────────────────────────

  /** 结构与长度的初筛：只认 bridge v1 的消息类型和顶层字段。 */
  /** @param {unknown} data @returns {Message | null} */
  function contentMessage(data) {
    if (!isObj(data) || typeof data.type !== "string" || !own.call(FIELDS, data.type) || !isObj(data.payload)) return null;
    const type = /** @type {keyof typeof FIELDS} */ (data.type);
    const p = data.payload;
    let ok;
    switch (type) {
      case "ready":
        // eslint-disable-next-line no-control-regex
        ok = str(p.path, 4096, 1) && p.path.startsWith("/") && !p.path.includes("#") && !/[\u0000-\u001f\u007f]/.test(p.path)
          && str(p.title, 512) && Array.isArray(p.headings) && p.headings.length <= 2000
          && (p.query === undefined || p.query === null || str(p.query, LIMIT.url));
        break;
      case "themeApplied": ok = int(p.requestId, 0, MAX_ID) && bool(p.large); break;
      case "navigate": ok = str(p.href, LIMIT.url, 1) && bool(p.newTab); break;
      case "position": ok = isObj(p.locator); break;
      case "selection": ok = str(p.text, 16384) && (p.locator === null || isObj(p.locator)); break;
      case "revealResult":
        ok = int(p.requestId, 1, MAX_ID) && bool(p.found)
          && (p.resolvedBy === "fragment" || p.resolvedBy === "quote" || p.resolvedBy === "css" || p.resolvedBy === "progress" || p.resolvedBy === "none");
        break;
      case "findResult": ok = int(p.requestId, 1, MAX_ID) && int(p.total, 0, 100000) && int(p.index, 0, p.total); break;
      case "key": ok = str(p.key, 32, 1) && bool(p.meta) && bool(p.ctrl) && bool(p.shift) && bool(p.alt); break;
      case "swipe":
        ok = typeof p.deltaX === "number" && Number.isFinite(p.deltaX) && Math.abs(p.deltaX) <= 100000
          && bool(p.end) && (p.wheel === undefined || p.wheel === true);
        break;
      case "scroll": ok = bool(p.atTop) && bool(p.atEnd) && (p.direction === "up" || p.direction === "down" || p.direction === null); break;
    }
    if (!ok) return null;
    /** @type {Obj} */
    const payload = {};
    for (const k of FIELDS[type]) if (p[k] !== undefined) payload[k] = p[k];
    return measure(payload, type === "ready" ? LIMIT.ready : LIMIT.up) < 0 ? null : { type, payload };
  }

  /**
   * @param {Frame} frame @param {number} load @param {MessagePort} port @param {unknown} data
   */
  function onContentMessage(frame, load, port, data) {
    if (frame.dead || S.frame !== frame || frame.port !== port || frame.load !== load) return;
    const message = contentMessage(data);
    if (!message) return;
    if (frame.unloading) {
      if (message.type === "position" && frame.positionWanted > 0) {
        frame.positionWanted -= 1;
        forward(frame, message);
        finishUnload(frame, "captured");
      }
      return;
    }
    const p = message.payload;
    switch (message.type) {
      case "ready": return onReady(frame, message);
      case "themeApplied": {
        if (!frame.ready || !frame.theme || frame.themeAcked || p.requestId !== frame.theme.requestId) return;
        frame.themeAcked = true;
        disarm(frame, "theme");
        forward(frame, message);
        return advance(frame);
      }
      case "revealResult": {
        const id = /** @type {number} */ (p.requestId);
        if (!frame.reveals.delete(id)) return;
        forward(frame, message);
        if (frame.revealState === "pending" && frame.reveal?.requestId === id && frame.timers.has("reveal")) {
          disarm(frame, "reveal");
          frame.reveal = null;
          frame.revealState = p.found ? "found" : "not-found";
          advance(frame);
        }
        return;
      }
      case "findResult":
        if (frame.finds.delete(/** @type {number} */ (p.requestId))) forward(frame, message);
        return;
      case "position":
        if (frame.positionWanted > 0) {
          // 对 requestPosition 与卸载取位置的应答：立即转发，不合并、不计预算。
          frame.positionWanted -= 1;
          const slot = frame.slots.get("position");
          if (slot) {
            clearTimeout(slot.timer);
            slot.timer = 0;
            slot.message = null;
            slot.last = now();
          }
          forward(frame, message);
          return;
        }
        return coalesce(frame, message);
      case "scroll":
      case "selection":
        return coalesce(frame, message);
      case "navigate":
        if (S.navigate()) forward(frame, message, true);
        return;
      case "key":
        if (S.key()) forward(frame, message, true);
        return;
      case "swipe":
        if (S.swipe()) forward(frame, message, true);
        return;
    }
  }

  /** @param {Frame} frame @param {Message} message */
  function onReady(frame, message) {
    if (frame.ready) return;
    if (!emit("content", { doc: frame.doc, load: frame.load, message }, LIMIT.ready)) return;
    const p = message.payload;
    frame.ready = true;
    disarm(frame, "ready");
    // 只有宿主请求的首次加载可以凭目标自动揭页；旧版未报告 query 时不能确认文档身份。
    frame.matched = frame.load === 1 && p.path === frame.expect.path && p.query !== undefined && p.query === frame.expect.query;
    frame.revealState = frame.matched && frame.reveal ? "pending" : "none";
    emit("state", { doc: frame.doc, load: frame.load, phase: "ready", match: frame.matched });
    if (frame.theme) sendTheme(frame);
    else frame.themeAcked = true;
    if (!frame.matched) arm(frame, "confirm", S.t.confirmMs, () => fail(frame, "confirm-timeout"));
    advance(frame);
  }

  /** @param {Frame} frame @param {Message} message @param {boolean} [budget] */
  function forward(frame, message, budget = false) {
    return emit("content", { doc: frame.doc, load: frame.load, message }, LIMIT.up, budget);
  }

  /** 位置、滚动状态和选区只保留最新值，每类至多每 coalesceMs 转发一次。 */
  /** @param {Frame} frame @param {Message} message */
  function coalesce(frame, message) {
    let slot = frame.slots.get(message.type);
    if (!slot) frame.slots.set(message.type, slot = { last: -Infinity, timer: 0, message: null });
    slot.message = message;
    if (slot.timer) return;
    const s = slot;
    const flush = () => {
      s.timer = 0;
      const pending = s.message;
      s.message = null;
      if (!pending || frame.dead || S.frame !== frame) return;
      s.last = now();
      forward(frame, pending, true);
    };
    const wait = s.last + LIMIT.coalesceMs - now();
    if (wait <= 0) flush();
    else s.timer = window.setTimeout(flush, Math.ceil(wait));
  }

  // ───────────────────────── 平台入口 ─────────────────────────

  /**
   * iOS：本脚本由原生以仅主帧的 WKUserScript 注入独立 WKContentWorld，`chimeraReader` 处理器只注册在该世界。
   * 原生用 callAsyncJavaScript 在同一世界调用 `chimeraReaderReceive(text)`，返回是否接受。
   * @param {{ postMessage: (text: string) => void }} handler
   */
  function ios(handler) {
    const send = handler.postMessage.bind(handler);
    /** @param {unknown} text */
    const receiveText = text => (S.bind === null ? acceptInit(text, send) : receive(text));
    Object.defineProperty(globalThis, "chimeraReaderReceive", { value: receiveText });
    send(JSON.stringify({ r: SHELL, kind: "boot" }));
  }

  /**
   * Android：固定顶层加载完成、尚无 iframe 时，只接受一次原生经 postWebMessage 投递到精确内容源的初始化：
   * 可信事件、source 为 null、恰好一个端口、完整合法的 init 信封。随后移除 window 监听，只用该端口通信。
   */
  function android() {
    /** @param {MessageEvent} event */
    const onInit = event => {
      if (S.bind !== null || S.frame || stage.childElementCount || window.length || document.readyState !== "complete") return;
      if (!event.isTrusted || event.source !== null || event.ports.length !== 1 || typeof event.data !== "string") return;
      const port = event.ports[0];
      if (!acceptInit(event.data, text => port.postMessage(text))) {
        port.close();
        return;
      }
      event.stopImmediatePropagation();
      removeEventListener("message", onInit, true);
      port.onmessage = e => {
        receive(e.data);
      };
    };
    addEventListener("message", onInit, true);
  }

  function start() {
    const el = document.getElementById("stage");
    if (!el || el.dataset.reader) return;
    el.dataset.reader = "attached";
    stage = el;
    const scope = /** @type {{ webkit?: { messageHandlers?: Record<string, { postMessage?: unknown } | undefined> } }} */ (
      /** @type {unknown} */ (globalThis));
    const handler = scope.webkit?.messageHandlers?.chimeraReader;
    if (handler && typeof handler.postMessage === "function") ios(/** @type {{ postMessage: (text: string) => void }} */ (handler));
    else if (origin?.platform === "android") android();
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start, { once: true });
  else start();
})();
