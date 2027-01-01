import * as WebBrowser from "expo-web-browser";
import { useState } from "react";
import { Alert, Keyboard } from "react-native";

import { refresh, type ViewProfile } from "./profileScreen.tsx";
import { Button, Field, Row, Section } from "./ui.tsx";

export function invitation(text: string, allowLocalhost = false) {
  try {
    const url = new URL(text.trim());
    const match = /^#(invite|enroll)=([a-zA-Z0-9_-]+)$/.exec(url.hash);
    if (
      (url.protocol !== "https:" &&
        !(allowLocalhost && url.protocol === "http:" && url.hostname === "localhost")) ||
      url.username !== "" ||
      url.password !== "" ||
      url.pathname !== "/dashboard/auth" ||
      url.search !== "" ||
      match?.[2] === undefined
    )
      return;
    return { origin: url.origin, url: url.href, create: match[1] === "invite" };
  } catch {
    return;
  }
}

export function Redeem({
  onReturn,
  close,
}: {
  onReturn: (origin: string) => void;
  close: () => void;
}) {
  const [text, setText] = useState("");
  const [pending, setPending] = useState(false);
  const link = invitation(text);

  async function open() {
    if (pending || link === undefined) return;
    Keyboard.dismiss();
    setPending(true);
    try {
      await WebBrowser.openBrowserAsync(link.url, { dismissButtonStyle: "done" });
      onReturn(link.origin);
      close();
    } catch {
      Alert.alert("Couldn’t open the dashboard", "Try opening the original link in Safari.");
    } finally {
      setPending(false);
    }
  }

  return (
    <Section
      title="Register a passkey"
      footer="Check the dashboard address before continuing. Save your passkey in the browser, then tap Done to sign in here."
    >
      <Field
        label="Private link"
        placeholder="Paste the private link"
        secureTextEntry
        autoCorrect={false}
        autoCapitalize="none"
        value={text}
        editable={!pending}
        onChangeText={setText}
      />
      {link === undefined ? (
        text !== "" && <Row title="Use the full HTTPS link from your administrator" />
      ) : (
        <Row
          title={link.create ? "Create an account" : "Add a passkey"}
          detail={link.origin}
          icon="globe"
        />
      )}
      <Button
        primary
        title="Continue in dashboard"
        disabled={pending || link === undefined}
        onPress={() => {
          void open();
        }}
      />
      <Button title="Cancel" disabled={pending} onPress={close} />
    </Section>
  );
}

export function AddPasskey({ profile }: { profile: ViewProfile }) {
  const [opening, setOpening] = useState(false);
  if (profile.origin === undefined)
    return (
      <Row title="Add passkey" icon="safari" detail="Sign in to a dashboard to save a passkey." />
    );
  const { origin, account } = profile;
  async function open() {
    if (opening) return;
    setOpening(true);
    try {
      await WebBrowser.openBrowserAsync(
        origin + "/dashboard/accounts/" + encodeURIComponent(account.id) + "?tab=access",
        { dismissButtonStyle: "done" },
      );
      await refresh(profile.id);
    } catch (error) {
      Alert.alert("Couldn’t open the dashboard", error instanceof Error ? error.message : origin);
    } finally {
      setOpening(false);
    }
  }
  return (
    <Row
      title="Add passkey"
      detail={"Use the dashboard as " + account.username + " on " + origin}
      icon="safari"
      busy={opening}
      hint="Opens the dashboard in a browser sheet"
      onPress={() => {
        void open();
      }}
    />
  );
}
