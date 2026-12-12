const invoke = window.chimeraInvoke;
const reader = document.querySelector("#reader");
const toc = document.querySelector("#toc");
const status = document.querySelector("#status");
let current;
let queue = Promise.resolve();

export function contentFrame() {
  const frame = document.createElement("iframe");
  frame.setAttribute("sandbox", "allow-scripts");
  frame.referrerPolicy = "no-referrer";
  frame.title = "书页";
  return frame;
}

function encodePath(path) {
  return path.replace(/^\/+/, "").split("/").map(encodeURIComponent).join("/");
}

export function pageUrl(book, path, fragment) {
  return book.content_base + encodePath(path) + (fragment ? "#" + encodeURIComponent(fragment) : "");
}

export function populateToc(book, nodes, frame) {
  const children = new Map([[null, toc]]);
  const fragment = document.createDocumentFragment();
  children.set(null, fragment);
  for (const node of nodes) {
    const parent = children.get(node.parent_id);
    if (!parent) continue;
    const row = document.createElement("li");
    if (node.path) {
      const link = document.createElement("a");
      link.textContent = node.title;
      link.href = pageUrl(book, node.path, node.fragment);
      link.addEventListener("click", event => {
        event.preventDefault();
        frame.src = link.href;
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

async function showBook(path, locator) {
  status.textContent = "正在打开…";
  const book = await invoke("open_book", { path, locator });
  const frame = contentFrame();
  const previous = current;
  reader.replaceChildren(frame);
  current = book;
  if (previous) await invoke("close_session", { session: previous.session });
  document.querySelector("#title").textContent = book.title;
  frame.src = book.url;
  const directory = await invoke("book_toc", { session: book.session });
  populateToc(book, directory.nodes, frame);
  status.textContent = "";
}

function reportError(error) {
  status.textContent = error?.code === "not_found" ? "找不到书或页面。" : "打开失败。";
}

function enqueue(work) {
  queue = queue.then(work).catch(reportError);
}

async function pollOpenRequests() {
  try {
    const requests = await invoke("take_open_requests");
    for (const request of requests) {
      enqueue(async () => {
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
