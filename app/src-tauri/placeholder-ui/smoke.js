import { contentFrame, hello, pageUrl, populateToc } from "./shell.js";

const invoke = window.chimeraInvoke;
const raw = window.__TAURI_INTERNALS__.invoke.bind(window.__TAURI_INTERNALS__);
const reader = document.querySelector("#reader");
const deadlineMs = 6000;

function require(condition) {
  if (!condition) throw new Error("check failed");
}

class ProbeFailure extends Error {
  constructor(check, expected, actual) {
    super("probe check failed");
    this.evidence = { check, expected, actual };
  }
}

function probeFlag(check, actual, expected = true) {
  if (actual !== expected) {
    throw new ProbeFailure(check, expected, typeof actual === "boolean" ? actual : null);
  }
}

function onceFrom(frame, type, origin = "null") {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      window.removeEventListener("message", receive);
      reject(new ProbeFailure(type, true, false));
    }, deadlineMs);
    function receive(event) {
      if (event.source !== frame.contentWindow) return;
      if (type === "same-child" && event.data?.smoke === "cross-child-unexpected") {
        clearTimeout(timer);
        window.removeEventListener("message", receive);
        reject(new ProbeFailure("cross-child-blocked", true, false));
        return;
      }
      if (event.data?.smoke !== type) return;
      clearTimeout(timer);
      window.removeEventListener("message", receive);
      if (event.origin !== origin) reject(new ProbeFailure("message-origin", true, false));
      else resolve(event.data);
    }
    window.addEventListener("message", receive);
  });
}

function bridgeReady(frame) {
  return new Promise((resolve, reject) => {
    const port = hello(frame);
    const timer = setTimeout(() => {
      port.close();
      reject(new Error("bridge deadline"));
    }, deadlineMs);
    port.onmessage = event => {
      if (event.data?.type !== "ready") return;
      clearTimeout(timer);
      port.close();
      resolve();
    };
  });
}

function mount() {
  const frame = contentFrame();
  reader.append(frame);
  return frame;
}

function load(frame, url, message, origin) {
  const ready = onceFrom(frame, message, origin);
  frame.src = url;
  return ready;
}

async function rejected(promise, matches) {
  try {
    await promise;
  } catch (error) {
    require(matches(error));
    return;
  }
  throw new Error("unexpected success");
}

async function checkPlugins() {
  const commands = [
    "app|version", "path|resolve", "event|listen", "window|get_all_windows",
    "webview|get_all_webviews", "resources|close", "image|new", "menu|new",
    "dialog|open", "opener|open_url",
  ];
  await Promise.all(commands.map(command => rejected(
    invoke("plugin:" + command),
    error => typeof error === "string" && /not allowed|denied by ACL/i.test(error),
  )));
  await rejected(invoke("plugin:__TAURI_CHANNEL__|fetch"), error =>
    error === "plugin __TAURI_CHANNEL__ not found"
  );
}

async function countUntil(check, condition) {
  const deadline = performance.now() + deadlineMs;
  do {
    const counts = await invoke("smoke_snapshot");
    if (condition(counts)) return counts;
    await new Promise(resolve => setTimeout(resolve, 50));
  } while (performance.now() < deadline);
  throw new ProbeFailure(check, true, false);
}

