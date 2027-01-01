/** The time of day `ms`, in Unix milliseconds, as hours and minutes in the system's format. */
export function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}
