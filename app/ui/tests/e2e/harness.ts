/**
 * 前端测试支架：在浏览器中模拟 IPC（window.chimeraInvoke），书页来自 A 层样本（fixtures/chm-src），
 * 由 page.route 在进程内应答，并像 chimera-content 一样在 <head> 起始处注入真实的 bridge.js。
 * iframe 是真实的 sandbox="allow-scripts" 跨源文档，握手与授权都走产品代码。
 */
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page } from "@playwright/test";

const here = dirname(fileURLToPath(import.meta.url));
const FIXTURES = join(here, "../../../../fixtures/chm-src");
const BRIDGE = join(here, "../../../bridge/dist/_chimera/bridge.js");
export const ORIGIN = "https://chm.test/";

interface Node { query?: string; image_number?: number; title: string; path: string | null; fragment?: string | null; children?: Node[] }
interface BookDef { key: string; id: string; file: string; title: string; dir: string; defaultPage: string; toc: Node[]; index: Node[]; extra: Record<string, string> }

const SIGNAL = "1".repeat(64);
const ANCHORS = "2".repeat(64);

/** 页面内脚本：截获 hello 端口，发送一串非法消息后再发一条合法的 ready。不加载 bridge.js。 */
const EVIL = `<!-- no-bridge --><!doctype html><html><head><meta charset="utf-8"><title>Evil</title></head><body>
<h1>Evil</h1><button id="go">go</button>
<script>
const base = location.href.replace(/[^/]*$/, "");
addEventListener("message", (e) => {
  if (!e.data || e.data.chimera !== "hello" || !e.ports[0]) return;
  const port = e.ports[0];
  const send = (m) => port.postMessage(m);
  send({ type: "ready", payload: { path: "/evil.htm", title: "BAD-1", headings: [{ level: 9, text: "x", locator: { path: "/evil.htm", css: "body" } }] } });
  send({ type: "ready", payload: { path: "evil.htm", title: "BAD-2", headings: [] } });
  send({ type: "ready", payload: { path: "/evil.htm", title: "x".repeat(600), headings: [] } });
  send({ type: "nonsense", payload: {} });
  send("string");
  send({ type: "navigate", payload: { href: "${ORIGIN}${ANCHORS}/TOKEN-OTHER/index.htm", newTab: true } });
  send({ type: "navigate", payload: { href: "${ORIGIN}${SIGNAL}/TOKEN-OTHER/_chimera/open-book?file=anchors.chm&path=%2Findex.htm", newTab: false } });
  send({ type: "navigate", payload: { href: base + "_chimera/smoke", newTab: true } });
  send({ type: "navigate", payload: { href: base + "%5Fchimera/open-book?file=anchors.chm&path=%2Findex.htm", newTab: true } });
  send({ type: "navigate", payload: { href: "file:///etc/passwd", newTab: true } });
  send({ type: "navigate", payload: { href: "http://ipc.localhost/library_list", newTab: true } });
  send({ type: "key", payload: { key: "o", meta: true, ctrl: true, shift: false, alt: false } });
  send({ type: "ready", payload: { path: "/evil.htm", title: "EVIL-OK", headings: [] } });
  window.parent.postMessage({ type: "navigate", payload: { href: "https://example.com/forged", newTab: false } }, "*");
  document.getElementById("go").onclick = () => send({ type: "navigate", payload: { href: base + "beacon.htm", newTab: false } });
  // 旧端口重放：离开页面时经旧端口发外链与新标签请求，主界面必须已关闭该端口。
  addEventListener("pagehide", () => {
    send({ type: "navigate", payload: { href: "https://example.com/replayed", newTab: false } });
    send({ type: "navigate", payload: { href: base + "log.htm", newTab: true } });
  });
  document.body.dataset.connected = "1";
}, true);
</script></body></html>`;

const LINKS = `<!doctype html><html><head><meta charset="utf-8"><title>Links</title></head><body style="margin:0">
<h1>Links</h1>
<a id="query" href="links.htm?view=2&amp;source=a%23b#second">Query</a>
<p><a id="a1" href="#first">to first</a> <a id="a2" href="#second">to second</a> <a id="beacon" href="beacon.htm">Beacon page</a></p>
<p><a id="cross" href="${ORIGIN}${SIGNAL}/__BASE__/_chimera/open-book?file=anchors.chm&amp;path=%2Fchapter.htm&amp;fragment=after-image">Other book</a></p>
<p><a id="slow" href="${ORIGIN}${SIGNAL}/__BASE__/_chimera/open-book?file=anchors.chm&amp;path=%2Findex.htm&amp;slow=1">Slow other book</a></p>
<p><a id="ext" href="https://example.com/rules?x=1">External site</a></p>
<p><a id="klink" href="__KLINK__">Related</a> <a id="alink" href="__ALINK__">Associated topics</a> <a id="alink-none" href="__ALINK_NONE__">Associated fallback</a></p>
<p><a id="reserved" href="__RESERVED__">Reserved</a></p>
<div style="height:1600px"></div><h2 id="first">First</h2><div style="height:1600px"></div><h2 id="second">Second</h2><div style="height:1600px"></div>
</body></html>`;

