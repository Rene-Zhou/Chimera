import type { ReaderEvent, WindowReply } from "../../../../ipc/mobile-reader";
import { takeStartupEvents } from "../surface";
import { invokeCommand } from "../../ipc/client";

export type ViewEvent = Exclude<ReaderEvent, { kind: "back" | "save" }>;

/**
 * 主窗口等待单条宿主命令（轮询、更新）的期限，毫秒。宿主命令交接期限为 2 秒
 * （`app/src-tauri/src/protocol/mobile/runtime/dispatch.rs` 的 `HANDOFF`）；大书解码目录、
 * 首次渲染时主线程调度还会再推迟回执，须留出余量，否则会把慢回执误判为失联。
 */
export const COMMAND_LIMIT = 2500;

interface PollHandlers {
  event(event: ViewEvent): void;
  save(): Promise<boolean>;
  back(): boolean;
  /** 发起轮询时读取的视图/挂载代次，原样交给同一次轮询的 `lost`。 */
  epoch(): number;
  /**
   * 该次轮询超时或失败，批次可能丢失。`epoch` 是发起时的代次：只能作用于当时已交给宿主的
   * 视图或挂载，之后才开始的重试或新视图不受旧轮询牵连。
   */
  lost(epoch: number): void;
}

/** 单飞轮询属于窗口。保存异步取位时，下一批必须还能送达位置和系统返回。 */
export function startPolling(handlers: PollHandlers) {
  let stopped = false;
  let running = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  let back: Extract<WindowReply, { kind: "back" }> | undefined;
  let save: Extract<WindowReply, { kind: "save" }> | undefined;
  let saving: string | undefined;
  let sendBack = false, sendSave = false;
  let watchdog: ReturnType<typeof setTimeout> | undefined;

  function schedule(delay = 0) {
    if (stopped || running) return;
    clearTimeout(timer);
    timer = setTimeout(poll, delay);
  }

  function accept(event: ReaderEvent) {
    if (event.kind === "back") {
      if (back?.id !== event.id) back = { ...event, handled: handlers.back() };
      sendBack = true;
    } else if (event.kind === "save") {
      if (saving === event.id) return;
      if (save?.id === event.id) {
        sendSave = true;
        return;
      }
      saving = event.id;
      const complete = (saved: boolean) => {
        if (stopped || saving !== event.id) return;
        clearTimeout(saveTimer);
        saving = undefined;
        save = { ...event, saved };
        sendSave = true;
        schedule();
      };
      clearTimeout(saveTimer);
      saveTimer = setTimeout(() => complete(false), 850);
      void handlers.save().then(complete, () => complete(false));
    } else handlers.event(event);
  }

  async function poll() {
    if (stopped || running) return;
    running = true;
    for (const event of takeStartupEvents()) accept(event);
    const reply = (sendBack ? back : sendSave ? save : null) ?? null;
    // 不并发重发失联的 poll。恢复后继续轮询，原有视图须重新建立。
    // 宿主按提交顺序执行命令，此后才提交的挂载不会被这一批取走事件，按发起时代次隔离。
    const epoch = handlers.epoch();
    const lost = () => handlers.lost(epoch);
    watchdog = setTimeout(lost, COMMAND_LIMIT);
    let delay = 50;
    try {
      const batch = await invokeCommand("reader_poll", { request: { reply } });
      if (stopped) return;
      if (reply?.kind === "back" && back === reply) sendBack = false;
      if (reply?.kind === "save" && save === reply) sendSave = false;
      if (!Array.isArray(batch) || batch.length > 32) throw new Error();
      for (const event of batch) accept(event);
      if (batch.length || sendBack || sendSave) delay = 0;
    } catch {
      // 批次可能丢失，不能继续展示原视图。保留系统回复以便重交。
      if (!stopped) lost();
    } finally {
      clearTimeout(watchdog);
      running = false;
      schedule(delay);
    }
  }

  const wake = () => schedule();
  document.addEventListener("visibilitychange", wake);
  window.addEventListener("focus", wake);
  schedule();
  return () => {
    stopped = true;
    clearTimeout(timer);
    clearTimeout(saveTimer);
    clearTimeout(watchdog);
    document.removeEventListener("visibilitychange", wake);
    window.removeEventListener("focus", wake);
  };
}
