import {
  invokeAgent, type AgentCommandError, type AgentErrorCode, type AiFetchStart, type Provider,
} from "../../../ipc/agent";

interface PreparedRequest {
  authorize(required: boolean): Promise<Pick<AiFetchStart, "grant" | "books" | "confirmation">>;
  record(started: boolean): void;
}

// 只排除能确定正文没有交付的拒绝。其余错误可能已送达，包括网络错误、超时、
// 在途取消，以及上游重定向也会返回的 endpoint_denied。
const refusedBeforeSend = new Set<AgentErrorCode>([
  "confirmation_required", "not_found", "session_closed", "provider_changed", "ai_disabled",
  "provider_not_configured", "credential_missing", "credential_unavailable", "credential_pending",
  "invalid_input", "forbidden", "busy", "request_too_large", "not_delivered",
]);

/** SDK 的 URL、请求头一概不转发。只有 Rust 按保存的提供方决定目的地和鉴权。 */
export function ipcFetch(
  { id: providerId, revision, endpoint, host }: Provider,
  prepare: (body: string) => PreparedRequest,
  failed: (code: AgentErrorCode, status?: number) => void,
): typeof fetch {
  return async (_url, init) => {
    if (!init?.signal || init.method !== "POST" || typeof init.body !== "string") throw Error();
    const { signal, body } = init;
    signal.throwIfAborted();
    const prepared = prepare(body);

    function report(error: AgentCommandError): never {
      failed(error.code);
      throw error;
    }

    const send = async (required: boolean): Promise<Response> => {
      const authorization = await prepared.authorize(required);
      signal.throwIfAborted();
      const requestId = crypto.randomUUID();
      let closed = false;
      let started = false;
      let stream: ReadableStreamDefaultController<Uint8Array> | undefined;
      function finish() {
        closed = true;
        signal.removeEventListener("abort", abort);
      }
      async function cancel() {
        if (closed) return;
        finish();
        await invokeAgent("ai_fetch_cancel", { requestId }).catch(() => {});
      }
      function abort() {
        // done 可能先于 start 的结果完成，取消时立即保守记账。
        if (!started) prepared.record(false);
        stream?.error(signal.reason);
        void cancel();
      }
      signal.addEventListener("abort", abort, { once: true });
      let response;
      try {
        response = await invokeAgent("ai_fetch_start", {
          request: { requestId, providerId, revision, endpoint, body, ...authorization },
        });
      } catch (error) {
        signal.throwIfAborted();
        const failure = error as AgentCommandError;
        if (refusedBeforeSend.has(failure.code)) {
          finish();
          if (!required && failure.code === "confirmation_required") return send(true);
        } else {
          prepared.record(false);
          void cancel();
        }
        return report(failure);
      }
      signal.throwIfAborted();
      started = true;
      prepared.record(true);
      try {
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
    return send(false);
  };
}
