/**
 * Adds a profile by signing in to a daemon's dashboard: the person enters its
 * address, checks the code the app shows against the dashboard's approval
 * page, and approves there with a passkey, in the system authentication
 * browser. Once the session reads the daemon, the profile's overview opens.
 * Leaving the screen cancels a sign-in in progress.
 */

import { Stack, router, useFocusEffect, useLocalSearchParams } from "expo-router";
import * as WebBrowser from "expo-web-browser";
import { useCallback, useState, useSyncExternalStore } from "react";
import { AppState, StyleSheet, Text, View } from "react-native";

import { Input } from "@/integration.tsx";
import { Redeem } from "@/passkeys.tsx";
import { profiles, useProfiles } from "@/profileScreen.tsx";
import { RETURN_URI, SignIn, type Ended } from "@/signIn.ts";
import { usePalette, type Tone } from "@/theme.ts";
import { clock } from "@/time.ts";
import { Button, Headline, Row, Screen, Section } from "@/ui.tsx";

/** How each way a sign-in ends reads. */
const endings: Record<Ended["kind"], { title: string; tone: Tone }> = {
  denied: { title: "Sign-in denied", tone: "bad" },
  expired: { title: "Request expired", tone: "warn" },
  cancelled: { title: "Sign-in cancelled", tone: "muted" },
  failed: { title: "Can't sign in", tone: "bad" },
};

/** What the headline says about a sign-in that ended, under its title. */
function endedDetail(ended: Ended): string {
  switch (ended.kind) {
    case "denied":
      return "Someone denied the request on the dashboard. Start again to sign in.";
    case "expired":
      return "The code is no longer valid. Start again for a new code.";
    case "cancelled":
      return "Start again when you’re ready.";
    case "failed":
      return ended.message;
  }
}

/** What `useSyncExternalStore` subscribes to before a sign-in starts. */
function noSubscription(): () => void {
  return () => undefined;
}

const actions = [
  "set_grants",
  "set_agent_grants",
  "create_invitation",
  "create_enrollment",
  "move_dashboard",
  "create_token",
  "create_agent",
] as const;

