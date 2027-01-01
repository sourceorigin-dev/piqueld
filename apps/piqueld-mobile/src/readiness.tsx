import { polling, type Health } from "./health.ts";
import { profiles, useLive, type ViewProfile } from "./profileScreen.tsx";
import type { Profile } from "./profiles.ts";
import { sampleHealth } from "./sample.ts";
import type { RowProps } from "./ui.tsx";

/** The daemon’s checks and the applications’ problems, read again while the screen is in front. */
export function useHealth(profile: ViewProfile | Profile): {
  data?: Health | undefined;
  error: Error | null;
} {
  const query = useLive(profile, (login) => ({ ...profiles.health(login), ...polling }));
  return profile.origin === undefined
    ? {
        data: { ...sampleHealth, applications: { data: profile.simulation.overview } },
        error: null,
      }
    : query;
}

/** Whether the daemon answers at its public address, without signing in. */
export function useLiveness(profile: ViewProfile): RowProps {
  const title = "HTTPS address";
  const { data, error } = useLive(profile, (login) => ({
    ...profiles.liveness(login),
    ...polling,
  }));
  if (profile.origin === undefined) return { title, value: "Answering", tone: "ok" };
  if (error !== null) return { title, value: "Unreachable", tone: "warn", detail: error.message };
  if (data === undefined) return { title, busy: true };
  return data
    ? { title, value: "Answering", tone: "ok" }
    : { title, value: "Unexpected reply", tone: "warn" };
}