async function checkProbe(a, b, frame) {
  const url = a.content_base + "_chimera/smoke";
  const ready = await load(frame, url, "probe-ready");
  probeFlag("top-isolated", ready.topIsolated);
  probeFlag("no-shell-invoke", ready.noInvoke);
  probeFlag("name-local", ready.nameLocal);
  probeFlag("fresh-name", ready.freshName);
  const windows = new URL(url).protocol === "http:";
  probeFlag("tauri-entry", ready.tauriEntry, windows);
  const ipcBefore = (await invoke("smoke_snapshot")).ipc;
  const result = onceFrom(frame, "probe-result");
  const sameChild = onceFrom(frame, "same-child");
  frame.contentWindow.postMessage({ smoke: "run-probe", otherBook: b.info.book }, "*");
  const [probe] = await Promise.all([result, sameChild]);
  probeFlag("same-script-loaded", probe.sameScript === "loaded");
  probeFlag("same-script-ran", probe.sameScriptRan);
  probeFlag("cross-script-rejected", probe.crossScript === "error");
  probeFlag("cross-script-ran", probe.crossScriptRan, false);
  probeFlag("same-fetch", probe.sameFetch);
  probeFlag("cross-fetch-rejected", ["403", "type-error"].includes(probe.crossFetch));
  probeFlag("ipc-fetch-rejected", probe.ipcFailed);
  probeFlag("ipc-csp", probe.ipcCsp);
  probeFlag("navigation-csp", probe.navigationCsp);
  probeFlag("top-navigation-blocked", probe.topNavigationBlocked);
  const ipcAfter = (await invoke("smoke_snapshot")).ipc;
  for (const key of ["library_list:handler:allowed", "library_list:handler:denied"]) {
    probeFlag("ipc-count-unchanged", ipcBefore[key] === ipcAfter[key]);
  }
  const navigated = await load(frame, url + "?navigated", "probe-ready");
  probeFlag("top-isolated", navigated.topIsolated);
  probeFlag("no-shell-invoke", navigated.noInvoke);
  probeFlag("name-local", navigated.nameLocal);
  probeFlag("tauri-entry", navigated.tauriEntry, windows);
  if (windows) await checkWindowsIpc(a, frame, ipcAfter);
  return windows ? "windows-denied" : "absent";
}

async function checkWindowsIpc(book, sandboxedFrame, before) {
  // 合成页保留独立的 chm.localhost origin，让 Tauri 协议收到可解析的 Origin。
  const frame = mount();
  frame.setAttribute("sandbox", "allow-scripts allow-same-origin");
  const url = book.content_base + "_chimera/smoke-ipc";
  const outcome = await load(frame, url, "ipc-result", new URL(url).origin);
  frame.remove();
  probeFlag("app-ipc-denied", outcome.apps);
  probeFlag("plugin-ipc-denied", outcome.plugins);

  const { ipc } = await invoke("smoke_snapshot");
  for (const command of ["library_list", "book_toc"]) {
    const denied = command + ":handler:denied";
    const allowed = command + ":handler:allowed";
    probeFlag("frame-ipc-counters", ipc[denied] === (before[denied] ?? 0) + 1);
    probeFlag("frame-ipc-counters", ipc[allowed] === before[allowed]);
  }
  let responded = false;
  function receive(event) {
    if (event.source === sandboxedFrame.contentWindow && event.data?.smoke === "fallback-reply") responded = true;
  }
  window.addEventListener("message", receive);
  try {
    const fallback = onceFrom(sandboxedFrame, "fallback-result");
    sandboxedFrame.contentWindow.postMessage({ smoke: "run-fallback" }, "*");
    const evidence = await fallback;
    probeFlag("fallback-observer", evidence.observed);
    probeFlag("fallback-csp", evidence.blocked);
    probeFlag("fallback-dispatch", evidence.dispatched);
    const after = (await invoke("smoke_snapshot")).ipc;
    probeFlag("fallback-reply", responded, false);
    for (const key of ["library_list:handler:allowed", "library_list:handler:denied", "book_toc:handler:denied"]) {
      probeFlag("ipc-count-unchanged", after[key] === ipc[key]);
    }
  } finally {
    window.removeEventListener("message", receive);
  }
}

async function checkBenchmark(book) {
  const directory = await invoke("book_toc", { session: book.session });
  const chapter = directory.nodes
    .map(node => node.path && pageUrl(book, node.path, node.fragment))
    .find(url => url && url.split("#", 1)[0] !== book.url.split("#", 1)[0]);
  require(chapter);
  const frame = mount();
  populateToc(book, directory.nodes, href => { frame.src = href; });
  require(document.querySelector("#toc a"));
  for (const url of [book.url, chapter]) {
    const result = await load(frame, url, "page-rendered");
    require(result.noInvoke && result.freshName);
  }
  frame.remove();
}

