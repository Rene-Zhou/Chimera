import { beforeEach, describe, expect, it } from "vitest";
import type { AiConfig, Provider } from "../../../ipc/agent";
import { installIpc, type IpcMock } from "../test/ipc";
import { activeProvider, checkBaseUrl, clearKey, isExposed, isLocalHost, isLoopback, keyMissing, loadAiConfig, originChanged, patchAiConfig, providerInput, providerModels, refreshAiConfig, resetAiConfig, saveKey, saveProvider, useAiConfig, validKey } from "./aiConfig";

const provider = (patch: Partial<Provider> = {}): Provider => ({ id: "p1", name: "P", endpoint: "chat", baseUrl: "https://api.example.com/v1", model: "m", revision: "r1", host: "api.example.com", origin: "https://api.example.com", insecure: false, hasKey: false, keyStatus: "missing", ...patch });
const config = (patch: Partial<AiConfig> = {}): AiConfig => ({ schema_version: 1, enabled: true, activeProvider: "p1", providers: [provider()], ...patch });
let ipc: IpcMock;
beforeEach(() => {
  resetAiConfig();
  ipc = installIpc({ ai_config_get: () => config() });
});

describe("问答配置", () => {
  it("已激活服务可以暂时没有模型，也能读取旧版单模型", () => {
    const empty = provider({ model: "", models: [] });
    expect(activeProvider(config({ providers: [empty] }))).toBe(empty);
    expect(providerModels(empty)).toEqual([]);
    expect(providerModels(provider())).toEqual([{ id: "m" }]);
  });

  it("编辑提交打开表单时的版本，保留模型选项且不提交只读字段", async () => {
    const models = [{ id: "m", favorite: true, effort: "high" as const }];
    const before = provider({ models, preset: "example" });
    const input = providerInput(before);
    expect(input).toEqual({ name: "P", endpoint: "chat", baseUrl: before.baseUrl, model: "m", models, preset: "example" });
    ipc.handlers.ai_config_get = () => config({ providers: [provider({ revision: "r2" })] });
    await loadAiConfig();
    ipc.handlers.ai_provider_save = () => { throw { code: "provider_changed" }; };
    await expect(saveProvider(input, before.id, before.revision)).rejects.toEqual({ code: "provider_changed" });
    expect(ipc.calls.at(-1)).toEqual({ command: "ai_provider_save", args: { id: "p1", revision: "r1", provider: input } });
  });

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

  it("写入期间外部变更配置，写入后重新读取最新设置", async () => {
    await loadAiConfig();
    let release = (_: AiConfig) => {};
    ipc.handlers.ai_config_set = () => new Promise<AiConfig>((r) => { release = r; });
    const writing = patchAiConfig({ activeProvider: "p1" });
    let read = (_: AiConfig) => {};
    ipc.handlers.ai_config_get = () => new Promise<AiConfig>((r) => { read = r; });
    void refreshAiConfig();
    release(config());
    await new Promise((r) => setTimeout(r));
    read(config({ enabled: false }));
    await writing;
    expect(useAiConfig.getState().config?.enabled).toBe(false);
  });

  it("钥匙串尚未答复时，即使重新读取失败也保持结果未定", async () => {
    await loadAiConfig();
    ipc.handlers.ai_key_set = () => { throw { code: "credential_pending" }; };
    ipc.handlers.ai_config_get = () => { throw { code: "storage" }; };
    await expect(saveKey("p1", "r1", "k")).rejects.toEqual({ code: "credential_pending" });
    expect(useAiConfig.getState().config?.providers[0]).toMatchObject({ keyStatus: "pending", hasKey: false });
    ipc.handlers.ai_config_get = () => config({ providers: [provider({ keyStatus: "present", hasKey: true })] });
    await loadAiConfig();
    ipc.handlers.ai_key_clear = () => { throw { code: "credential_pending" }; };
    ipc.handlers.ai_config_get = () => { throw { code: "storage" }; };
    await expect(clearKey("p1")).rejects.toEqual({ code: "credential_pending" });
    expect(useAiConfig.getState().config?.providers[0]?.keyStatus).toBe("pending");
  });

  it("Key 格式与 Rust 一致", () => {
    expect(validKey("sk-abc_123")).toBe(true);
    for (const bad of ["", "a b", "密钥", "a\n", "x".repeat(4097)]) expect(validKey(bad)).toBe(false);
  });

  it("地址检查：https 可用，http 仅限本机与局域网", () => {
    expect(checkBaseUrl("https://api.example.com/v1")).toBe("ok");
    expect(checkBaseUrl("http://192.168.1.8:11434/v1")).toBe("insecure");
    expect(checkBaseUrl("http://[::1]:8080/v1")).toBe("loopback");
    expect(checkBaseUrl("http://example.com/v1")).toBe("public_http");
    for (const bad of ["", "api.example.com", "ftp://a.b", "https://u:p@a.b/", "https://a.b/?k=1", "https://a.b/#x"]) expect(checkBaseUrl(bad)).toBe("invalid");
    expect(isLocalHost("172.32.0.1")).toBe(false);
    expect(isLocalHost("172.31.0.1:80")).toBe(true);
  });

  it("回环地址不算离开本机，局域网明文 http 仍须警告", () => {
    for (const host of ["localhost", "localhost:8080", "api.localhost", "127.0.0.1:11434", "127.9.8.7", "::1", "[::1]:8080"]) {
      expect(isLoopback(host), host).toBe(true);
      expect(isLocalHost(host), host).toBe(true);
      expect(isExposed({ insecure: true, host }), host).toBe(false);
    }
    for (const host of ["192.168.1.8:11434", "10.0.0.2", "nas.local", "127.0.0.1.example.com", "localhost.example.com", "[fd00::1]:80"]) {
      expect(isLoopback(host), host).toBe(false);
      expect(isExposed({ insecure: true, host }), host).toBe(true);
    }
    expect(isExposed({ insecure: false, host: "api.example.com" })).toBe(false);
  });

  it("只有 scheme、host、port 变化才会使 Key 失效；本机服务不提示缺 Key", () => {
    expect(originChanged("https://a.example/v1", "https://a.example/v2")).toBe(false);
    expect(originChanged("https://a.example/v1", "https://a.example:8443/v1")).toBe(true);
    expect(keyMissing(provider())).toBe(true);
    expect(keyMissing(provider({ keyStatus: "unavailable" }))).toBe(false);
    expect(keyMissing(provider({ host: "localhost:8080", insecure: true }))).toBe(false);
  });
});
