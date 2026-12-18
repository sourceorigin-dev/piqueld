/** A deployment's state. */
export type State = "running" | "failed";

/** Labels `state`, with no case for `"failed"`. */
export function label(state: State): string {
  let label = "unknown";
  switch (state) {
    case "running":
      label = "Running";
      break;
  }
  return label;
}
