/** Takes GitHub's `2026-12-29T08:04:31Z` and the runner's own form with a space. */
export const time = (text: string) =>
  new Date(text.replace(" ", "T")).getTime();
const two = (n: number) => String(n).padStart(2, "0");
/** `4m 17s` */
export function span(seconds: number) {
  const minutes = Math.floor(seconds / 60);
  if (!minutes) return `${Math.round(seconds)}s`;
  return minutes < 60
    ? `${minutes}m ${Math.floor(seconds % 60)}s`
    : `${Math.floor(minutes / 60)}h ${two(minutes % 60)}m`;
}
/** Seconds between two times. Undefined when either is unknown. */
export function between(
  from: string | null | undefined,
  to: string | number | null | undefined,
) {
  if (!from || !to) return undefined;
  const end = typeof to === "number" ? to : time(to);
  // Clocks of two computers can disagree a little.
  const seconds = Math.max(0, Math.round((end - time(from)) / 1000));
  return Number.isNaN(seconds) ? undefined : seconds;
}
export function took(
  from: string | null | undefined,
  to: string | number | null,
) {
  const seconds = between(from, to);
  return seconds === undefined ? "" : span(seconds);
}

export const join = (...parts: (string | null | undefined | false)[]) =>
  parts.filter(Boolean).join(" · ");
