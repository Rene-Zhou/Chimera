import { useEffect, useRef } from "react";

const memory = new Map<string, number>();

/** 面板滚动位置在切换视图后保留（DESIGN §4.3）。返回初始偏移与滚动元素 ref。 */
export function useScrollMemory(key: string) {
  const ref = useRef<HTMLDivElement>(null);
  const initial = memory.get(key) ?? 0;
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const save = () => memory.set(key, el.scrollTop);
    el.addEventListener("scroll", save, { passive: true });
    return () => el.removeEventListener("scroll", save);
  }, [key]);
  return { ref, initial };
}
