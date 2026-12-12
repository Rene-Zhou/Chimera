/** 单元测试用：在 Node 中提供 window.chimeraInvoke 的记录型模拟。 */
type Handler = (args: unknown) => unknown;

export interface IpcMock {
  calls: { command: string; args: unknown }[];
  handlers: Record<string, Handler>;
}

export function installIpc(handlers: Record<string, Handler> = {}): IpcMock {
  const g = globalThis as unknown as { window?: unknown };
  if (!g.window) g.window = globalThis;
  const mock: IpcMock = { calls: [], handlers };
  (globalThis as unknown as Window).chimeraInvoke = (async (command: string, args?: unknown) => {
    mock.calls.push({ command, args });
    const h = mock.handlers[command];
    if (!h) throw { code: "internal" };
    return h(args);
  }) as Window["chimeraInvoke"];
  return mock;
}
