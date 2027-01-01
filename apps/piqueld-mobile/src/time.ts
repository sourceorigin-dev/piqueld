/** The time of day `ms`, in Unix milliseconds, as hours and minutes in the system's format. */
export function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}

/** `ms` as Today, Yesterday or a date. */
function day(ms: number): string {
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