const MANY = `<!doctype html><html><head><meta charset="utf-8"><title>Many shutters</title></head><body>
<h1 id="top">Many shutters</h1>
<p>The first brass shutter is in the cellar.</p>
<div style="height:1500px"></div>
<p>Then a second brass shutter here, near the lamp.</p>
<div style="height:1500px"></div>
<p>A third brass shutter at the top.</p>
</body></html>`;

/** 显式写了白底黑字与彩色单元格的页面：检验颜色重映射（theme.remap）。 */
const COLORS = `<!doctype html><html><head><meta charset="utf-8"><title>Colors</title></head><body>
<h1>Colors</h1>
<p id="black" style="color:#000000">Explicit black text.</p>
<table><tr><td id="white" bgcolor="#ffffff">white cell</td><td id="tinted" style="background:#ffcc00">tinted cell</td></tr></table>
<p><font id="font" color="black">font tag</font></p>
</body></html>`;

/** 连续正文长页：检验手机阅读页首个向下滚动立即隐藏工具栏，且任意滚动位置都呈现可读正文。 */
const LONG = `<!doctype html><html><head><meta charset="utf-8"><title>Long reading</title></head><body>
<h1>Long reading</h1>
${Array.from({ length: 24 }, (_, i) => `${i % 6 === 0 ? `<h2>Section ${i / 6 + 1}</h2>` : ""}<p id="p${i + 1}">Paragraph ${i + 1}: The watchkeeper checks the signal shutter, logs the harbor bearing, and inspects the brass lamp glass before the evening fog settles across the outer breakwater.</p>`).join("\n")}
</body></html>`;

