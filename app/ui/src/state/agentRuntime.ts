/**
 * 问答运行时与预设的唯一接入点。运行时含 AI SDK，只能在用户第一次提问时按需加载，不进入首屏包；
 * 其他模块不得直接引用 `../agent/runtime`。单元测试用 {@link setRuntimeLoader} 换成替身。
 */
import { PRESETS, type ProviderPreset } from "../agent/presets";
import type { AgentRuntime } from "../agent/types";

export type { ProviderPreset };

export const providerPresets: readonly ProviderPreset[] = PRESETS;

type Loader = () => Promise<AgentRuntime>;

const loadBundled: Loader = async () => {
  // 与运行时的能力检查一致。提前检查，才能与“无法读取书中内容”区分开，并保留用户的提问。
  if (typeof ReadableStream !== "function" || typeof TransformStream !== "function" || typeof TextDecoderStream !== "function") throw new Error("unsupported");
  return await import("../agent/runtime");
};
let loader = loadBundled;

/** 加载运行时。系统网页组件缺少所需能力或文件损坏时拒绝，由调用方提示问答不可用。 */
export function loadRuntime(): Promise<AgentRuntime> {
  return loader();
}

/** 测试用：替换加载方式，传 null 恢复。 */
export function setRuntimeLoader(next: Loader | null) {
  loader = next ?? loadBundled;
}
