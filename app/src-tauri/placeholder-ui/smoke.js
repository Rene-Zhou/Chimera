import { contentFrame, pageUrl, populateToc } from "./shell.js";

const invoke = window.chimeraInvoke;
const reader = document.querySelector("#reader");

function onceFrom(frame, type) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      window.removeEventListener("message", receive);
      reject(new Error(type));
    }, 5000);
    function receive(event) {
      if (event.source !== frame.contentWindow || event.data?.smoke !== type) return;
      clearTimeout(timer);
      window.removeEventListener("message", receive);
      if (event.origin !== "null") reject(new Error("opaque-origin"));
      else resolve(event.data);
    }
    window.addEventListener("message", receive);
  });
}

async function load(url, message, frame = contentFrame()) {
  reader.replaceChildren(frame);
  const ready = onceFrom(frame, message);
  frame.src = url;
  await ready;
  return frame;
}

export async function runSmoke() {
  let stage = "setup";
  try {
    const { a, b, benchmark } = await invoke("smoke_setup");
    stage = "main-ipc";
    const library = await invoke("library_list");
    if (library.books.length < 2) throw new Error();
    const rawAllowed = await window.__TAURI_INTERNALS__.invoke("library_list").then(
      () => true, () => false,
    );
    if (rawAllowed || a.book === b.book) throw new Error();

    stage = "book-a-render";
    await load(a.url, "page-rendered");
    stage = "book-b-render";
    await load(b.url, "page-rendered");

    stage = "probe-load";
    const frame = await load(a.content_base + "_chimera/smoke", "probe-ready");
    stage = "probe-result";
    const result = onceFrom(frame, "probe-result");
    frame.contentWindow.postMessage({
      smoke: "run-probe",
      forged: b.content_base.replace(b.session, a.session),
    }, "*");
    const probe = await result;
    if (!probe.sameBookEmbedded) {
      stage = "same-book-embed";
      throw new Error();
    }
    if (!probe.ipcDenied || !probe.topIsolated || probe.embedded || probe.readable || probe.scriptLoaded) {
      throw new Error();
    }

    if (benchmark) {
      stage = "benchmark-directory";
      const directory = await invoke("book_toc", { session: benchmark.session });
      const chapter = directory.nodes.find(node =>
        node.path && pageUrl(benchmark, node.path, node.fragment).split("#")[0] !== benchmark.url.split("#")[0]
      );
      if (!chapter) throw new Error();
      const frame = contentFrame();
      populateToc(benchmark, directory.nodes, frame);
      if (!document.querySelector("#toc a")) throw new Error();

      stage = "benchmark-default";
      await load(benchmark.url, "page-rendered", frame);
      stage = "benchmark-chapter";
      await load(pageUrl(benchmark, chapter.path, chapter.fragment), "page-rendered");
    }

    await invoke("close_session", { session: a.session });
    await invoke("close_session", { session: b.session });
    await invoke("smoke_finish", { benchmark: Boolean(benchmark) });
  } catch {
    await invoke("smoke_finish", { code: stage });
  }
}