/** 跨书全库搜索用多处命中合成页（位于 Anchors 书中）。 */
const ANCHOR_NOTES = `<!doctype html><html><head><meta charset="utf-8"><title>Anchor notes</title></head><body>
<h1>Anchor notes</h1>
${Array.from({ length: 5 }, (_, i) => `<p id="m${i + 1}">Entry ${i + 1} records lantern mark #${i + 1} along the harbor pier.</p><div style="height:260px"></div>`).join("\n")}
</body></html>`;

const BIG = "3".repeat(64);
/** 9000 项目录：10 个一级章节，每章 899 个子项。 */
function bigToc(): Node[] {
  const pages = ["/index.htm", "/beacon.htm", "/log.htm"];
  return Array.from({ length: 10 }, (_, c) => ({
    title: `Chapter ${c}`,
    path: pages[c % 3]!,
    children: Array.from({ length: 899 }, (_, i) => ({ title: `Entry ${c}-${i}`, path: pages[(c + i) % 3]! })),
  }));
}

export const BOOKS: BookDef[] = [
  {
    key: "signal",
    id: SIGNAL,
    file: "/books/signal.chm",
    title: "Signal Station",
    dir: "basic-utf8",
    defaultPage: "/index.htm",
    toc: [
      {
        title: "Signal Station",
        path: "/index.htm",
        children: [
          { title: "Beacon", path: "/beacon.htm", image_number: 9 },
          { title: "Logbook", path: "/log.htm", image_number: 11 },
        ],
      },
      { title: "Tests", path: null, children: [{ title: "Links", path: "/links.htm" }, { title: "Many shutters", path: "/many.htm" }, { title: "Long reading", path: "/long.htm" }, { title: "Evil page", path: "/evil.htm" }, { title: "Colors", path: "/colors.htm" }] },
    ],
    index: [{ title: "Beacon", path: "/beacon.htm" }, { title: "Logbook", path: "/log.htm" }, { title: "Shutter", path: "/many.htm" }, { title: "Shutter", path: "/beacon.htm" }],
    extra: { "/links.htm": LINKS, "/many.htm": MANY, "/long.htm": LONG, "/evil.htm": EVIL, "/colors.htm": COLORS },
  },
  {
    key: "anchors",
    id: ANCHORS,
    file: "/books/anchors.chm",
    title: "Anchors",
    dir: "anchors",
    defaultPage: "/index.htm",
    toc: [{ title: "Introduction", path: "/index.htm", fragment: "intro" }, { title: "Photo notes", path: "/chapter.htm", fragment: "after-image" }],
    index: [{ title: "Topics", path: "/index.htm" }],
    extra: { "/notes.htm": ANCHOR_NOTES },
  },
  {
    key: "big",
    id: BIG,
    file: "/books/big.chm",
    title: "Big Contents",
    dir: "basic-utf8",
    defaultPage: "/index.htm",
    toc: bigToc(),
    index: [{ title: "Beacon", path: "/beacon.htm" }],
    extra: {},
  },
];

function flatten(nodes: Node[]) {
  const out: { query: string | null; image_number: number | null; id: number; parent_id: number | null; title: string; path: string | null; fragment: string | null; href: null }[] = [];
  const walk = (list: Node[], parent: number | null) => {
    for (const n of list) {
      const id = out.length;
      out.push({ id, query: n.query ?? null, image_number: n.image_number ?? null, parent_id: parent, title: n.title, path: n.path, fragment: n.fragment ?? null, href: null });
      if (n.children) walk(n.children, id);
    }
  };
  walk(nodes, null);
  return out;
}

function inject(html: string, base: string) {
  if (html.startsWith("<!-- no-bridge -->")) return html;
  const tag = `<script src="${base}_chimera/bridge.js"></script>`;
  return /<head>/i.test(html) ? html.replace(/<head>/i, "<head>" + tag) : tag + html;
}

/** 浏览器中运行：模拟 Rust 命令。数据由测试序列化传入。 */
function mockIpc(data: {
  origin: string;
  books: { id: string; file: string; title: string; defaultPage: string; toc: unknown[]; index: unknown[]; pages: string[] }[];
  pick: string | null;
  initial: string | null;
  emptyLibrary: boolean;
  v1: "ok" | "missing";
}) {
  type Book = (typeof data.books)[number];
  const w = window as unknown as Record<string, unknown>;
  const log: { command: string; args: unknown }[] = [];
  const positionWrites: { locator: unknown; firstReadSession: string | null }[] = [];
  w.__ipcLog = log;
  w.__positionWrites = positionWrites;
  const sessions = new Map<string, { book: Book; base: string }>();
  const previewSessions = new Map<string, { book: string; file: string; stale: boolean }>();
  // 仅同书或同路径的登记变化会撤销预载资格。移出后再登记到原址也不能复活旧会话。
  function invalidatePreviews(book: string, file: string) {
    for (const preview of previewSessions.values()) {
      if (preview.book === book || preview.file === file) preview.stale = true;
    }
  }
  // 设置、书签、位置、目录展开存在 sessionStorage 中：同一测试内重新加载页面（模拟重启应用）后仍在。
  const store = <T,>(key: string, fallback: T): T => JSON.parse(sessionStorage.getItem(key) ?? "null") ?? fallback;
  const save = (key: string, value: unknown) => sessionStorage.setItem(key, JSON.stringify(value));
  const settings: Record<string, unknown> = store("mock-settings", {});
  type Mark = { id: number; query?: string; locator: { book: string; path: string }; title: string; note?: string; created_at: number };
  const bookmarks: Mark[] = store("mock-bookmarks", []);
  const positions: Record<string, unknown> = store("mock-positions", {});
  const expansion: Record<string, number[]> = store("mock-toc", {});
  const allBooks = data.books.map((b, i) => ({ book: b.id, file: b.file, title: b.title, size: 1, mtime: 1, added_at: 1_700_000_000 + i, last_opened_at: null as number | null }));
  // 目录、可见书库和移出后保留的元数据各自独立，移出不能从合成文件目录中删书。
  const library = store<typeof allBooks>("mock-library", data.emptyLibrary ? [] : structuredClone(allBooks));
  const removed = store<Record<string, (typeof allBooks)[number]>>("mock-removed", {});
  let seq = Number(sessionStorage.getItem("mock-seq") ?? "0");
  // 系统打开请求只在第一次加载时出现（重新加载页面模拟重启，不再重复）。
  let initial = sessionStorage.getItem("mock-initial-taken") ? null : data.initial;
  const delays = () => (w.__delays ?? {}) as Record<string, number>;
  const failures = () => (w.__failures ?? {}) as Record<string, string>;
  type Job = { query: string; polls: number; book: string | null; limit: number };
  const jobs = new Map<string, Job>();
  const fail = (code: string) => {
    throw { code };
  };
  const registry = (w.__registry as (op: string, token: string, book?: string) => Promise<void>) ?? (async () => {});
  const tokens = new Map<string, string>();
  // 登记先于命令返回完成，避免 iframe 请求先于注册表更新到达。
  let pending: Promise<void>[] = [];
  const byFile = (path: unknown) => {
    const book = data.books.find(b => b.file === path || b.file.replace("/books/", "/moved/") === path);
    return book ? { ...book, file: String(path) } : fail("not_found");
  };
  const canonicalPath = (book: Book, path: string) =>
    book.pages.find(p => p === path) ?? book.pages.find(p => p.toLowerCase() === path.toLowerCase());
  function register(book: Book, reading: boolean) {
    const old = library.find(b => b.book === book.id) ?? removed[book.id] ?? allBooks.find(b => b.book === book.id)!;
    delete removed[book.id];
    for (const other of library) {
      if (other.book !== book.id && other.file === book.file) removed[other.book] = other;
    }
    save("mock-removed", removed);
    if (!reading || old.file !== book.file) invalidatePreviews(book.id, book.file);
    const updated = { ...old, file: book.file, last_opened_at: reading ? 1_800_000_000 + seq : old.last_opened_at };
    const keep = library.filter(b => b.book !== book.id && b.file !== book.file);
    library.splice(0, library.length, ...keep, updated);
    save("mock-library", library);
    return updated;
  }
  const open = (book: Book, locator: Mark["locator"] | null = null, fork = false, preview = false) => {
    seq += 1;
    sessionStorage.setItem("mock-seq", String(seq));
    const token = `TOKEN${seq}`.padEnd(43, "x");
    const base = `${data.origin}${book.id}/${token}/`;
    const session = `S${seq}`;
    sessions.set(session, { book, base });
    tokens.set(session, token);
    pending.push(registry("open", token, book.id));
    // open_book 在返回前提交路径和阅读时间；recordOpen:false 仅预载，保留原时间与位置。fork 和关闭只操作会话。
    if (!fork && !preview) register(book, true);
    if (preview) previewSessions.set(session, { book: book.id, file: book.file, stale: false });
    return {
      info: { schema_version: 1, book: book.id, file: book.file, title: book.title, default_topic: book.defaultPage, lcid: 1033, encoding: "utf-8", entry_count: 10, keyword_count: book.index.length },
      session,
      content_base: base,
      // 与 Rust 一致：带 Locator 打开时直接在该页打开。
      url: base + (locator?.path ?? book.defaultPage).slice(1).split("/").map(encodeURIComponent).join("/"),
      locator,
    };
  };
  const report = (query: string, book: string | null) => {
    const groups = [];
    if (/shutter/i.test(query) && (!book || book === data.books[0]!.id)) {
      groups.push({
        book: data.books[0]!.id,
        total_pages: 2,
        hits: [
          {
            book: data.books[0]!.id,
            path: "/many.htm",
            title: "Many shutters",
            section_path: ["Tests", "Many shutters"],
            snippet: { text: "Then a second brass shutter here, near the lamp.", highlights: [[13, 26]] },
            locator: { book: data.books[0]!.id, path: "/many.htm", css: "body>p:nth-of-type(2)", quote: { prefix: "Then a second ", exact: "brass shutter", suffix: " here" } },
            match_count: 3,
            score: 2,
            matches: [
              { snippet: { text: "The first brass shutter is in the cellar.", highlights: [[10, 23]] }, locator: { book: data.books[0]!.id, path: "/many.htm", css: "body>p:nth-of-type(1)", quote: { prefix: "The first ", exact: "brass shutter", suffix: " is in" } } },
              { snippet: { text: "Then a second brass shutter here, near the lamp.", highlights: [[14, 27]] }, locator: { book: data.books[0]!.id, path: "/many.htm", css: "body>p:nth-of-type(2)", quote: { prefix: "Then a second ", exact: "brass shutter", suffix: " here" } } },
              { snippet: { text: "A third brass shutter at the top.", highlights: [[8, 21]] }, locator: { book: data.books[0]!.id, path: "/many.htm", css: "body>p:nth-of-type(3)", quote: { prefix: "A third ", exact: "brass shutter", suffix: " at the" } } },
            ],
            matches_total: 4,
          },
          {
            book: data.books[0]!.id,
            path: "/beacon.htm",
            title: "Beacon",
            section_path: ["Signal Station", "Beacon"],
            snippet: { text: "A brass shutter controls the hilltop beacon.", highlights: [[2, 15]] },
            locator: { book: data.books[0]!.id, path: "/beacon.htm", quote: { prefix: "A ", exact: "brass shutter", suffix: " controls" } },
            match_count: 1,
            score: 1,
            matches: [{ snippet: { text: "A brass shutter controls the hilltop beacon.", highlights: [[2, 15]] }, locator: { book: data.books[0]!.id, path: "/beacon.htm", quote: { prefix: "A ", exact: "brass shutter", suffix: " controls" } } }],
            matches_total: 1,
          },
        ],
      });
    }
    return { schema_version: 1, groups, unavailable_books: [] };
  };
  const handlers: Record<string, (a: Record<string, unknown>) => unknown> = {
    // 问答默认停用。需要问答的测试先用 agentMock.ts 登记完整的替身。
    ...(!w.__agentHandlers && { ai_config_get: () => ({ schema_version: 1, enabled: false, activeProvider: null, confirmBeforeSend: false, providers: [] }) }),
    settings_get: () => settings,
    settings_merge: (a) => {
      Object.assign(settings, a.patch);
      sessionStorage.setItem("mock-settings", JSON.stringify(settings));
      return null;
    },
    library_list: () => ({ schema_version: 1, books: structuredClone(library) }),
    library_remove: (a) => {
      const i = library.findIndex((l) => l.book === a.book);
      if (i >= 0) {
        const prior = library[i]!;
        removed[prior.book] = prior;
        save("mock-removed", removed);
        invalidatePreviews(prior.book, prior.file);
        library.splice(i, 1);
      }
      save("mock-library", library);
      return null;
    },
    pick_book: () => "__pick" in w ? w.__pick : data.pick,
    library_add: (a) => {
      const book = byFile(a.path);
      if (a.expectedBook && book.id !== a.expectedBook) return fail("invalid_input");
      return register(book, false);
    },
    open_book: (a) => {
      const locator = a.locator as Mark["locator"] | undefined;
      const recordOpen = a.recordOpen !== false;
      if (!recordOpen && !a.expectedBook) return fail("invalid_input");
      if (a.expectedBook && locator && locator.book !== a.expectedBook) return fail("invalid_input");
      const book = byFile(a.path);
      if (a.expectedBook && a.expectedBook !== book.id) return fail("invalid_input");
      if (!recordOpen) {
        const registered = library.find((l) => l.book === book.id);
        if (!registered || registered.file !== book.file) return fail("not_found");
      }
      if (!locator) return open(book, null, false, !recordOpen);
      const path = canonicalPath(book, locator.path);
      if (!path || locator.book !== book.id) return fail("not_found");
      return open(book, { ...locator, path }, false, !recordOpen);
    },
    close_session: (a) => {
      previewSessions.delete(a.session as string);
      if (!sessions.delete(a.session as string)) fail("session_closed");
      pending.push(registry("close", tokens.get(a.session as string) ?? ""));
      return null;
    },
    fork_session: (a) => {
      const source = sessions.get(a.session as string) ?? fail("session_closed");
      return open((source as { book: Book }).book, null, true);
    },
    book_toc: (a) => ({ schema_version: 1, book: sessions.get(a.session as string)?.book.id ?? fail("session_closed"), nodes: sessions.get(a.session as string)!.book.toc }),
    book_index: (a) => ({ schema_version: 1, book: sessions.get(a.session as string)?.book.id ?? fail("session_closed"), nodes: sessions.get(a.session as string)!.book.index }),
    search_start: (a) => {
      const req = a.request as { query: string; limit: number; scope: { type: string; session?: string } };
      const id = `job${jobs.size + 1}`;
      const book = req.scope.type === "session" ? (sessions.get(req.scope.session!)?.book.id ?? null) : null;
      jobs.set(id, { query: req.query, polls: 0, book, limit: req.limit });
      return id;
    },
    search_status: (a) => {
      const job = jobs.get(a.job as string) ?? fail("not_found");
      const j = job as Job;
      j.polls += 1;
      if (j.polls < 2) return { state: "running", progress: { books_done: 0, books_total: 1, pages_done: 3, pages_total: 6 } };
      const result = structuredClone((w.__report as ReturnType<typeof report>) ?? report(j.query, j.book));
      for (const group of result.groups) group.hits = group.hits.slice(0, j.limit);
      return { state: "finished", result };
    },
    // 问答领取自己发起的搜索结果。范围复核由 Rust 负责，这里只应答。
    agent_search_status: (a) => handlers.search_status!(a),
    agent_scope_check: () => null,
    agent_grant_open: (a) => ({ grant: "grant-1", allowed: a.books }),
    search_cancel: () => null,
    // 与 Rust 一致：按 UTF-8 解码会话前缀之后的路径，精确匹配优先、再大小写不敏感，返回条目的规范路径与地址。
    resolve_page_target: (a) => {
      const sess = sessions.get(a.session as string) ?? fail("session_closed");
      const { book, base } = sess as { book: Book; base: string };
      const href = a.href as string;
      if (!href.startsWith(base)) fail("invalid_input");
      const rest = href.slice(base.length);
      const hash = rest.indexOf("#");
      const beforeHash = hash < 0 ? rest : rest.slice(0, hash);
      const q = beforeHash.indexOf("?");
      const raw = q < 0 ? beforeHash : beforeHash.slice(0, q);
      let decoded: string;
      try {
        decoded = "/" + raw.split("/").map(decodeURIComponent).join("/");
      } catch {
        return fail("invalid_input");
      }
      if (decoded.includes("\\") || /\/\.\.?(\/|$)/.test(decoded) || /^\/_chimera\//i.test(decoded)) fail("invalid_input");
      const canonical = canonicalPath(book, decoded) ?? null;
      const entry = canonical ?? decoded;
      // Locator 写法：字面 # 写作 %23，字面 %23 / %25 写作 %2523 / %2525（与 Rust 一致）。
      const path = entry.replaceAll("%25", "%2525").replaceAll("%23", "%2523").replaceAll("#", "%23");
      const query = q < 0 ? null : beforeHash.slice(q + 1);
      const fragment = hash < 0 ? null : decodeURIComponent(rest.slice(hash + 1));
      const url = base + entry.slice(1).split("/").map(encodeURIComponent).join("/") + (query !== null ? "?" + query : "") + (fragment !== null ? "#" + encodeURIComponent(fragment) : "");
      return { path, query, fragment, url, exists: canonical !== null };
    },
    bookmarks_list: (a) => bookmarks.filter((b) => b.locator.book === a.book),
    bookmark_add: (a) => {
      const id = Math.max(99, ...bookmarks.map((b) => b.id)) + 1;
      bookmarks.push({ id, ...(typeof a.query === "string" && { query: a.query }), locator: a.locator as { book: string; path: string }, title: a.title as string, created_at: Math.floor(Date.now() / 1000) });
      save("mock-bookmarks", bookmarks);
      return id;
    },
    bookmark_update: (a) => {
      const b = bookmarks.find((x) => x.id === a.id) ?? fail("not_found");
      const patch = a.patch as { title?: string; note?: string | null };
      if (patch.title !== undefined) (b as Mark).title = patch.title;
      if (patch.note === null) delete (b as Mark).note;
      else if (patch.note !== undefined) (b as Mark).note = patch.note;
      save("mock-bookmarks", bookmarks);
      return null;
    },
    bookmark_remove: (a) => {
      const i = bookmarks.findIndex((b) => b.id === a.id);
      if (i >= 0) bookmarks.splice(i, 1);
      save("mock-bookmarks", bookmarks);
      return null;
    },
    position_get: (a) => positions[a.book as string] ?? null,
    position_set: (a) => {
      const locator = a.locator as { book: string; path?: string };
      const firstReadSession = a.firstReadSession as string | undefined;
      if (!locator || typeof locator.book !== "string" || typeof locator.path !== "string") return fail("invalid_input");
      if (firstReadSession !== undefined) {
        if (!sessions.has(firstReadSession)) return fail("session_closed");
        const preview = previewSessions.get(firstReadSession);
        if (!preview || preview.book !== locator.book) return fail("invalid_input");
        const registered = library.find((l) => l.book === preview.book);
        if (!registered || registered.file !== preview.file || preview.stale) return fail("not_found");
        previewSessions.delete(firstReadSession);
        seq += 1;
        sessionStorage.setItem("mock-seq", String(seq));
        const target = data.books.find((b) => b.id === preview.book)!;
        register({ ...target, file: registered.file }, true);
      }
      positions[locator.book] = locator;
      save("mock-positions", positions);
      positionWrites.push({ locator: structuredClone(locator), firstReadSession: firstReadSession ?? null });
      return null;
    },
    toc_expansion_get: (a) => expansion[a.book as string] ?? [],
    toc_expansion_set: (a) => {
      expansion[a.book as string] = a.ids as number[];
      save("mock-toc", expansion);
      return null;
    },
    alink_lookup: (a) => {
      const keywords = a.keywords as string[];
      if (!keywords.includes("Signals")) return { available: false, pages: [] };
      return { available: true, pages: [{ title: "Logbook entries", path: "/log.htm", fragment: null }, { title: "Logbook entries", path: "/log.htm", fragment: null }] };
    },
    import_v1: () => {
      if (data.v1 !== "ok") fail("not_found");
      return { books: 2, bookmarks: 5, positions: 3, settings: true, skipped: ["/gone.chm"] };
    },
    prepare_external_link: (a) => ({ url: a.url, token: "ext-token" }),
    open_external_link: () => ({ opened: true }),
    resolve_open_book: (a) => {
      const source = sessions.get(a.session as string) ?? fail("session_closed");
      const href = new URL(a.href as string);
      if (!(a.href as string).startsWith((source as { base: string }).base + "_chimera/open-book?")) fail("forbidden");
      const file = href.searchParams.get("file");
      const book = data.books.find((b) => b.file.endsWith("/" + file)) ?? fail("not_found");
      if (href.searchParams.get("slow")) return new Promise((r) => setTimeout(r, 900)).then(() => finishResolve(book as Book, href));
      return finishResolve(book as Book, href);
    },
    take_open_requests: () => {
      const r = initial ? [{ type: "file", path: initial }] : [];
      if (initial) sessionStorage.setItem("mock-initial-taken", "1");
      initial = null;
      return r;
    },
  };
  function finishResolve(book: Book, href: URL) {
      const path = href.searchParams.get("path") ?? "/";
      const fragment = href.searchParams.get("fragment");
      const opened = open(book) as { url: string; content_base: string };
      opened.url = opened.content_base + path.slice(1) + (fragment ? "#" + fragment : "");
      return opened;
  }
  w.chimeraInvoke = async (command: string, args: Record<string, unknown> = {}) => {
    if (command.startsWith("reader_") && typeof w.__nativeInvoke === "function") {
      return w.__nativeInvoke(command, structuredClone(args.request));
    }
    // API Key 不进入记录，测试失败的输出中也不会出现。
    if (command !== "take_open_requests" && command !== "search_status") log.push({ command, args: command === "ai_key_set" ? { ...args, key: "[redacted]" } : args });
    const h = handlers[command] ?? (w.__agentHandlers as typeof handlers | undefined)?.[command];
    if (!h) throw { code: "internal" };
    if (command === "open_book" && w.__holdOpen) await w.__holdOpen;
    if (command === "library_add" && w.__holdRegistration) await w.__holdRegistration;
    if (command === "position_set" && w.__holdPosition) await w.__holdPosition;
    const delay = delays()[command];
    if (delay) await new Promise((r) => setTimeout(r, delay));
    if (command === "position_set" && Array.isArray(w.__failPositionQueue) && w.__failPositionQueue.length > 0) {
      const queued = (w.__failPositionQueue as string[]).shift();
      if (queued) throw { code: queued };
    }
    const failure = failures()[command];
    if (failure) throw { code: failure };
    const result = structuredClone(await h(args));
    const wait = pending;
    pending = [];
    await Promise.all(wait);
    // 保留读取时的快照，允许后续写入在响应送达前完成。
    if (command === "library_list" && w.__holdList) await w.__holdList;
    return result;
  };
}

export interface Harness {
  page: Page;
  dialogs: string[];
  /** 已登记且未撤销的内容凭证（模拟 Rust 的会话注册表），值为凭证所属的 BookId。 */
  active: Map<string, string>;
  revoked: Set<string>;
  /** 内容请求的应答记录：凭证与 HTTP 状态。 */
  served: { token: string; path: string; status: number }[];
  /** 当前可见的书页 iframe。 */
  frame(): ReturnType<Page["frameLocator"]>;
  ipc(): Promise<{ command: string; args: unknown }[]>;
}

export interface SetupOptions {
  /** false：启动时没有系统打开请求（不打开任何书）。 */
  open?: boolean;
  /** 书库初始为空（首次启动）。 */
  emptyLibrary?: boolean;
  /** v1 导入的模拟结果。 */
  v1?: "ok" | "missing";
  /** 覆盖首本样本的目录与关键词。 */
  metadata?: Pick<BookDef, "toc" | "index">;
  /** 预置的设置（模拟上次运行留下的设置）。 */
  settings?: Record<string, unknown>;
  /** 打开书后等待的界面：宽屏标签（默认）或手机阅读页。 */
  shell?: "wide" | "phone";
}

export async function setup(page: Page, opts: SetupOptions = {}): Promise<Harness> {
  const dialogs: string[] = [];
  const active = new Map<string, string>();
  const revoked = new Set<string>();
  const served: { token: string; path: string; status: number }[] = [];
  await page.exposeFunction("__registry", (op: string, token: string, book?: string) => {
    if (op === "open") active.set(token, book ?? "");
    else if (active.delete(token)) revoked.add(token);
  });
  page.on("dialog", (d) => {
    dialogs.push(d.message());
    void d.dismiss();
  });
  await page.route(ORIGIN + "**", (route) => {
    const url = new URL(route.request().url());
    const [, bookId, token, ...rest] = url.pathname.split("/");
    const base = `${ORIGIN}${bookId}/${token}/`;
    const path = "/" + rest.map(decodeURIComponent).join("/");
    // 与 Rust 协议层一致：只为已登记、未撤销、且属于这本书的会话凭证提供内容。
    if (active.get(token ?? "") !== bookId) {
      served.push({ token: token ?? "", path, status: 403 });
      return route.fulfill({ status: 403, body: "" });
    }
    served.push({ token: token ?? "", path, status: 200 });
    if (path === "/_chimera/bridge.js") return route.fulfill({ path: BRIDGE, contentType: "text/javascript" });
    const book = BOOKS.find((b) => b.id === bookId);
    if (!book || path.toLowerCase().startsWith("/_chimera/")) return route.fulfill({ status: 403, body: "" });
    let html = Object.entries(book.extra).find(([p]) => p.toLowerCase() === path.toLowerCase())?.[1];
    if (html === undefined) {
      try {
        html = readFileSync(join(FIXTURES, book.dir, path.slice(1)), "utf8");
      } catch {
        return route.fulfill({ status: 404, body: "" });
      }
      if (!path.endsWith(".htm")) return route.fulfill({ path: join(FIXTURES, book.dir, path.slice(1)) });
    }
    html = html
      .replaceAll("__BASE__", token ?? "")
      .replace("__KLINK__", base + "_chimera/klink?type=klink&keywords=Shutter%3BNope&file=evil.chm")
      .replace("__ALINK__", base + "_chimera/klink?type=alink&keywords=Signals")
      .replace("__ALINK_NONE__", base + "_chimera/klink?type=alink&keywords=Shutter")
      .replace("__RESERVED__", base + "_chimera/bridge.js");
    return route.fulfill({ contentType: "text/html; charset=utf-8", body: inject(html, base) });
  });
  if (opts.settings) {
    await page.addInitScript((preset) => {
      if (!sessionStorage.getItem("mock-settings")) sessionStorage.setItem("mock-settings", JSON.stringify(preset));
    }, opts.settings);
  }
  await page.addInitScript(mockIpc, {
    origin: ORIGIN,
    books: BOOKS.map((b) => ({
      id: b.id,
      file: b.file,
      title: b.title,
      defaultPage: b.defaultPage,
      toc: flatten(b === BOOKS[0] && opts.metadata ? opts.metadata.toc : b.toc),
      index: flatten(b === BOOKS[0] && opts.metadata ? opts.metadata.index : b.index),
      pages: [...new Set([...readdirSync(join(FIXTURES, b.dir)).map((f) => "/" + f), ...Object.keys(b.extra)])],
    })),
    pick: BOOKS[0]!.file,
    initial: opts.open === false ? null : BOOKS[0]!.file,
    emptyLibrary: opts.emptyLibrary ?? false,
    v1: opts.v1 ?? "missing",
  });
  await page.goto("/");
  const h: Harness = {
    page,
    dialogs,
    active,
    revoked,
    served,
    frame: () => page.frameLocator('iframe[data-testid="content-frame"]:not([hidden])'),
    ipc: () => page.evaluate(() => (window as unknown as { __ipcLog: { command: string; args: unknown }[] }).__ipcLog),
  };
  if (opts.open !== false) {
    if (opts.shell === "phone") {
      await expect(page.getByTestId("phone-reader")).toHaveAttribute("data-pos", "top");
      await expect(page.locator('iframe[data-testid="content-frame"]:not([hidden])')).not.toHaveAttribute("data-staged", /.*/);
    } else await expect(page.getByRole("tab", { name: "Signal Station" })).toBeVisible();
    await expect(h.frame().locator("h1")).toHaveText("Signal Station");
  }
  return h;
}

/** 在目录中点开节点（必要时先展开父节点）。 */
export async function openToc(page: Page, parent: string | null, title: string, modifiers: ("Meta" | "Control")[] = []) {
  const tree = page.getByRole("tree", { name: "目录" });
  if ((await tree.count()) === 0) await page.keyboard.press(`${MOD}+Shift+E`);
  if (parent) {
    const p = tree.getByRole("treeitem", { name: parent, exact: true });
    if ((await p.getAttribute("aria-expanded")) !== "true") await p.locator(".tw").click();
  }
  await tree.getByRole("treeitem", { name: title, exact: true }).click({ modifiers });
}

export const MOD = process.platform === "darwin" ? "Meta" : "Control";
