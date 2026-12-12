import { contentFrame, hello, pageUrl, populateToc } from "./shell.js";

const invoke = window.chimeraInvoke;
const raw = window.__TAURI_INTERNALS__.invoke.bind(window.__TAURI_INTERNALS__);
const reader = document.querySelector("#reader");
const deadlineMs = 6000;

function require(condition) {
  if (!condition) throw new Error("check failed");
}

function onceFrom(frame, type) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      window.removeEventListener("message", receive);
      reject(new Error("message deadline"));
    }, deadlineMs);
    function receive(event) {
      if (event.source !== frame.contentWindow) return;
      if (type === "same-child" && event.data?.smoke === "cross-child-unexpected") {
        clearTimeout(timer);
        window.removeEventListener("message", receive);
        reject(new Error("cross child loaded"));
        return;
      }
      if (event.data?.smoke !== type) return;
      clearTimeout(timer);
      window.removeEventListener("message", receive);
      if (event.origin !== "null") reject(new Error("unexpected origin"));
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

function load(frame, url, message) {
  const ready = onceFrom(frame, message);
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

async function countUntil(condition) {
  const deadline = performance.now() + deadlineMs;
  do {
    const counts = await invoke("smoke_snapshot");
    if (condition(counts)) return counts;
    await new Promise(resolve => setTimeout(resolve, 50));
  } while (performance.now() < deadline);
  throw new Error("audit deadline");
}

async function checkProbe(a, b, frame) {
  const url = a.content_base + "_chimera/smoke";
  const ready = await load(frame, url, "probe-ready");
  require(ready.topIsolated && ready.noInvoke && ready.nameLocal && ready.freshName);
  const ipcBefore = (await invoke("smoke_snapshot")).ipc;
  const result = onceFrom(frame, "probe-result");
  const sameChild = onceFrom(frame, "same-child");
  frame.contentWindow.postMessage({ smoke: "run-probe", otherBook: b.info.book }, "*");
  const [probe] = await Promise.all([result, sameChild]);
  require(probe.sameScript === "loaded" && probe.sameScriptRan);
  require(probe.crossScript === "error" && !probe.crossScriptRan);
  require(probe.sameFetch && ["403", "type-error"].includes(probe.crossFetch));
  require(probe.ipcFailed && probe.ipcCsp && probe.navigationCsp && probe.topNavigationBlocked);
  const ipcAfter = (await invoke("smoke_snapshot")).ipc;
  for (const key of ["library_list:handler:allowed", "library_list:handler:denied"]) {
    require(ipcBefore[key] === ipcAfter[key]);
  }
  const navigated = await load(frame, url + "?navigated", "probe-ready");
  require(navigated.topIsolated && navigated.noInvoke && navigated.nameLocal);
}

async function checkBenchmark(book) {
  const directory = await invoke("book_toc", { session: book.session });
  const chapter = directory.nodes.find(node =>
    node.path && pageUrl(book, node.path, node.fragment).split("#")[0] !== book.url.split("#")[0]
  );
  require(chapter);
  const frame = mount();
  populateToc(book, directory.nodes, href => { frame.src = href; });
  require(document.querySelector("#toc a"));
  for (const url of [book.url, pageUrl(book, chapter.path, chapter.fragment)]) {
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
      await invoke("smoke_finish", { benchmark: sessionStorage.getItem("smoke-reload") === "benchmark" });
      return;
    }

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
    await checkProbe(a, b, aFrame);
    const bNavigated = await load(bFrame, b.content_base + "_chimera/smoke", "probe-ready");
    require(bNavigated.topIsolated && bNavigated.noInvoke && bNavigated.freshName);

    stage = "protocol-counts";
    await countUntil(({ protocol }) =>
      ["script", "iframe", "fetch"].every(kind =>
        protocol[kind + ":Allowed:200"] && protocol[kind + ":WrongBook:403"]
      )
    );
    stage = "navigation";
    aFrame.src = a.content_base + "chimera-smoke-absent.htm";
    await countUntil(({ protocol }) => protocol["book-resource:Allowed:404"]);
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
    location.reload();
  } catch {
    await invoke("smoke_finish", { code: stage });
  }
}
