import { settle, type Schemas } from "@piqueld/client";
import { useState } from "react";
import { Text } from "react-native";

import { useChange } from "./change.ts";
import { permitted } from "./commands.ts";
import { GrantDraft } from "./grants.tsx";
import { invitation } from "./passkeys.tsx";
import { useProfileVisible, type ViewProfile } from "./profileScreen.tsx";
import { failure } from "./session.ts";
import { usePalette } from "./theme.ts";
import { Button, Row, Section } from "./ui.tsx";

export type Access = { kind: "invitation" } | { kind: "enrollment"; user: Schemas["User"] };

interface Form {
  profile: ViewProfile;
  access: Access;
  describe: (grants: Schemas["Grants"]) => string;
  close: () => void;
}

export function CreateAccess({ profile, access, describe, close }: Form) {
  const [grants, update] = useState<Schemas["Grants"]>([]);
  const [issued, setIssued] = useState<string>();
  const { pending, confirm } = useChange(profile);
  const account = access.kind === "enrollment" ? access.user : undefined;
  const title = account === undefined ? "Invitation" : "Enrollment link";
  const details =
    account === undefined
      ? "Anyone with this link can create an account with the grants below."
      : "Anyone with this link can add a passkey to " + account.username + " and sign in as them.";
  const summary =
    account === undefined
      ? grants.length === 0
        ? "No grants"
        : describe(grants)
      : account.display_name + " · " + account.username;
  function review() {
    const body: Extract<Schemas["Manage"], { action: "create_invitation" | "create_enrollment" }> =
      account === undefined
        ? { action: "create_invitation", grants }
        : { action: "create_enrollment", user_id: account.id };
    confirm(
      "Create " + title.toLowerCase() + "?",
      [details, summary, "Works once within 24 hours."].join("\n\n"),
      "Create",
      false,
      async (client, current, _, signal) => {
        if (profile.origin === undefined) throw new Error("Sample only.");
        if (profile.account.id !== account?.id) {
          if (!permitted(current, undefined, "accounts:manage"))
            throw new Error("You need accounts:manage.");
        }
        if (account !== undefined) {
          const directory = await settle(client.GET("/api/v1/auth/directory", { signal }));
          if (!directory.ok) throw failure(directory.failure);
          const target = directory.data.users.find((row) => row.user.id === account.id);
          if (
            target?.user.username !== account.username ||
            target.user.display_name !== account.display_name
          )
            throw new Error("The account changed. Review it before creating a link.");
        }
        const result = await settle(client.POST("/api/v1/auth/manage", { body, signal }));
        if (!result.ok) throw failure(result.failure, body.action);
        const link = result.data.invitation_url;
        const parsed = typeof link === "string" ? invitation(link) : undefined;
        if (
          typeof link !== "string" ||
          parsed?.origin !== profile.origin ||
          parsed.create !== (account === undefined)
        )
          throw new Error("No usable link returned. Check Pending before creating another link.");
        return link;
      },
      setIssued,
    );
  }
  if (issued !== undefined)
    return (
      <Issued
        value={issued}
        title={title}
        close={close}
        detail="Works once within 24 hours. Send privately to the intended person."
      />
    );
  return (
    <>
      <Section footer="Works once within 24 hours. You can revoke it under Pending.">
        <Row title={account?.username ?? "Invite someone"} detail={details} />
      </Section>
      {account === undefined && (
        <GrantDraft
          profile={profile}
          agent={false}
          label="Initial grants"
          grants={grants}
          update={update}
          pending={pending}
        />
      )}
      <Section>
        <Button title={"Review " + title.toLowerCase()} disabled={pending} onPress={review} />
        <Button title="Cancel" disabled={pending} onPress={close} />
      </Section>
    </>
  );
}

function Issued({
  title,
  value,
  detail,
  close,
}: {
  title: string;
  value: string;
  detail: string;
  close: () => void;
}) {
  const [revealed, reveal] = useState(false);
  const palette = usePalette();
  const visible = useProfileVisible();
  return (
    <Section
      title={title}
      footer="Touch and hold to copy. You can’t retrieve it again after tapping Done."
    >
      <Row title="Created" detail={detail} />
      {revealed && visible && (
        <Text
          selectable
          style={{ padding: 16, fontFamily: "Menlo", fontSize: 15, color: palette.ink }}
        >
          {value}
        </Text>
      )}
      <Button
        title={revealed ? "Hide" : "Reveal"}
        onPress={() => {
          reveal(!revealed);
        }}
      />
      <Button title="Done" onPress={close} />
    </Section>
  );
}
