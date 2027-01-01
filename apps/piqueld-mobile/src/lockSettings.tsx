import { useEffect, useState } from "react";
import { Alert } from "react-native";

import { appLock } from "./appLock.ts";
import { Menu } from "./filters.tsx";
import { Section, Toggle } from "./ui.tsx";

const choices = ["Immediately", "1 minute", "5 minutes", "15 minutes"] as const;
const seconds = { Immediately: 0, "1 minute": 60, "5 minutes": 300, "15 minutes": 900 };

function showFailure() {
  Alert.alert("Couldn’t access app lock", "Check your device passcode in Settings and try again.");
}

export function LockSettings() {
  const [timeout, setSeconds] = useState<number | null>();
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    appLock.timeout().then(setSeconds).catch(showFailure);
  }, []);
  const enabled = timeout !== undefined && timeout !== null;
  function configure(value: number | null) {
    if (busy) return;
    setBusy(true);
    appLock
      .configure(value)
      .then((saved) => {
        if (saved) setSeconds(value);
      })
      .catch(showFailure)
      .finally(() => {
        setBusy(false);
      });
  }
  return (
    <Section footer="Use Face ID, Touch ID or your device passcode to open piqueld. This applies to every profile.">
      <Toggle
        title="App lock"
        value={enabled}
        disabled={timeout === undefined || busy}
        onChange={(on) => {
          configure(on ? 0 : null);
        }}
      />
      {enabled ? (
        <Menu
          label="Lock after"
          choices={choices}
          value={choices.find((choice) => seconds[choice] === timeout) ?? "Immediately"}
          onChange={(choice) => {
            configure(seconds[choice]);
          }}
        />
      ) : null}
    </Section>
  );
}
