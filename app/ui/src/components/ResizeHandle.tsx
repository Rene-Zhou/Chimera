import { useRef, useState } from "react";

/** 面板宽度拖动手柄（7px，悬停显示 1px 强调色线）。`side` 为面板所在侧。 */
export function ResizeHandle({
  side,
  width,
  min,
  max,
  onChange,
  label,
}: {
  side: "left" | "right";
  width: number;
  min: number;
  max: number;
  onChange: (w: number) => void;
  label: string;
}) {
  const start = useRef<{ x: number; w: number } | null>(null);
  const [drag, setDrag] = useState(false);
  const clamp = (w: number) => Math.min(max, Math.max(min, Math.round(w)));
  return (
    <div
      className="rz"
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={width}
      tabIndex={0}
      data-drag={drag}
      onPointerDown={(e) => {
        start.current = { x: e.clientX, w: width };
        setDrag(true);
        e.currentTarget.setPointerCapture(e.pointerId);
      }}
      onPointerMove={(e) => {
        if (!start.current) return;
        const dx = e.clientX - start.current.x;
        onChange(clamp(start.current.w + (side === "left" ? dx : -dx)));
      }}
      onPointerUp={() => {
        start.current = null;
        setDrag(false);
      }}
      onKeyDown={(e) => {
        const step = e.shiftKey ? 32 : 8;
        if (e.key === "ArrowLeft") onChange(clamp(width + (side === "left" ? -step : step)));
        else if (e.key === "ArrowRight") onChange(clamp(width + (side === "left" ? step : -step)));
        else return;
        e.preventDefault();
      }}
    />
  );
}
