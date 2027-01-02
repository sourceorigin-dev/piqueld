import { useLocalSearchParams } from "expo-router";
import type { ReactNode } from "react";

import { Unavailable, useSelection } from "./browse.tsx";
import type { Scope } from "./events.tsx";
import { ProfileFrame, type ViewProfile } from "./profileScreen.tsx";
import { Loading, Screen } from "./ui.tsx";

interface Props {
  /** Whether the content brings its own list instead of scrolling with the screen. */
  bare?: boolean;
  children: (scope: Scope) => ReactNode;
}

/** A screen about the whole installation, or the application, environment or deployment its route names. */
export function ScopedScreen({ bare = false, children }: Props) {
  return (
    <ProfileFrame bare={bare}>
      {(profile) => (
        <Scoped profile={profile} bare={bare}>
          {children}
        </Scoped>
      )}
    </ProfileFrame>
  );
}

function Scoped({ profile, bare, children }: Required<Props> & { profile: ViewProfile }) {
  const params = useLocalSearchParams<{
    application?: string;
    environment?: string;
    operation?: string;
    attempt?: string;
  }>();
  const { application, environment, pending } = useSelection(profile);
  if (
    (params.application !== undefined && application === undefined) ||
    (params.environment !== undefined && environment === undefined)
  ) {
    const missing = pending ? <Loading label="preview" /> : <Unavailable />;
    return bare ? <Screen>{missing}</Screen> : missing;
  }
  return children({
    profile,
    application: environment === undefined ? application?.id : undefined,
    environment,
    operation: params.operation,
    attempt: params.attempt === undefined ? undefined : Number(params.attempt),
  });
}
