/**
 * Formats a duration, scaling through units so large spans stay readable:
 * 8.3 s, 4 min, 1 h 5 min, 2 d 3 h. Sub-minute spans keep one decimal.
 */
export function formatDuration(ms: number): string {
  const clamped = Math.max(0, ms);
  const s = Math.round(clamped / 100) / 10;
  if (s < 60) return `${s.toFixed(1)} s`;
  const min = Math.round(clamped / 60_000);
  if (min < 60) return `${min} min`;
  const h = Math.floor(min / 60);
  if (h < 24) return min % 60 ? `${h} h ${min % 60} min` : `${h} h`;
  const d = Math.floor(h / 24);
  return h % 24 ? `${d} d ${h % 24} h` : `${d} d`;
}
