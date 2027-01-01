import { Stack, useLocalSearchParams } from "expo-router";

import { Read } from "@/browse.tsx";
import { Changes } from "@/changes.tsx";
import { updates, type Status } from "@/maintenance.ts";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { groups, rest, versionName } from "@/releaseNotes.ts";
import { sampleUpdates } from "@/sample.ts";
import { Empty } from "@/ui.tsx";

export default function ReleaseNotes() {
  return <ProfileScreen content={Content} />;
}

/** Everything one available build changed, with what to do before updating first. */
function Content({ profile }: { profile: ViewProfile }) {
  const { version } = useLocalSearchParams<{ version: string }>();
  return (
    <>
      <Stack.Screen options={{ title: versionName(version) }} />
      <Read<Status>
        profile={profile}
        resource="updates"
        label="release notes"
        load={updates}
        sample={() => sampleUpdates}
      >
        {({ release_notes: notes }) => {
          const note = notes?.find((item) => item.version.number === version);
          const all = note === undefined ? [] : groups(note);
          const sections = [
            ...all.filter(({ breaking }) => breaking),
            ...all.filter(({ breaking }) => !breaking),
          ];
          const more = note === undefined ? undefined : rest(note);
          if (sections.length === 0)
            return (
              <Empty
                icon="doc.text"
                title="No summary"
                detail={
                  more === undefined ? "Nobody wrote notes for this build." : `It has ${more}.`
                }
              />
            );
          return (
            <>
              {sections.map(({ title, changes }, i) => (
                <Changes
                  key={title}
                  title={title}
                  changes={changes}
                  {...(i === sections.length - 1 && more !== undefined
                    ? { footer: `Plus ${more}.` }
                    : {})}
                />
              ))}
            </>
          );
        }}
      </Read>
    </>
  );
}
