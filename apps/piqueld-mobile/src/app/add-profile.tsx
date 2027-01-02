/**
 * Adds a profile by signing in to a daemon's dashboard. The person enters its
 * address, and the dashboard opens in the system authentication browser to
 * sign in and approve the app. That browser session is private, so iOS
 * doesn't ask first, and it keeps no dashboard login. Once the session reads the daemon, the
 * profile's overview opens. To sign in again or confirm a change, the
 * dashboard opens straight away. Closing it, or leaving the screen, cancels.
 */

import { Stack, router, useFocusEffect, useLocalSearchParams } from "expo-router";
import * as WebBrowser from "expo-web-browser";
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { AccessibilityInfo, AppState, type TextInputInstance } from "react-native";

import { Redeem } from "@/passkeys.tsx";
import { profiles, useProfiles } from "@/profileScreen.tsx";
import { RETURN_URI, SignIn, type Ended, type SignInState } from "@/signIn.ts";
import type { Tone } from "@/theme.ts";
import { reportFailure, Input, Button, Headline, Row, Screen, Section } from "@/ui.tsx";

/** What the headline says about a sign-in that ended, unless the person cancelled it. */
function ending(ended: Ended): { title: string; detail: string; tone: Tone } | undefined {
  switch (ended.kind) {
    case "denied":
      return {
        title: "Sign-in denied",
        detail: "The request was denied on the dashboard.",
        tone: "bad",
      };
    case "expired":
      return {
        title: "Sign-in timed out",
        detail: "Nobody approved it on the dashboard in time.",
        tone: "warn",
      };
    case "failed":
      return { title: "Can’t sign in", detail: ended.message, tone: "bad" };
    case "cancelled":
      return undefined;
  }
}

/** What the button says while a sign-in is under way. */
const progress: Record<Exclude<SignInState["step"], "ended">, string> = {
  checking: "Connecting…",
  waiting: "Waiting for the dashboard…",
  verifying: "Signing in…",
  signed_in: "Signing in…",
};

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
  const addressField = useRef<TextInputInstance>(null);
  const dashboard = expected?.origin ?? address;
  const [problem, setProblem] = useState<string | undefined>();
  const [signIn, setSignIn] = useState<SignIn | undefined>();
  const [returned, setReturned] = useState(false);
  const state = useSyncExternalStore(signIn?.subscribe ?? noSubscription, () => signIn?.state);

  useFocusEffect(
    useCallback(() => {
      if (signIn === undefined) return;
      let opened = false;
      const foreground = AppState.addEventListener("change", (next) => {
        if (next === "active") signIn.wake();
      });
      const open = async (link: string): Promise<void> => {
        opened = true;
        try {
          const { type } = await WebBrowser.openAuthSessionAsync(link, RETURN_URI, {
            preferEphemeralSession: true,
          });
          if (type !== "success") {
            await signIn.cancel();
            return;
          }
          setReturned(true);
          signIn.wake();
        } catch {
          opened = false;
          setProblem("The dashboard didn’t open. Try again.");
          await signIn.cancel();
        }
      };
      const follow = (): void => {
        const { state } = signIn;
        if (state.step === "waiting" && !opened) open(state.link).catch(reportFailure);
        if (state.step !== "signed_in" && state.step !== "ended") return;
        WebBrowser.dismissAuthSession();
        if (
          confirm !== undefined &&
          (state.step === "signed_in" || (state.ended.kind === "cancelled" && opened))
        ) {
          router.back();
          return;
        }
        if (state.step !== "signed_in") return;
        router.dismissTo({
          pathname: "/profiles/[profile]",
          params: { profile: state.profile.id },
        });
      };
      const stop = signIn.subscribe(follow);
      follow();
      return () => {
        stop();
        foreground.remove();
        signIn.cancel().catch(reportFailure);
      };
    }, [signIn, confirm]),
  );

  const start = (input = dashboard): void => {
    const parsed = SignIn.origin(input);
    if (!parsed.ok) {
      setProblem(parsed.problem);
      addressField.current?.focus();
      AccessibilityInfo.announceForAccessibilityWithOptions(parsed.problem, { queue: true });
      return;
    }
    setProblem(undefined);
    setReturned(false);
    setAddress(parsed.origin);
    setSignIn(
      confirm !== undefined && expected !== undefined
        ? SignIn.confirm({ profile: expected, profiles, action: confirm })
        : SignIn.begin(parsed.origin, (login) => profiles.add(login, expected)),
    );
  };
  const invalid = action !== undefined && (confirm === undefined || expected?.signedIn !== true);
  const started = useRef(false);
  useEffect(() => {
    if (started.current || invalid || expected === undefined) return;
    started.current = true;
    start();
  });

  if (invalid)
    return (
      <Screen>
        <Section>
          <Row title="Go back and try again" detail="This request can’t be confirmed here." />
        </Section>
      </Screen>
    );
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
  const busy = state !== undefined && state.step !== "ended";
  const ended = state?.step === "ended" ? ending(state.ended) : undefined;
  const note =
    problem ??
    (state?.step === "waiting" && state.unreachable
      ? "Can’t reach the server. Trying again until you cancel."
      : undefined);
  return (
    <Screen>
      {expected === undefined ? null : (
        <Stack.Screen
          options={{ title: confirm === undefined ? "Sign in again" : "Confirm it’s you" }}
        />
      )}
      {ended === undefined ? null : <Headline {...ended} />}
      {expected !== undefined ? (
        <Section
          footer={
            note ??
            (confirm === undefined
              ? "Your dashboard opens to sign in with this account."
              : "Your dashboard opens to confirm this change with your passkey. Then you come back here and save it again.")
          }
        >
          <Row title={expected.account.username} detail={expected.origin} />
        </Section>
      ) : (
        <Section
          footer={
            note ??
            "The address you open in your browser, starting with https. If it’s private, connect to Tailscale first."
          }
        >
          <Input
            ref={addressField}
            label="Dashboard address"
            autoFocus={address !== ""}
            submitBehavior="submit"
            value={address}
            editable={!busy}
            onChangeText={(text) => {
              setAddress(text);
              setProblem(undefined);
            }}
            onSubmitEditing={({ nativeEvent }) => {
              start(nativeEvent.text);
            }}
            placeholder="https://piqueld.example:8443"
            clearButtonMode="while-editing"
            keyboardType="url"
            textContentType="URL"
            returnKeyType="go"
          />
        </Section>
      )}
      <Section>
        <Button
          primary
          title={
            busy
              ? progress[returned ? "verifying" : state.step]
              : ended !== undefined
                ? "Try again"
                : confirm === undefined
                  ? "Sign in"
                  : "Confirm"
          }
          hint="Opens your dashboard, where you sign in and approve this app"
          disabled={busy || dashboard.trim() === ""}
          onPress={() => {
            start();
          }}
        />
      </Section>
      {busy ? (
        <Section>
          <Button
            title="Cancel"
            destructive
            onPress={() => {
              signIn?.cancel().catch(reportFailure);
            }}
          />
        </Section>
      ) : expected === undefined ? (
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
