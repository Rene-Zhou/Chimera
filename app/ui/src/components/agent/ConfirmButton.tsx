/** 不可撤销的操作：第一次点击变为确认，移开焦点或稍后恢复。 */
import { useEffect, useState } from "react";
import { Trash2 } from "lucide-react";
import { Icon } from "../Icon";

const RESET_MS = 5000;

export function ConfirmButton({ label, confirm, onConfirm, disabled, icon }: { label: string; confirm: string; onConfirm: () => void; disabled?: boolean; icon?: boolean }) {
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const timer = setTimeout(() => setArmed(false), RESET_MS);
    return () => clearTimeout(timer);
  }, [armed]);
  return (
    <button
      className={icon && !armed ? "ibtn" : "btn danger-text"}
      disabled={disabled}
      aria-label={armed ? confirm : label}
      onBlur={() => setArmed(false)}
      onClick={() => {
        if (armed) onConfirm();
        setArmed(!armed);
      }}
    >
      {icon && !armed ? <Icon icon={Trash2} size="sm" /> : armed ? confirm : label}
    </button>
  );
}
