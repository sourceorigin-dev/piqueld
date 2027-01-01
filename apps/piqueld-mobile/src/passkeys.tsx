import * as WebBrowser from "expo-web-browser";
import { useState } from "react";
import { Alert, Keyboard } from "react-native";

import { refresh, type ViewProfile } from "./profileScreen.tsx";
import { reportFailure, Input, Button, Row, Section } from "./ui.tsx";

/** The dashboard and purpose of a private link, or nothing when it isn’t one. */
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

/** The form that opens an invitation in the dashboard, where its passkey belongs. */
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
    <>
      <Section
        title="Create your passkey"
        footer={
          link === undefined && text !== ""
            ? "Paste the whole link, starting with https."
            : "The dashboard opens to save your passkey. Tap Done there to sign in here."
        }
      >
        <Input
          label="Private link"
          placeholder="Paste the link you were sent"
          secureTextEntry
          value={text}
          editable={!pending}
          onChangeText={setText}
        />
        {link === undefined ? null : (
          <Row
            title={link.create ? "Create an account" : "Add a passkey"}
            detail={link.origin}
            icon="globe"
          />
        )}
      </Section>
      <Section>
        <Button
          primary
          title="Continue in dashboard"
          disabled={pending || link === undefined}
          onPress={() => {
            open().catch(reportFailure);
          }}
        />
      </Section>
      <Section>
        <Button title="Back" disabled={pending} onPress={close} />
      </Section>
    </>
  );
}

/** A row that opens the dashboard to save another passkey for the signed-in account. */
export function AddPasskey({ profile }: { profile: ViewProfile }) {
  const [opening, setOpening] = useState(false);
  if (profile.origin === undefined)
    return (
      <Row title="Add a passkey" icon="safari" detail="Opens the dashboard of a real server" />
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
      title="Add a passkey"
      detail="Opens the dashboard"
      icon="safari"
      busy={opening}
      hint="Opens the dashboard in a browser sheet"
      onPress={() => {
        open().catch(reportFailure);
      }}
    />
  );
}
