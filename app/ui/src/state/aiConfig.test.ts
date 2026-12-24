import { beforeEach, describe, expect, it } from "vitest";
import type { AiConfig, Provider } from "../../../ipc/agent";
import { installIpc, type IpcMock } from "../test/ipc";
import { activeProvider, checkBaseUrl, isLocalHost, keyMissing, loadAiConfig, originChanged, refreshAiConfig, resetAiConfig, saveKey, saveProvider, useAiConfig, validKey } from "./aiConfig";

const provider = (patch: Partial<Provider> = {}): Provider => ({ id: "p1", name: "P", endpoint: "chat", baseUrl: "https://api.example.com/v1", model: "m", revision: "r1", host: "api.example.com", origin: "https://api.example.com", insecure: false, hasKey: false, keyStatus: "missing", ...patch });
const config = (patch: Partial<AiConfig> = {}): AiConfig => ({ schema_version: 1, enabled: true, activeProvider: "p1", confirmBeforeSend: false, providers: [provider()], ...patch });
let ipc: IpcMock;
beforeEach(() => {
  resetAiConfig();
  ipc = installIpc({ ai_config_get: () => config() });
});

describe("问答配置", () => {
  it("较早发出的读取不覆盖后来的写入", async () => {
    let release = (_: AiConfig) => {};
    ipc.handlers.ai_config_get = () => new Promise<AiConfig>((r) => { release = r; });
    ipc.handlers.ai_provider_save = () => provider({ id: "p2" });
    ipc.handlers.ai_config_set = () => config({ activeProvider: "p2", providers: [provider({ id: "p2" })] });
    const load = loadAiConfig();
    await saveProvider({ name: "P", endpoint: "chat", baseUrl: "https://api.example.com/v1", model: "m" });
    release(config({ activeProvider: null, providers: [] }));
    await load;
    expect(activeProvider(useAiConfig.getState().config)?.id).toBe("p2");
  });

  it("没有读取过时，其他窗口的变更不触发读取", async () => {
    await refreshAiConfig();
    expect(ipc.calls).toEqual([]);
  });

  it("读取失败时保留已有配置", async () => {
    await loadAiConfig();
    ipc.handlers.ai_config_get = () => { throw { code: "storage" }; };
    await loadAiConfig();
    expect(useAiConfig.getState()).toMatchObject({ status: "ready", config: { enabled: true }, error: "storage" });
  });

  it("首次读取失败记下原因，重试成功后清除", async () => {
    ipc.handlers.ai_config_get = () => { throw { code: "credential_unavailable" }; };
    await loadAiConfig();
    expect(useAiConfig.getState()).toEqual({ status: "error", config: null, error: "credential_unavailable" });
    ipc.handlers.ai_config_get = () => config();
    await loadAiConfig();
    expect(useAiConfig.getState()).toMatchObject({ status: "ready", error: null });
  });

  it("提供方已保存但设为当前失败时不报成保存失败", async () => {
    ipc.handlers.ai_provider_save = () => provider({ id: "p2" });
    ipc.handlers.ai_config_set = () => { throw { code: "credential_unavailable" }; };
    const saved = await saveProvider({ name: "P", endpoint: "chat", baseUrl: "https://api.example.com/v1", model: "m" });
    expect(saved.id).toBe("p2");
    expect(ipc.calls.map((c) => c.command)).toEqual(["ai_provider_save", "ai_config_set", "ai_config_get"]);
  });

  it("Key 只出现在 ai_key_set 的参数中，成功与失败都不进入状态或错误", async () => {
    const key = "k".repeat(24);
    ipc.handlers.ai_key_set = () => null;
    await saveKey("p1", "r1", key);
    expect(ipc.calls[0]!.args).toEqual({ id: "p1", revision: "r1", key });
    expect(ipc.calls.filter((c) => JSON.stringify(c).includes(key)).map((c) => c.command)).toEqual(["ai_key_set"]);
    ipc.handlers.ai_key_set = () => { throw { code: "credential_unavailable" }; };
    const error: unknown = await saveKey("p1", "r1", key).catch((e: unknown) => e);
    expect(error).toEqual({ code: "credential_unavailable" });
    expect(JSON.stringify(useAiConfig.getState())).not.toContain(key);
  });

  it("Key 格式与 Rust 一致", () => {
    expect(validKey("sk-abc_123")).toBe(true);
    for (const bad of ["", "a b", "密钥", "a\n", "x".repeat(4097)]) expect(validKey(bad)).toBe(false);
  });

  it("地址检查：https 可用，http 仅限本机与局域网", () => {
    expect(checkBaseUrl("https://api.example.com/v1")).toBe("ok");
    expect(checkBaseUrl("http://192.168.1.8:11434/v1")).toBe("insecure");
    expect(checkBaseUrl("http://[::1]:8080/v1")).toBe("insecure");
    expect(checkBaseUrl("http://example.com/v1")).toBe("public_http");
    for (const bad of ["", "api.example.com", "ftp://a.b", "https://u:p@a.b/", "https://a.b/?k=1", "https://a.b/#x"]) expect(checkBaseUrl(bad)).toBe("invalid");
    expect(isLocalHost("172.32.0.1")).toBe(false);
    expect(isLocalHost("172.31.0.1:80")).toBe(true);
  });

  it("只有 scheme、host、port 变化才会使 Key 失效；本机服务不提示缺 Key", () => {
    expect(originChanged("https://a.example/v1", "https://a.example/v2")).toBe(false);
    expect(originChanged("https://a.example/v1", "https://a.example:8443/v1")).toBe(true);
    expect(keyMissing(provider())).toBe(true);
    expect(keyMissing(provider({ keyStatus: "unavailable" }))).toBe(false);
    expect(keyMissing(provider({ host: "localhost:8080", insecure: true }))).toBe(false);
  });
});