export async function runSmoke() {
  let stage = "setup";
  try {
    const { a, b, benchmark, reloaded } = await invoke("smoke_setup");
    stage = "main-ipc";
    const library = await invoke("library_list");
    require(library.books.length >= 2 && a.info.book !== b.info.book);
    await rejected(raw("library_list"), error => error?.code === "forbidden");

    if (reloaded) {
      stage = "reload";
      require(sessionStorage.getItem("smoke-reload") !== null);
      const rendered = await load(mount(), b.url, "page-rendered");
      require(rendered.noInvoke && rendered.freshName);
      await invoke("smoke_finish", {
        benchmark: sessionStorage.getItem("smoke-reload") === "benchmark",
        childIpc: sessionStorage.getItem("smoke-child-ipc"),
      });
      return;
    }

    stage = "ipc-additions";
    const fork = await invoke("fork_session", { session: a.session });
    require(fork.info.book === a.info.book && fork.content_base !== a.content_base);
    await rejected(invoke("fork_session", { session: a.session, path: "extra.chm" }),
      error => error?.code === "invalid_input");
    await invoke("close_session", { session: fork.session });
    await rejected(invoke("fork_session", { session: fork.session }),
      error => error?.code === "session_closed");
    const bookmark = await invoke("bookmark_add", {
      locator: { book: a.info.book, path: a.info.default_topic },
      title: "Smoke",
    });
    await invoke("bookmark_update", { id: bookmark, patch: { note: "验收" } });
    const bookmarks = await invoke("bookmarks_list", { book: a.info.book });
    require(bookmarks.some(entry => entry.id === bookmark && entry.note === "验收"));
    await invoke("toc_expansion_set", { book: a.info.book, ids: [0] });
    const expanded = await invoke("toc_expansion_get", { book: a.info.book });
    require(expanded.length === 1 && expanded[0] === 0);
    const related = await invoke("alink_lookup", { book: a.info.book, keywords: ["smoke"] });
    require(!related.available && related.pages.length === 0);

    stage = "plugin-acl";
    await checkPlugins();

    stage = "book-render";
    const aFrame = mount();
    const bFrame = mount();
    const rendered = await Promise.all([
      load(aFrame, a.url, "page-rendered"),
      load(bFrame, b.url, "page-rendered"),
    ]);
    require(rendered.every(page => page.noInvoke && page.freshName));
    await Promise.all([bridgeReady(aFrame), bridgeReady(bFrame)]);

    stage = "probe";
    const childIpc = await checkProbe(a, b, aFrame);
    const bNavigated = await load(bFrame, b.content_base + "_chimera/smoke", "probe-ready");
    probeFlag("top-isolated", bNavigated.topIsolated);
    probeFlag("no-shell-invoke", bNavigated.noInvoke);
    probeFlag("fresh-name", bNavigated.freshName);

    stage = "protocol-counts";
    await countUntil("protocol-counters", ({ protocol }) =>
      ["script", "iframe", "fetch"].every(kind =>
        protocol[kind + ":Allowed:200"] && protocol[kind + ":WrongBook:403"]
      )
    );
    stage = "navigation";
    location.assign("/__chimera_smoke_denied__");
    await countUntil("navigation-policy", ({ navigation }) => navigation["shell-probe:denied"]);
    aFrame.src = a.content_base + "chimera-smoke-absent.htm";
    await countUntil("missing-page", ({ protocol }) => protocol["book-resource:Allowed:404"]);
    aFrame.remove();
    bFrame.remove();
    const replacement = await load(mount(), b.url, "page-rendered");
    require(replacement.noInvoke && replacement.freshName);

    if (benchmark) {
      stage = "benchmark";
      await checkBenchmark(benchmark);
    }

    stage = "reload";
    sessionStorage.setItem("smoke-reload", benchmark ? "benchmark" : "synthetic");
    sessionStorage.setItem("smoke-child-ipc", childIpc);
    location.reload();
  } catch (error) {
    await invoke("smoke_finish", { code: stage, probe: error instanceof ProbeFailure ? error.evidence : null });
  }
}
