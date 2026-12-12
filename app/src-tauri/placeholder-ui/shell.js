const invoke = window.chimeraInvoke;
const reader = document.querySelector("#reader");
const toc = document.querySelector("#toc");
const status = document.querySelector("#status");
let current;
let queue = Promise.resolve();
const maxPageBytes = 16 * 1024;
const maxFragmentChars = 1024;

export function contentFrame() {
  const frame = document.createElement("iframe");
  frame.setAttribute("sandbox", "allow-scripts");
  frame.referrerPolicy = "no-referrer";
  frame.title = "书页";
  return frame;
}

function encodeComponent(value) {
  return encodeURIComponent(value).replace(/[!'()*]/g, char =>
    "%" + char.charCodeAt(0).toString(16).toUpperCase()
  );
}

export function pageUrl(book, path, fragment) {
  if (!path.startsWith("/") || path.length > maxPageBytes
      || path.split("/", 2)[1].toLowerCase() === "_chimera"
      || (fragment != null && Array.from(fragment).length > maxFragmentChars)) return null;
  const encoded = path.replace(/^\/+/, "").split("/").map(encodeComponent).join("/")
    + (fragment == null ? "" : "#" + encodeComponent(fragment));
  return encoded.length <= maxPageBytes ? book.content_base + encoded : null;
}

export function populateToc(book, nodes, open) {
  const children = new Map([[null, toc]]);
  const fragment = document.createDocumentFragment();
  children.set(null, fragment);
  for (const node of nodes) {
    const parent = children.get(node.parent_id);
    if (!parent) continue;
    const row = document.createElement("li");
    const href = node.path ? pageUrl(book, node.path, node.fragment) : null;
    if (href) {
      const link = document.createElement("a");
      link.textContent = node.title;
      link.href = href;
      link.addEventListener("click", event => {
        event.preventDefault();
        open(link.href);
      });
      row.append(link);
    } else {
      row.textContent = node.title;
    }
    parent.append(row);
    const subtree = document.createElement("ul");
    row.append(subtree);
    children.set(node.id, subtree);
  }
  for (const subtree of children.values()) {
    if (!subtree.hasChildNodes() && subtree !== fragment) subtree.remove();
  }
  toc.replaceChildren(fragment);
}

export function hello(frame) {
  const channel = new MessageChannel();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  const session = Array.from(bytes, byte => byte.toString(16).padStart(2, "0")).join("");
  frame.contentWindow.postMessage({ chimera: "hello", v: 1, session }, "*", [channel.port2]);
  return channel.port1;
}

function readerTab(book, frame) {
  let port;
  let lastRequest = -Infinity;
  function disconnect() {
    port?.close();
    port = undefined;
  }
  function load(href) {
    if (href === frame.src) return;
    // 同一文档的 fragment 跳转不会触发 load，继续使用现有端口。
    if (href.split("#", 1)[0] !== frame.src.split("#", 1)[0]) disconnect();
    frame.src = href;
  }
  const tab = { book, disconnect, load };
  frame.addEventListener("load", () => {
    if (current !== tab) return;
    disconnect();
    const connection = hello(frame);
    port = connection;
    connection.onmessage = event => {
      const payload = event.data?.payload;
      if (
        event.data?.type !== "navigate"
        || typeof payload?.href !== "string"
        || payload.href.length > 17 * 1024
        || typeof payload.newTab !== "boolean"
        || performance.now() - lastRequest < 400
      ) return;
      lastRequest = performance.now();
      enqueue(async () => {
        if (current !== tab || port !== connection) return;
        await followLink(tab, payload.href);
      });
    };
  });
  return tab;
}

async function followLink(tab, href) {
  const target = new URL(href);
  const base = tab.book.content_base;
  if (target.href.startsWith(base + "_chimera/open-book?")) {
    const opened = await invoke("resolve_open_book", { session: tab.book.session, href: target.href });
    await showOpenedBook(opened);
    return;
  }
  if (target.href.startsWith(base)) {
    const encoded = target.href.slice(base.length);
    const relative = encoded.split(/[?#]/, 1)[0];
    if (encoded.length <= maxPageBytes
        && decodeURIComponent(relative).split("/")[0].toLowerCase() !== "_chimera") tab.load(target.href);
    return;
  }
  if (["http:", "https:", "mailto:"].includes(target.protocol)
      && target.host !== "chm.localhost" && target.host !== "ipc.localhost"
      && target.host !== "tauri.localhost") {
    const confirmation = await invoke("prepare_external_link", {
      session: tab.book.session,
      url: target.href,
    });
    if (current === tab) {
      await invoke("open_external_link", { token: confirmation.token });
    }
  }
}

export async function showOpenedBook(book) {
  const frame = contentFrame();
  const previous = current;
  const tab = readerTab(book, frame);
  previous?.disconnect();
  current = tab;
  tab.load(book.url);
  reader.replaceChildren(frame);
  if (previous) await invoke("close_session", { session: previous.book.session });
  document.querySelector("#title").textContent = book.info.title;
  const directory = await invoke("book_toc", { session: book.session });
  populateToc(book, directory.nodes, tab.load);
  status.textContent = "";
}

async function showBook(path, locator) {
  status.textContent = "正在打开…";
  await showOpenedBook(await invoke("open_book", { path, locator }));
}

function reportError(error) {
  const messages = {
    not_found: "找不到书或页面。",
    invalid_input: "地址或定位参数无效。",
    content_unavailable: "当前平台尚未启用书页内容协议。",
  };
  status.textContent = messages[error?.code] || "打开失败。";
}

function enqueue(work) {
  queue = queue.then(work).catch(reportError);
}

async function pollOpenRequests() {
  try {
    const requests = await invoke("take_open_requests");
    for (const request of requests) {
      enqueue(async () => {
        if (request.type === "rejected") {
          reportError(request.error);
          return;
        }
        if (request.type === "file") {
          await showBook(request.path);
          return;
        }
        const library = await invoke("library_list");
        const book = library.books.find(book => book.book === request.locator.book);
        if (!book) {
          status.textContent = "请先将引用对应的 CHM 添加到书库。";
          return;
        }
        await showBook(book.file, request.locator);
      });
    }
  } finally {
    setTimeout(() => pollOpenRequests().catch(reportError), 500);
  }
}

if (window.chimeraSmokeEnabled) {
  import("./smoke.js").then(({ runSmoke }) => runSmoke()).catch(() => {
    invoke("smoke_finish", { code: "initialization" });
  });
} else {
  document.querySelector("#open").addEventListener("click", () => {
    enqueue(async () => {
      const path = await invoke("pick_book");
      if (path) await showBook(path);
    });
  });
  pollOpenRequests().catch(reportError);
}
