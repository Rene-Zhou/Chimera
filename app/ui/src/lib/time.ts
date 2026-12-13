/** 相对时间（DESIGN §7）：7 天内用 Intl.RelativeTimeFormat，更早显示日期。时间戳单位为秒。 */
export function relativeTime(epochSeconds: number, locale: string, now = Date.now()): string {
  const diff = epochSeconds * 1000 - now;
  const abs = Math.abs(diff);
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  const minute = 60_000;
  const hour = 60 * minute;
  const day = 24 * hour;
  if (abs < minute) return rtf.format(0, "minute");
  if (abs < hour) return rtf.format(Math.round(diff / minute), "minute");
  if (abs < day) return rtf.format(Math.round(diff / hour), "hour");
  if (abs < 7 * day) return rtf.format(Math.round(diff / day), "day");
  return new Intl.DateTimeFormat(locale, { month: "long", day: "numeric" }).format(new Date(epochSeconds * 1000));
}
