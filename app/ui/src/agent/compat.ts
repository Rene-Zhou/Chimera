import { z } from "zod";

// 必须在 SDK 构造首个 schema 前执行，否则 Zod 探测 new Function 也会触发 CSP。
z.config({ jitless: true });

if (typeof AbortSignal.any !== "function") {
  Object.defineProperty(AbortSignal, "any", {
    configurable: true,
    writable: true,
    value(signals: Iterable<AbortSignal>) {
      const list = Array.from(signals);
      const control = new AbortController();
      function finish(source: AbortSignal) {
        for (const signal of list) signal.removeEventListener("abort", abort);
        control.abort(source.reason);
      }
      function abort(event: Event) { finish(event.target as AbortSignal); }
      const first = list.find(signal => signal.aborted);
      if (first) finish(first);
      else for (const signal of list) signal.addEventListener("abort", abort);
      return control.signal;
    },
  });
}
