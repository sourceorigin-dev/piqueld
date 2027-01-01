/** The time of day `ms`, in Unix milliseconds, as hours and minutes in the system's format. */
export function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}

/** The day and time of `ms`, leaving out the year when it's this one. */
export function dateTime(ms: number): string {
  return `${day(ms)}, ${clock(ms)}`;
}

/** `ms` as Today, Yesterday or a date. */
export function day(ms: number): string {
  const date = new Date(ms);
  const now = new Date();
  const days = Math.round(
    (new Date(now).setHours(0, 0, 0, 0) - new Date(date).setHours(0, 0, 0, 0)) / 86_400_000,
  );
  if (days === 0) return "Today";
  if (days === 1) return "Yesterday";
  return date.toLocaleDateString([], {
    month: "short",
    day: "numeric",
    ...(date.getFullYear() === now.getFullYear() ? {} : { year: "numeric" }),
  });
}

/** How long ago `ms` was, as a few characters such as `8m`, or its date after a week. */
export function ago(ms: number): string {
  const minutes = Math.floor((Date.now() - ms) / 60_000);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${String(minutes)}m`;
  if (minutes < 1440) return `${String(Math.floor(minutes / 60))}h`;
  return minutes < 10_080 ? `${String(Math.floor(minutes / 1440))}d` : day(ms);
}

/** How long ago `ms` was, to follow a verb, as in "deployed 8m ago". */
export function since(ms: number): string {
  const short = ago(ms);
  return short === "now" ? "just now" : /^\d+[mhd]$/.test(short) ? `${short} ago` : `on ${short}`;
}

/** A length of time in `ms`, to the precision someone would say it with. */
export function duration(ms: number): string {
  const seconds = ms / 1000;
  if (seconds < 10) return `${seconds.toFixed(1)}s`;
  if (seconds < 60) return `${String(Math.round(seconds))}s`;
  const minutes = Math.floor(seconds / 60);
  const [whole, rest] =
    minutes < 60
      ? [`${String(minutes)}m`, `${String(Math.floor(seconds % 60))}s`]
      : [`${String(Math.floor(minutes / 60))}h`, `${String(minutes % 60)}m`];
  return rest.startsWith("0") ? whole : `${whole} ${rest}`;
}
