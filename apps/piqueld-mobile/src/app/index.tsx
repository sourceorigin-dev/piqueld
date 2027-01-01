import { Redirect } from "expo-router";

import { useProfiles } from "@/profileScreen.tsx";

/** Open the profile used last, or the list to choose or add one. */
export default function Launch() {
  const selected = useProfiles()?.[0];
  return (
    <Redirect
      href={
        selected?.signedIn === true
          ? { pathname: "/profiles/[profile]", params: { profile: selected.id } }
          : "/profiles"
      }
    />
  );
}
