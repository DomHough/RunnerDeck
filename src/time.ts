/** Takes GitHub's `2026-12-29T08:04:31Z` and the runner's own form with a space. */
export const time = (text: string) =>
  new Date(text.replace(" ", "T")).getTime();
const two = (n: number) => String(n).padStart(2, "0");
/** `4m 17s`, or nothing when either end is unknown. */
export function took(
  from: string | null | undefined,
  to: string | number | null,
) {
  if (!from || !to) return "";
  const end = typeof to === "number" ? to : time(to);
  const seconds = Math.max(0, Math.round((end - time(from)) / 1000));
  if (Number.isNaN(seconds)) return "";
  const minutes = Math.floor(seconds / 60);
  if (!minutes) return `${seconds}s`;
  return minutes < 60
    ? `${minutes}m ${seconds % 60}s`
    : `${Math.floor(minutes / 60)}h ${two(minutes % 60)}m`;
}

export const join = (...parts: (string | null | undefined | false)[]) =>
  parts.filter(Boolean).join(" · ");
