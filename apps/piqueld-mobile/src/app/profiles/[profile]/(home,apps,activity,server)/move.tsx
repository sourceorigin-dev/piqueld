import { settle, type Schemas } from "@piqueld/client";
import { router } from "expo-router";
import { useState } from "react";
import { Keyboard } from "react-native";

import { Issued } from "@/access.tsx";
import { useChange } from "@/change.ts";
import { permitted } from "@/commands.ts";
import { Menu } from "@/filters.tsx";
import { readResult } from "@/integration.tsx";
import { invitation } from "@/passkeys.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { failure } from "@/session.ts";
import { Input, Button, Row, Section } from "@/ui.tsx";

type Plan = Schemas["DashboardMovePlan"];
const choices = ["Tailscale", "Private hostname", "Localhost"] as const;
const advice: Record<Schemas["DashboardMoveDependency"], string> = {
  sessions: "Sign in again on each device. This profile stays at the old address.",
  mcp_at_dashboard: "Reconnect MCP clients at the new dashboard address.",
  github_app: "Check the connected GitHub App’s URLs after the move.",
};

export default function MoveDashboard() {
  return <ProfileScreen content={Move} />;
}

function Move({ profile }: { profile: ViewProfile }) {
  const [mode, select] = useState<(typeof choices)[number]>("Tailscale");
  const [input, edit] = useState("");
  const [plan, review] = useState<Plan>();
  const [started, finish] = useState<Schemas["DashboardMoveStarted"]>();
  const { pending, send, confirm } = useChange(
    profile,
    started === undefined && (mode !== choices[0] || input !== "" || plan !== undefined),
  );
  const hostname = input.trim().toLowerCase();
  const address: Schemas["DashboardAddress"] =
    mode === "Tailscale"
      ? { kind: "tailnet" }
      : mode === "Localhost"
        ? { kind: "localhost" }
        : { kind: "custom", hostname };
  function check() {
    Keyboard.dismiss();
    review(undefined);
    if (profile.origin === undefined) {
      review({
        from: "https://console.example.com",
        to:
          address.kind === "localhost"
            ? "http://localhost:7845"
            : "https://" + (address.kind === "custom" ? hostname : "console.example.ts.net"),
        accounts: ["ada", "kai"],
        dependencies: ["sessions", "github_app"],
      });
      return;
    }
    void send(
      (client, _, __, signal) =>
        readResult(
          settle(
            client.POST("/api/v1/system/addresses/dashboard/check", { signal, body: { address } }),
          ),
        ),
      review,
    );
  }
  function move(checked: Plan) {
    confirm(
      "Move dashboard and restart?",
      checked.from +
        " → " +
        checked.to +
        "\n\nYou will lose access through this profile. Copy the new enrollment link after the restart is requested. Keep host access for rollback.",
      "Move and restart",
      true,
      async (client, current, _, signal) => {
        if (!permitted(current, undefined, "settings:manage"))
          throw new Error("You need settings:manage.");
        const body = { address };
        const latest = await readResult(
          settle(client.POST("/api/v1/system/addresses/dashboard/check", { signal, body })),
        );
        if (checked.from !== profile.origin || JSON.stringify(latest) !== JSON.stringify(checked))
          throw new Error("The move plan changed. Check the address again.");
        const result = await settle(
          client.PUT("/api/v1/system/addresses/dashboard", { signal, body }),
        );
        if (!result.ok) throw failure(result.failure, "move_dashboard");
        const moved = result.data.data;
        const link = invitation(moved.enrollment_url, address.kind === "localhost");
        if (moved.plan.to !== checked.to || link?.origin !== checked.to || link.create)
          throw new Error(
            "Check the new address on the host. A valid enrollment link was not returned.",
          );
        return moved;
      },
      finish,
    );
  }
  if (started !== undefined)
    return (
      <Issued
        title="New dashboard passkey"
        value={started.enrollment_url}
        close={() => {
          router.dismissTo("/profiles");
        }}
        detail={
          "Copy this link now and register a passkey at " +
          started.plan.to +
          ". An administrator must sign in there to finish the move."
        }
      />
    );
  if (plan !== undefined)
    return (
      <>
        <Section title="Review move">
          <Row title="From" detail={plan.from} />
          <Row title="To" detail={plan.to} />
          <Row title="Accounts needing new passkeys" detail={plan.accounts.join(", ")} />
        </Section>
        <Section
          title="After the restart"
          footer="Until an administrator signs in with a passkey at the new address, the host operator can roll back this move."
        >
          {plan.dependencies.map((item) => (
            <Row key={item} title={advice[item]} />
          ))}
          {address.kind === "localhost" && (
            <Row
              title="Server access only"
              detail="Open the enrollment link on the server. This iPhone can’t sign in to localhost."
            />
          )}
        </Section>
        <Section>
          <Button
            title="Move and restart"
            destructive
            disabled={pending}
            onPress={() => {
              move(plan);
            }}
          />
          <Button
            title="Change destination"
            disabled={pending}
            onPress={() => {
              review(undefined);
            }}
          />
        </Section>
      </>
    );
  return (
    <>
      <Section footer="Keep access to the host in case the new address doesn’t work.">
        <Row
          title="Move the sign-in address"
          detail="The daemon will restart. Every account needs a passkey at the new address."
        />
        <Menu
          label="Destination"
          choices={choices}
          value={mode}
          onChange={(choice) => {
            if (!pending) select(choice);
          }}
        />
        {mode === "Private hostname" && (
          <Input
            label="Private hostname"
            value={input}
            onChangeText={edit}
            keyboardType="url"
            editable={!pending}
          />
        )}
        {mode === "Localhost" && (
          <Row title="Server access only" detail="This iPhone won’t be able to sign in." />
        )}
      </Section>
      <Section footer="Checking the destination doesn’t save anything.">
        <Button
          title="Check destination"
          disabled={pending || (mode === "Private hostname" && hostname === "")}
          onPress={check}
        />
      </Section>
    </>
  );
}
