import { useState } from "react";

import { Unavailable } from "@/browse.tsx";
import { useChange } from "@/change.ts";
import { List, usePages } from "@/list.tsx";
import { ProfileScreen, type ViewProfile } from "@/profileScreen.tsx";
import { deliveryStatus } from "@/status.ts";
import { dateTime, day } from "@/time.ts";
import { Button, Empty, Row, plural } from "@/ui.tsx";
import { categories, changeWebhook, deliveries, webhookAccess, type Delivery } from "@/webhooks.ts";

const failed = Date.now() - 300000;
const examples: Delivery[] = [
  {
    id: "sample-failure",
    destination: "on-call",
    category: "deployment_failures",
    subject: { application: "search", environment: "production", branch: null, preview: false },
    state: "failed",
    last_error: "Receiver returned HTTP 410 Gone",
    attempts: 1,
    updated_at_ms: failed,
    created_at_ms: failed,
    next_attempt_ms: failed,
    event_id: 43,
  },
  {
    id: "sample-success",
    destination: "releases",
    category: "deployment_succeeded",
    subject: { application: "billing", environment: "staging", branch: null, preview: false },
    state: "delivered",
    attempts: 2,
    updated_at_ms: failed - 600000,
    created_at_ms: failed - 630000,
    next_attempt_ms: failed - 600000,
    event_id: 42,
  },
];

export default function History() {
  return <ProfileScreen bare content={Content} />;
}

function Content({ profile }: { profile: ViewProfile }) {
  const access = webhookAccess(profile, profile.origin === undefined);
  return access.history ? <Deliveries profile={profile} retry={access.retry} /> : <Unavailable />;
}

function Deliveries({ profile, retry }: { profile: ViewProfile; retry: boolean }) {
  const pages = usePages<Delivery>({
    profile,
    resource: "deliveries",
    load: deliveries,
    sample: () => examples,
  });
  const { confirm, pending } = useChange(profile);
  const [expanded, expand] = useState<string>();
  return (
    <List
      pages={pages}
      label="deliveries"
      rowKey={(item) => item.id}
      group={(item) => day(item.created_at_ms)}
      empty={
        <Empty
          title="No deliveries"
          detail="Tests don’t appear in delivery history."
          icon="paperplane"
        />
      }
      row={(delivery) => {
        const { id, destination, category, subject, state } = delivery;
        const open = expanded === id;
        const status = deliveryStatus[state];
        const target =
          subject?.application === undefined || subject.application === null
            ? "Daemon"
            : [
                subject.application,
                subject.environment,
                subject.preview && "Preview",
                subject.branch,
              ]
                .filter(Boolean)
                .join(" / ");
        return (
          <>
            <Row
              title={destination}
              detail={[
                `${categories[category]} · ${target}`,
                open && plural(delivery.attempts, "attempt"),
                open && `Updated ${dateTime(delivery.updated_at_ms)}`,
                open && state === "pending" && `Next attempt ${dateTime(delivery.next_attempt_ms)}`,
                open && delivery.last_error,
              ]
                .filter(Boolean)
                .join("\n")}
              value={status.label}
              tone={status.tone}
              expanded={open}
              onPress={() => {
                expand(open ? undefined : id);
              }}
            />
            {open && retry && state === "failed" ? (
              <Button
                title="Retry delivery"
                disabled={pending}
                onPress={() => {
                  confirm(
                    `Retry delivery to ${destination}?`,
                    `${categories[category]} · ${target}\n\nThe receiver may already have the message. Retrying with the current settings could send a duplicate.`,
                    "Retry",
                    false,
                    (client, current, _, signal) =>
                      changeWebhook(client, current, { type: "retry", delivery }, signal),
                    "Retry scheduled",
                  );
                }}
              />
            ) : null}
          </>
        );
      }}
    />
  );
}
