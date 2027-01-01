import { useLocalSearchParams } from "expo-router";

import { Unavailable } from "@/browse.tsx";
import { Directory } from "@/directory.tsx";
import { Grants } from "@/grants.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";

export default function EditGrants() {
  return <ProfileScreen content={Content} />;
}

/** Edits the grants of the `person` or agent `credential` in the link. */
function Content({ profile }: { profile: ViewProfile }) {
  const { person, credential } = useLocalSearchParams<{ person?: string; credential?: string }>();
  return (
    <Directory profile={profile}>
      {({ users, credentials }) => {
        const account = users.find(({ user }) => user.id === person);
        if (account !== undefined)
          return (
            <Grants
              profile={profile}
              recipient={{
                kind: "account",
                id: account.user.id,
                label: account.user.username,
                grants: account.grants,
              }}
            />
          );
        const agent = credentials.find(({ id, kind }) => id === credential && kind === "agent");
        return Array.isArray(agent?.grants) ? (
          <Grants
            profile={profile}
            recipient={{ kind: "agent", id: agent.id, label: agent.name, grants: agent.grants }}
          />
        ) : (
          <Unavailable />
        );
      }}
    </Directory>
  );
}
