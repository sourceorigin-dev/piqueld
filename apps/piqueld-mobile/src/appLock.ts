import { focusManager } from "@tanstack/react-query";
import { requireNativeModule } from "expo";
import { useSyncExternalStore } from "react";
import { AppState } from "react-native";

export const appLock = requireNativeModule<{
  whenUnlocked(): Promise<void>;
  timeout(): Promise<number | null>;
  configure(seconds: number | null): Promise<boolean>;
}>("PiqueldLock");

/** Resume polling and streams only after the native privacy screen is gone. */
focusManager.setEventListener((setFocused) => {
  function update() {
    setFocused(false);
    if (AppState.currentState === "active") {
      appLock
        .whenUnlocked()
        .then(() => {
          if (AppState.currentState === "active") setFocused(true);
        })
        .catch(() => {
          setFocused(false);
        });
    }
  }
  update();
  const subscription = AppState.addEventListener("change", update);
  return () => {
    subscription.remove();
  };
});

function subscribe(listener: () => void) {
  return focusManager.subscribe(listener);
}

/** Whether the app is in the foreground and accepting navigation. */
export function useUnlocked() {
  return useSyncExternalStore(subscribe, () => focusManager.isFocused());
}
