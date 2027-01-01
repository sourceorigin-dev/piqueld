import type { Schemas } from "@piqueld/client";
import type { ComponentType } from "react";

import { Unavailable, useSelection } from "./browse.tsx";
import { ProfileFrame, type ViewProfile } from "./profileScreen.tsx";
import { Loading, Screen } from "./ui.tsx";

export interface EnvironmentProps {
  profile: ViewProfile;
  application: Schemas["ApplicationSummary"];
  environment: Schemas["EnvironmentSummary"];
}

interface Props {
  content: ComponentType<EnvironmentProps>;
  /** Whether the content brings its own list instead of scrolling with the screen. */
  bare?: boolean;
}

/** A screen about the environment or preview its route names. */
export function EnvironmentScreen({ content, bare = false }: Props) {
  return (
    <ProfileFrame bare={bare}>
      {(profile) => <Selected profile={profile} content={content} bare={bare} />}
    </ProfileFrame>
  );
}

function Selected({ profile, content: Content, bare }: Required<Props> & { profile: ViewProfile }) {
  const { application, environment, pending } = useSelection(profile);
  if (application !== undefined && environment !== undefined)
    return <Content profile={profile} application={application} environment={environment} />;
  const missing = pending ? <Loading label="preview" /> : <Unavailable />;
  return bare ? <Screen>{missing}</Screen> : missing;
}
