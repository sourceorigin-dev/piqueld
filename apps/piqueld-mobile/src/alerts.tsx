/** This iPhone's alerts for the open profile: the switch, a test, and what keeps them from arriving. */
import { useMutation } from "@tanstack/react-query";
import { router } from "expo-router";
import { useEffect } from "react";
import { Alert, Linking } from "react-native";

import { NotAllowed, Superseded, type AlertChange, type Alerts } from "./alerts.ts";
import { Shown } from "./browse.tsx";
import { phone } from "./phone.ts";
import {
  changeProfile,
  profiles,
  useLive,
  useOpenProfile,
  useProfileVisible,
  type ViewProfile,
} from "./profileScreen.tsx";
import type { Profile } from "./profiles.ts";
import { toast } from "./toast.tsx";
import { Button, reportFailure, Row, Section, Toggle } from "./ui.tsx";

const label = "Alerts on this iPhone";

const openSettings = {
  text: "Open Settings",
  onPress: () => {
    Linking.openSettings().catch(reportFailure);
  },
};

function useAlerts(profile: Profile) {
  return useLive<Alerts>(profile, (login) => profiles.alerts(login, phone));
}

/** Show the alerts of `profile`. */
export function openAlerts(profile: string): void {
  router.push({ pathname: "/profiles/[profile]/alerts", params: { profile } });
}

/** Why the alerts turned on for the open profile may not arrive, if they may not. */
export function AlertsProblem() {
  const { login } = useOpenProfile();
  return login?.alertKey === undefined ? null : <Problem profile={login} />;
}

function Problem({ profile }: { profile: Profile }) {
  const { data } = useAlerts(profile);
  if (data === undefined) return null;
  const stopped = data.stopped !== undefined;
  if (!stopped && data.allowed && data.problem === undefined) return null;
  return (
    <Section>
      <Row
        title={label}
        icon="bell.slash"
        value={stopped ? "Stopped" : data.allowed ? "May not arrive" : "Blocked"}
        tone="warn"
        hint="Shows this profile’s alerts"
        onPress={() => {
          openAlerts(profile.id);
        }}
      />
    </Section>
  );
}

/** Turn this iPhone’s alerts for `profile` on or off, or test them. */
export function AlertSettings({ profile }: { profile: ViewProfile }) {
  if (profile.origin === undefined)
    return (
      <Section footer="The sample installation sends no alerts.">
        <Row title={label} icon="bell" value="Off" />
      </Section>
    );
  return <Live profile={profile} />;
}

function Live({ profile }: { profile: Profile }) {
  const { data, error, isFetching, refetch } = useAlerts(profile);
  const visible = useProfileVisible();
  const stopped = data?.stopped;
  useEffect(() => {
    if (stopped === undefined || !visible) return undefined;
    return () => {
      changeProfile(() => {
        profiles.acknowledgeStopped(stopped);
      });
    };
  }, [stopped, visible]);
  /** Names the profile once another one is open. */
  const about = () =>
    profiles.list()?.[0]?.id === profile.id
      ? ""
      : ` for ${profile.account.username} on ${profile.name}`;
  const change = useMutation(
    {
      mutationFn: (action: AlertChange) => profiles.changeAlerts(profile, phone, action),
      onSuccess: ({ key, unconfirmed }, action) => {
        if (action !== "test")
          toast((action === "allow" ? "Alerts turned on" : "Alerts turned off") + about());
        else if (key === undefined && unconfirmed !== true)
          Alert.alert(
            "Alerts were turned off" + about(),
            "Apple no longer knows this iPhone’s token. Turn alerts on again.",
          );
        else toast("Test alert sent" + about());
      },
      onError: (error, action) => {
        if (error instanceof Superseded) return;
        const title = {
          allow: "Couldn’t turn on alerts",
          stop: "Couldn’t turn off alerts",
          test: "Couldn’t send a test alert",
        }[action];
        Alert.alert(
          title + about(),
          error.message,
          error instanceof NotAllowed
            ? [{ text: "Not now", style: "cancel" }, openSettings]
            : undefined,
        );
      },
    },
    profiles.queries,
  );
  const button = (title: string, action: AlertChange) => (
    <Button
      title={title}
      destructive={action === "stop"}
      disabled={change.isPending || (action === "test" && isFetching)}
      onPress={() => {
        change.mutate(action);
      }}
    />
  );
  return (
    <Shown
      reply={{
        data,
        error,
        reading: isFetching,
        retry: () => {
          refetch().catch(reportFailure);
        },
      }}
      label="alerts"
    >
      {({ available, key, unconfirmed, allowed, problem }) => {
        if (!available)
          return (
            <Section
              footer={`${stopped !== undefined ? "Alerts to this iPhone stopped. " : ""}An administrator can turn on Register with the push relay in the daemon settings. If it isn’t there, piqueld needs an update first.`}
            >
              <Row title={label} icon="bell" value="Unavailable" />
            </Section>
          );
        if (unconfirmed === true && !change.isPending)
          return (
            <Section footer="piqueld may already alert this iPhone, but this app hasn’t got its answer. Turn on alerts to finish, or turn them off.">
              {button("Turn on alerts", "allow")}
              {button("Turn off alerts", "stop")}
            </Section>
          );
        const on = key !== undefined;
        return (
          <>
            <Section
              footer={
                stopped !== undefined
                  ? "Alerts to this iPhone stopped. Turn them on again to get them."
                  : on && problem !== undefined
                    ? `Alerts may not arrive. ${problem}`
                    : "This iPhone gets a notification when a build, a deployment, a service or piqueld itself fails, and when it recovers. Apple and the push relay learn which iPhone to alert and what kind of alert it is, never which installation or application."
              }
            >
              <Toggle
                title={label}
                value={
                  change.isPending && change.variables !== "test"
                    ? change.variables === "allow"
                    : on
                }
                disabled={change.isPending}
                onChange={(next) => {
                  change.mutate(next ? "allow" : "stop");
                }}
              />
              {on && !allowed ? (
                <>
                  <Row
                    title="Blocked"
                    icon="bell.slash"
                    detail="iOS doesn’t let piqueld show notifications."
                  />
                  <Button title={openSettings.text} onPress={openSettings.onPress} />
                </>
              ) : null}
            </Section>
            {on && allowed ? <Section>{button("Send a test alert", "test")}</Section> : null}
          </>
        );
      }}
    </Shown>
  );
}
