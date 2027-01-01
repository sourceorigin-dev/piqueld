import type { Schemas } from "@piqueld/client";
import { useState } from "react";

import { refresh } from "./browse.tsx";
import type { ViewProfile } from "./profileScreen.tsx";
import { Button, Section } from "./ui.tsx";

export interface Scope {
  profile: ViewProfile;
  environment: Schemas["EnvironmentSummary"] | undefined;
}

export function usePages<T extends number | string>(label: string, profile: ViewProfile) {
  const [pages, setPages] = useState<T[]>([]);
  const reset = () => {
    setPages([]);
  };
  const cursor = pages.at(-1);
  return {
    cursor,
    reset,
    newer:
      cursor === undefined ? null : (
        <Section>
          <Button
            title={`Newer ${label}`}
            onPress={() => {
              setPages(pages.slice(0, -1));
            }}
          />
        </Section>
      ),
    older: (next: T | null | undefined) =>
      next === undefined || next === null || pages.includes(next) ? null : (
        <Section>
          <Button
            title={`Older ${label}`}
            onPress={() => {
              setPages([...pages, next]);
            }}
          />
        </Section>
      ),
    reload:
      profile.origin === undefined ? null : (
        <Section>
          <Button
            title="Refresh"
            onPress={() => {
              reset();
              refresh(profile.id);
            }}
          />
        </Section>
      ),
  };
}

export function subject(profile: ViewProfile, environment: string) {
  for (const app of profile.applications) {
    const env = app.environments.find((item) => item.id === environment);
    if (env !== undefined) return `${app.name} / ${env.name}`;
  }
  return environment;
}
