import { afterEach, expect, it, vi } from "vitest";
import { installIpc } from "../../test/ipc";
import { nativeMarker, useReadingSurface } from "../surface";
import { measure } from "./layout";
import { COMMAND_LIMIT, startPolling } from "./poll";

it("启动标记只接受顶层自有、不可重定义的只读数字，拒绝访问器且不求值", () => {
  function host(marker: PropertyDescriptor, parent?: Window) {
    const w = Object.defineProperty({}, "chimeraNativeReader", marker);
    return Object.assign(w, { top: parent ?? w }) as Window;
  }
  const top = host({ value: 1 });
  expect(nativeMarker(top)).toBe(true);
  const inherited = Object.create(top);
  inherited.top = inherited;
  expect(nativeMarker(inherited)).toBe(false);
  expect(nativeMarker(host({ value: 1 }, top))).toBe(false);
  expect(nativeMarker(host({ value: 1, writable: true }))).toBe(false);
  expect(nativeMarker(host({ value: 1, configurable: true }))).toBe(false);
  expect(nativeMarker(host({ value: "1" }))).toBe(false);
  expect(nativeMarker(host({ get() { throw new Error(); } }))).toBe(false);
});

it("保留键盘偏移和正文尺寸，拒绝空视口、超限及合并后完全遮挡的矩形", () => {
  const viewport = { x: 12, y: 25, width: 200, height: 100 };
  const rect = { x: 0, y: 0, width: 400, height: 720 };
  const top = { ...viewport, height: 50 };
  const surface = { ...useReadingSurface.getState(), rect, visible: true, overlays: { top } };
  expect(measure(surface, viewport, false)).toEqual({ viewport, rect, overlays: [top], visible: false });
  expect(measure(surface, { ...viewport, x: NaN }, true)).toBeNull();
  expect(measure(surface, { ...viewport, height: 0 }, true)).toBeNull();
  expect(measure(surface, { ...viewport, y: 720 }, true)).toBeNull();
  expect(measure({ ...surface, overlays: { top, bottom: { ...top, y: 75 } } }, viewport, true)).toBeNull();
  expect(measure({ ...surface, overlays: Object.fromEntries(Array.from({ length: 17 }, (_, i) => [i, top])) }, viewport, true)).toBeNull();
  expect(measure({ ...surface, occluders: { mask: "sheet" } }, viewport, true)).toBeNull();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("系统保存不阻塞下一批，重复返回只执行一次，超时回失败且销毁后旧批次失效", async () => {
  vi.useFakeTimers();
  vi.stubGlobal("window", new EventTarget());
  vi.stubGlobal("document", new EventTarget());
  const back = { kind: "back", id: "b".repeat(43) };
  const save = { kind: "save", id: "s".repeat(43) };
  let release!: (batch: unknown[]) => void;
  const blocked = new Promise<unknown[]>(resolve => { release = resolve; });
  let polls = 0;
  const ipc = installIpc({ reader_poll: () => {
    polls++;
    if (polls === 1) return [save, back, back];
    if (polls === 2) return [save];
    if (polls > 21) return blocked;
    return [];
  } });
  Object.assign(window, { chimeraInvoke: Reflect.get(globalThis, "chimeraInvoke") });
  const handlers = { back: vi.fn(() => true), save: vi.fn(() => new Promise<boolean>(() => {})), event: vi.fn(), epoch: () => 0, lost: vi.fn() };
  const stop = startPolling(handlers);
  await vi.advanceTimersByTimeAsync(1300);
  expect(handlers.back).toHaveBeenCalledTimes(1);
  expect(handlers.save).toHaveBeenCalledTimes(1);
  expect(ipc.calls.map(c => c.args)).toContainEqual({ request: { reply: { ...back, handled: true } } });
  expect(ipc.calls.map(c => c.args)).toContainEqual({ request: { reply: { ...save, saved: false } } });
  expect(polls).toBe(22);
  stop();
  release([{ ...back, id: "c".repeat(43) }]);
  await vi.advanceTimersByTimeAsync(2000);
  expect(handlers.back).toHaveBeenCalledTimes(1);
  expect(polls).toBe(22);
});

it("轮询期限覆盖宿主 2 秒交接：慢回执不算失联，超时与迟到失败只带发起时的代次", async () => {
  vi.useFakeTimers();
  vi.stubGlobal("window", new EventTarget());
  vi.stubGlobal("document", new EventTarget());
  expect(COMMAND_LIMIT).toBeGreaterThan(2000);
  let fail!: (error: unknown) => void;
  let polls = 0;
  installIpc({ reader_poll: () => {
    polls++;
    // 第一轮模拟大书解码目录时主线程拖慢的回执，第二轮永不结算。
    if (polls === 1) return new Promise(resolve => setTimeout(() => resolve([]), 1150));
    if (polls === 2) return new Promise((_, reject) => { fail = reject; });
    return [];
  } });
  Object.assign(window, { chimeraInvoke: Reflect.get(globalThis, "chimeraInvoke") });
  let epoch = 1;
  const handlers = { back: vi.fn(() => true), save: vi.fn(async () => true), event: vi.fn(), epoch: () => epoch, lost: vi.fn() };
  const stop = startPolling(handlers);
  await vi.advanceTimersByTimeAsync(1200);
  expect(polls).toBe(2);
  expect(handlers.lost).not.toHaveBeenCalled();
  // 第二轮发起后用户重试，新挂载取得新代次。
  epoch = 2;
  await vi.advanceTimersByTimeAsync(COMMAND_LIMIT - 10);
  expect(handlers.lost).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(20);
  expect(handlers.lost).toHaveBeenCalledTimes(1);
  expect(handlers.lost).toHaveBeenLastCalledWith(1);
  // 单飞：失联期间不并发重发。迟到失败仍只归于发起时的代次。
  expect(polls).toBe(2);
  fail({ code: "content_unavailable" });
  await vi.advanceTimersByTimeAsync(0);
  expect(handlers.lost).toHaveBeenCalledTimes(2);
  expect(handlers.lost).toHaveBeenLastCalledWith(1);
  await vi.advanceTimersByTimeAsync(100);
  expect(polls).toBeGreaterThan(2);
  stop();
});
