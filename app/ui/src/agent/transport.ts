import { invokeAgent, type AgentCommandError, type AgentErrorCode, type Provider } from "../../../ipc/agent";

/** SDK 的 URL、请求头一概不转发。只有 Rust 按保存的提供方决定目的地和鉴权。 */
export function ipcFetch(
  { id: providerId, revision, endpoint, host }: Provider,
  beforeSend: (body: string) => Promise<void>,
  failed: (code: AgentErrorCode, status?: number) => void,
): typeof fetch {
  return async (_url, init) => {
    const signal = init?.signal;
    if (!signal || init.method !== "POST" || typeof init.body !== "string") throw Error();
    signal.throwIfAborted();
    const body = init.body;
    await beforeSend(body);
    signal.throwIfAborted();

    const requestId = crypto.randomUUID();
    let closed = false;
    let stream: ReadableStreamDefaultController<Uint8Array> | undefined;
    function finish() {
      closed = true;
      signal!.removeEventListener("abort", abort);
    }
    async function cancel() {
      if (closed) return;
      finish();
      await invokeAgent("ai_fetch_cancel", { requestId }).catch(() => {});
    }
    function abort() {
      stream?.error(signal!.reason);
      void cancel();
    }
    function report(error: AgentCommandError): never {
      failed(error.code);
      throw error;
    }
    signal.addEventListener("abort", abort, { once: true });
    try {
      const response = await invokeAgent("ai_fetch_start", {
        request: { requestId, providerId, revision, endpoint, body },
      }).catch(report);
      signal.throwIfAborted();
      if (response.host !== host) {
        failed("endpoint_denied");
        throw Error();
      }
      if (response.status >= 400) failed("network_error", response.status);
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) { stream = controller; },
        async pull(controller) {
          try {
            const chunk = await invokeAgent("ai_fetch_poll", { requestId }).catch(report);
            if (closed) return;
            if (chunk.data) controller.enqueue(Uint8Array.from(atob(chunk.data), c => c.charCodeAt(0)));
            if (chunk.done) {
              finish();
              controller.close();
            }
          } catch {
            if (closed) return;
            controller.error(Error());
            await cancel();
          }
        },
        cancel,
      }), { status: response.status, headers: response.headers });
    } catch {
      void cancel();
      throw Error();
    }
  };
}
