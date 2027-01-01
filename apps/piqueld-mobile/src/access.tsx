import { settle, type Schemas } from "@piqueld/client";
import { router, Stack } from "expo-router";
import { useState } from "react";
import { Keyboard, Share } from "react-native";

import { useChange } from "./change.ts";
import { permitted } from "./commands.ts";
import { describe, GrantDraft } from "./grants.tsx";
import { invitation } from "./passkeys.tsx";
import { useProfileVisible, type ViewProfile } from "./profileScreen.tsx";
import { failure } from "./session.ts";
import { reportFailure, Input, Button, Headline, Row, Section } from "./ui.tsx";

/** The form for a link that invites someone, or adds a passkey to `account`. It works once. */
export function CreateLink({
  profile,
  account,
}: {
  profile: ViewProfile;
  account?: Schemas["User"];
}) {
  const [grants, update] = useState<Schemas["Grants"]>([]);
  const [issued, setIssued] = useState<string>();
  const { pending, confirm } = useChange(profile, issued === undefined && grants.length > 0);
  const title = account === undefined ? "Invitation" : "Passkey link";
  const details =
    account === undefined
      ? "Anyone with this link can create an account with this access."
      : "Anyone with this link can add a passkey to " + account.username + " and sign in as them.";
  const summary =
    account === undefined
      ? grants.length === 0
        ? "No access yet"
        : describe(profile, grants)
      : `${account.display_name} (${account.username})`;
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
          throw new Error(
            "No usable link returned. Check the links waiting to be used before creating another.",
          );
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
        detail="Works once within 24 hours. Send it privately to the person it’s for."
      />
    );
  return (
    <>
      <Stack.Screen options={{ title: account === undefined ? "Invite someone" : title }} />
      <Section footer="Works once within 24 hours. Revoke it from People and agents.">
        <Row title={account?.username ?? "A new account"} icon="link" detail={details} />
      </Section>
      {account === undefined && (
        <GrantDraft profile={profile} agent={false} grants={grants} update={update} />
      )}
      <Section>
        <Button
          primary
          title={pending ? "Creating…" : "Create link"}
          disabled={pending}
          onPress={review}
        />
      </Section>
    </>
  );
}

/** The form for an agent, or for a token that scripts sign in with. */
export function CreateCredential({ profile, agent }: { profile: ViewProfile; agent: boolean }) {
  const title = agent ? "Agent" : "API token";
  const [grants, update] = useState<Schemas["Grants"]>([]);
  const [issued, setIssued] = useState<string>();
  const [name, setName] = useState("");
  const initialExpiry = agent ? "30" : "90";
  const [expiry, setExpiry] = useState(initialExpiry);
  const [binding, setBinding] = useState("");
  const { pending, confirm } = useChange(
    profile,
    issued === undefined &&
      (grants.length > 0 || name !== "" || expiry !== initialExpiry || binding !== ""),
  );
  const days = Number(expiry.trim());
  const permanent = !agent && expiry.trim() === "";
  const valid =
    permanent ||
    (/^[0-9]+$/.test(expiry.trim()) &&
      Number.isSafeInteger(days) &&
      days > 0 &&
      days <= 4294967295);
  const tailnet = binding.trim() === "" ? null : binding.trim();
  function review() {
    Keyboard.dismiss();
    const common = { name: name.trim(), grants, tailnet };
    const body: Extract<Schemas["Manage"], { action: "create_token" | "create_agent" }> = agent
      ? { action: "create_agent", days, ...common }
      : { action: "create_token", days: permanent ? null : days, ...common };
    confirm(
      "Create " + (agent ? "agent" : "API token") + "?",
      [
        common.name,
        permanent ? "Never expires" : "Expires in " + String(days) + " days",
        tailnet === null ? "From anywhere" : "Only from " + tailnet,
        describe(profile, grants),
      ].join("\n\n"),
      "Create",
      false,
      async (client, _, __, signal) => {
        const result = await settle(client.POST("/api/v1/auth/manage", { body, signal }));
        if (!result.ok) throw failure(result.failure, body.action);
        const token = result.data.token;
        if (typeof token !== "string" || token === "")
          throw new Error("No usable token returned. Check the directory before creating another.");
        return token;
      },
      setIssued,
    );
  }
  if (issued !== undefined)
    return (
      <Issued
        title={title}
        detail={`${name.trim()} signs in with this. Store it privately.`}
        value={issued}
      />
    );
  return (
    <>
      <Stack.Screen options={{ title: agent ? "New agent" : "New API token" }} />
      <Section
        footer={
          !valid
            ? "Enter a whole number of days."
            : permanent
              ? "This token never expires."
              : "The installation may limit how long it lasts."
        }
      >
        <Input
          label="Name"
          value={name}
          onChangeText={setName}
          placeholder={agent ? "Release assistant" : "CI"}
        />
        <Input
          label={agent ? "Days until it expires" : "Days until it expires (empty for never)"}
          value={expiry}
          onChangeText={setExpiry}
          keyboardType="number-pad"
        />
        <Input
          label="Only from this tailnet user or tag (optional)"
          placeholder="tag:ci"
          value={binding}
          onChangeText={setBinding}
        />
      </Section>
      <GrantDraft profile={profile} agent={agent} grants={grants} update={update} />
      <Section footer="It never gets more access than your account has.">
        <Button
          primary
          title={pending ? "Creating…" : agent ? "Create agent" : "Create token"}
          disabled={pending || name.trim() === "" || !valid}
          onPress={review}
        />
      </Section>
    </>
  );
}

/**
 * A secret the daemon shows once, hidden until asked for. The screen can’t be
 * swiped away by accident; leaving it goes back, or runs `close`.
 */
export function Issued({
  title,
  value,
  detail,
  close = router.back,
}: {
  title: string;
  value: string;
  detail: string;
  close?: () => void;
}) {
  const [revealed, reveal] = useState(false);
  const visible = useProfileVisible();
  return (
    <>
      <Stack.Screen
        options={{ title, gestureEnabled: false, unstable_headerLeftItems: () => [] }}
      />
      <Headline title={`${title} created`} tone="ok" detail={detail} />
      <Section footer="piqueld can’t show this again.">
        {revealed && visible && <Row title="Keep this secret" code detail={value} />}
        <Button
          title={revealed ? "Hide" : "Show"}
          onPress={() => {
            reveal(!revealed);
          }}
        />
        <Button
          title="Copy or share…"
          onPress={() => {
            Share.share({ message: value }).catch(reportFailure);
          }}
        />
      </Section>
      <Section>
        <Button primary title="Done" onPress={close} />
      </Section>
    </>
  );
}