export default function AddProfile() {
  const { reauth, action } = useLocalSearchParams<{ reauth?: string; action?: string }>();
  const confirm = actions.find((item) => item === action);
  const expected = useProfiles()?.find((profile) => profile.id === reauth);
  const [redeeming, setRedeeming] = useState(false);
  const [address, setAddress] = useState("");
  const dashboard = expected?.origin ?? address;
  const [problem, setProblem] = useState<string | undefined>();
  const [signIn, setSignIn] = useState<SignIn | undefined>();
  const [browser, setBrowser] = useState<"closed" | "open" | "failed">("closed");
  const state = useSyncExternalStore(signIn?.subscribe ?? noSubscription, () => signIn?.state);

  useFocusEffect(
    useCallback(() => {
      if (signIn === undefined) return;
      const foreground = AppState.addEventListener("change", (next) => {
        if (next === "active") signIn.wake();
      });
      const finish = (): void => {
        const { state } = signIn;
        if (state.step !== "signed_in" && state.step !== "ended") return;
        WebBrowser.dismissAuthSession();
        if (state.step !== "signed_in") return;
        if (confirm !== undefined) {
          router.back();
          return;
        }
        router.dismissTo({
          pathname: "/profiles/[profile]",
          params: { profile: state.profile.id },
        });
      };
      const stop = signIn.subscribe(finish);
      finish();
      return () => {
        stop();
        foreground.remove();
        void signIn.cancel();
      };
    }, [signIn, confirm]),
  );

  const start = (): void => {
    const parsed = SignIn.origin(dashboard);
    if (!parsed.ok) {
      setProblem(parsed.problem);
      return;
    }
    setProblem(undefined);
    setBrowser("closed");
    setAddress(parsed.origin);
    if (confirm !== undefined && expected !== undefined) {
      setSignIn(SignIn.confirm({ profile: expected, profiles, action: confirm }));
      return;
    }
    setSignIn(SignIn.begin(parsed.origin, (login) => profiles.add(login, expected)));
  };

  const approve = (attempt: SignIn, link: string): void => {
    setBrowser("open");
    void WebBrowser.openAuthSessionAsync(link, RETURN_URI).then(
      () => {
        if (SignIn.current === attempt) setBrowser("closed");
        attempt.wake();
      },
      () => {
        if (SignIn.current === attempt) setBrowser("failed");
      },
    );
  };

  const cancel = (
    <Button
      title="Cancel"
      destructive
      onPress={() => {
        void signIn?.cancel();
      }}
    />
  );
  if (action !== undefined && (confirm === undefined || expected?.signedIn !== true))
    return (
      <Screen>
        <Section>
          <Row title="Go back and try again" detail="This request can’t be confirmed here." />
        </Section>
      </Screen>
    );
  const step = state?.step;
  if (signIn !== undefined && state?.step === "waiting") {
    return (
      <Screen>
        <Headline title="Approve on your dashboard" detail={signIn.origin} tone="pending" />
        <Code code={state.userCode} />
        <Section>
          <Button
            primary
            title={browser === "open" ? "Dashboard open" : "Open dashboard"}
            hint="Opens the approval page, where you sign in with your passkey"
            disabled={browser === "open"}
            onPress={() => {
              approve(signIn, state.link);
            }}
          />
        </Section>
        <Section
          footer={
            confirm === undefined
              ? "Approving signs this app in as you, with all your access. Approve only the request with this code."
              : "You return to what you were doing, and save it again."
          }
        >
          {browser === "failed" ? (
            <Row title="Couldn’t open the dashboard" value="Failed" tone="bad" />
          ) : null}
          {state.unreachable ? (
            <Row title="Can’t reach the server" value="Retrying" tone="warn" busy />
          ) : (
            <Row title="Waiting for approval" busy />
          )}
          <Row title="Code expires" value={clock(state.expiresAt)} />
          {state.requester === undefined ? null : (
            <Row title="Asked from" detail={state.requester} />
          )}
        </Section>
        <Section>{cancel}</Section>
      </Screen>
    );
  }

  if (
    signIn !== undefined &&
    (step === "checking" || step === "verifying" || step === "signed_in")
  ) {
    return (
      <Screen>
        <Headline
          title={step === "checking" ? "Reaching the server" : "Signing in"}
          detail={signIn.origin}
          tone="pending"
        />
        <Section>
          <Row
            title={step === "checking" ? "Asking for a code" : "Reading your applications"}
            busy
          />
        </Section>
        <Section>{cancel}</Section>
      </Screen>
    );
  }

  const ended = state?.step === "ended" ? state.ended : undefined;
  if (redeeming && expected === undefined)
    return (
      <Screen key="registration">
        <Redeem
          close={() => {
            setRedeeming(false);
          }}
          onReturn={(origin) => {
            setAddress(origin);
            setProblem(undefined);
          }}
        />
      </Screen>
    );
  return (
    <Screen>
      {expected === undefined ? null : (
        <Stack.Screen
          options={{ title: confirm === undefined ? "Sign in again" : "Confirm it’s you" }}
        />
      )}
      {ended === undefined ? null : (
        <Headline
          title={endings[ended.kind].title}
          detail={endedDetail(ended)}
          tone={endings[ended.kind].tone}
        />
      )}
      {expected !== undefined ? (
        <Section
          footer={
            confirm === undefined
              ? "Approve on the dashboard with this account."
              : "This change needs your passkey first."
          }
        >
          <Row title={expected.account.username} detail={expected.origin} />
        </Section>
      ) : (
        <Section
          footer={
            problem ??
            "The address you open in your browser, starting with https. If it’s private, connect to Tailscale first."
          }
        >
          <Input
            label="Dashboard address"
            value={address}
            onChangeText={(text) => {
              setAddress(text);
              setProblem(undefined);
            }}
            onSubmitEditing={start}
            placeholder="https://piqueld.example:8443"
            clearButtonMode="while-editing"
            autoFocus={ended === undefined}
            keyboardType="url"
            textContentType="URL"
            returnKeyType="go"
          />
        </Section>
      )}
      <Section>
        <Button
          primary
          title={ended === undefined ? "Continue" : "Start again"}
          hint="Checks the address and asks the daemon for a sign-in code"
          disabled={dashboard.trim() === ""}
          onPress={start}
        />
      </Section>
      {expected === undefined ? (
        <Section>
          <Row
            title="I have an invitation or passkey link"
            icon="key"
            onPress={() => {
              setRedeeming(true);
            }}
          />
        </Section>
      ) : null}
    </Screen>
  );
}

/** The most the system text size can multiply the code's size by. */
const CODE_MAX_SCALE = 1.4;
const codeHint = "Check that the dashboard shows this code before you approve.";

/**
 * The request's user code, large enough to compare at a glance with the
 * code on the dashboard's approval page. A screen reader spells it out.
 */
function Code({ code }: { code: string }) {
  const palette = usePalette();
  return (
    <View
      accessible
      accessibilityLabel={`Code ${code.split("").join(" ")}. ${codeHint}`}
      style={[styles.code, { backgroundColor: palette.surface }]}
    >
      <Text
        selectable
        adjustsFontSizeToFit
        numberOfLines={1}
        maxFontSizeMultiplier={CODE_MAX_SCALE}
        style={[styles.codeText, { color: palette.ink }]}
      >
        {code}
      </Text>
      <Text style={[styles.codeHint, { color: palette.muted }]}>{codeHint}</Text>
    </View>
  );
}

const styles = StyleSheet.create({
  code: {
    alignItems: "center",
    borderRadius: 24,
    borderCurve: "continuous",
    paddingVertical: 24,
    paddingHorizontal: 16,
    gap: 8,
  },
  codeText: {
    fontSize: 40,
    fontWeight: "600",
    letterSpacing: 4,
    fontVariant: ["tabular-nums"],
  },
  codeHint: {
    fontSize: 15,
    textAlign: "center",
  },
});
