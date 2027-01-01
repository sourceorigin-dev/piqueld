import { useLocalSearchParams } from "expo-router";

import { CreateCredential, CreateLink } from "@/access.tsx";
import { Unavailable } from "@/browse.tsx";
import { Directory } from "@/directory.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";

export default function Create() {
  return <ProfileScreen content={Content} />;
}

/** The form for the `kind` of access in the link. An enrollment is for its `person`. */
function Content({ profile }: { profile: ViewProfile }) {
  const { kind, person } = useLocalSearchParams<{ kind: string; person?: string }>();
  switch (kind) {
    case "agent":
    case "token":
      return <CreateCredential profile={profile} agent={kind === "agent"} />;
    case "invitation":
      return <CreateLink profile={profile} />;
    case "enrollment":
      return (
        <Directory profile={profile}>
          {({ users }) => {
            const user = users.find((row) => row.user.id === person)?.user;
            return user === undefined ? (
              <Unavailable />
            ) : (
              <CreateLink profile={profile} account={user} />
            );
          }}
        </Directory>
      );
    default:
      return <Unavailable />;
  }
}
