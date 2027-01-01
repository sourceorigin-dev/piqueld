import { requireNativeModule } from "expo";
import Constants from "expo-constants";
import { useState } from "react";
import { Alert, Keyboard } from "react-native";

import { profiles, refresh, type ViewProfile } from "./profileScreen.tsx";
import { Button, Field, Row, Section } from "./ui.tsx";

interface Result {
  username: string;
  warning?: string;
}

interface Passkeys {
  register(
    input: { origin: string; name: string } & (
      | { user: string; token: string }
      | { invitation: string; username: string; displayName: string }
    ),
  ): Promise<Result | null>;
}

function linked(origin: string) {
  return (
    Constants.expoConfig?.ios?.associatedDomains?.includes(
      "webcredentials:" + new URL(origin).hostname,
    ) === true
  );
}

function useRegistration() {
  const [pending, setPending] = useState(false);
  async function register(send: (module: Passkeys) => Promise<Result | null>, done: () => void) {
    if (pending) return;
    setPending(true);
    try {
      const result = await send(requireNativeModule<Passkeys>("PiqueldPasskeys"));
      if (result !== null) {
        done();
        Alert.alert(
          "Passkey added for " + result.username,
          result.warning ?? "Use this passkey next time you sign in.",
        );
      }
    } catch (error) {
      Alert.alert("Couldn’t add passkey", error instanceof Error ? error.message : String(error));
    } finally {
      setPending(false);
    }
  }
  return { pending, register };
}

export function AddPasskey({ profile }: { profile: ViewProfile }) {
  const { pending, register } = useRegistration();
  if (profile.origin !== undefined && !linked(profile.origin))
    return (
      <Row
        title="Add a passkey in the dashboard"
        detail="This build isn’t associated with this domain. Open Passkeys and tokens below."
        icon="key"
      />
    );
  return (
    <Button
      title={pending ? "Registering…" : "Add passkey"}
      disabled={pending}
      onPress={() => {
        if (profile.origin === undefined) {
          Alert.alert(
            "Add passkey",
            "The sample doesn’t create passkeys. A linked dashboard and a recent sign-in are required.",
          );
          return;
        }
        const origin = profile.origin;
        Alert.prompt(
          "Name this passkey",
          profile.account.username + " on " + origin,
          [
            { text: "Cancel", style: "cancel" },
            {
              text: "Continue",
              onPress: (value) => {
                const name = value?.trim() ?? "";
                if (name === "") return;
                void register(
                  (module) =>
                    profiles.change(profile, new AbortController().signal, (_, __, token) =>
                      module.register({ name, origin, user: profile.account.id, token }),
                    ),
                  () => {
                    void refresh(profile.id);
                  },
                );
              },
            },
          ],
          "plain-text",
          "iPhone",
        );
      }}
    />
  );
}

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
    return { origin: url.origin, secret: match[2], create: match[1] === "invite" };
  } catch {
    return;
  }
}

export function Redeem({
  onSuccess,
  close,
}: {
  onSuccess: (origin: string) => void;
  close: () => void;
}) {
  const [text, setText] = useState("");
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [name, setName] = useState("iPhone");
  const { pending, register } = useRegistration();
  const link = invitation(text);
  const canRegister = link !== undefined && linked(link.origin);
  return (
    <Section
      title="Register a passkey"
      footer="Only use links you trust. After registration, continue to sign in with your new passkey."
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
        <>
          <Row
            title={link.create ? "Create an account" : "Add a passkey"}
            detail={link.origin}
            icon="globe"
          />
          {canRegister ? (
            <>
              {link.create && (
                <>
                  <Field
                    label="Username"
                    autoCorrect={false}
                    autoCapitalize="none"
                    placeholder="Username"
                    value={username}
                    onChangeText={setUsername}
                  />
                  <Field
                    label="Display name"
                    placeholder="Display name (optional)"
                    value={displayName}
                    onChangeText={setDisplayName}
                  />
                </>
              )}
              <Field
                label="Passkey name"
                placeholder="Passkey name"
                value={name}
                onChangeText={setName}
              />
              <Button
                primary
                title={pending ? "Registering…" : "Create passkey"}
                disabled={
                  pending ||
                  name.trim() === "" ||
                  (link.create && !/^[a-zA-Z0-9_.-]{1,64}$/.test(username))
                }
                onPress={() => {
                  Keyboard.dismiss();
                  void register(
                    (module) =>
                      module.register({
                        origin: link.origin,
                        invitation: link.secret,
                        username,
                        displayName: displayName.trim(),
                        name: name.trim(),
                      }),
                    () => {
                      close();
                      onSuccess(link.origin);
                    },
                  );
                }}
              />
            </>
          ) : (
            <Row
              title="Open the original link in Safari"
              detail="This build isn’t associated with the dashboard domain. After saving your passkey, sign in here."
            />
          )}
        </>
      )}
      <Button title="Cancel" disabled={pending} onPress={close} />
    </Section>
  );
}
