import {
  ApplicationReleaseType,
  getIosApplicationReleaseTypeAsync,
  getIosPushNotificationServiceEnvironmentAsync,
} from "expo-application";
import {
  getDevicePushTokenAsync,
  getPermissionsAsync,
  requestPermissionsAsync,
  setNotificationHandler,
} from "expo-notifications";

import type { Phone } from "./alerts.ts";

/** Alerts also show while the app is open. */
setNotificationHandler({
  handleNotification: () =>
    Promise.resolve({
      shouldShowBanner: true,
      shouldShowList: true,
      shouldPlaySound: true,
      shouldSetBadge: false,
    }),
});

/** The token Apple gives this app, or an error when Apple doesn't answer. */
function appleToken() {
  return new Promise<Awaited<ReturnType<typeof getDevicePushTokenAsync>>>((resolve, reject) => {
    const timer = setTimeout(() => {
      reject(new Error("Apple didn’t answer. Check this iPhone’s connection and try again."));
    }, 15_000);
    void getDevicePushTokenAsync()
      .then(resolve, reject)
      .finally(() => {
        clearTimeout(timer);
      });
  });
}

/** Whether Apple's sandbox knows this build's tokens, as for development and simulator builds. */
async function sandboxed(): Promise<boolean> {
  const [environment, release] = await Promise.all([
    getIosPushNotificationServiceEnvironmentAsync(),
    getIosApplicationReleaseTypeAsync(),
  ]);
  return environment === "development" || release === ApplicationReleaseType.SIMULATOR;
}

export const phone: Phone = {
  allowed: async (ask) => (await (ask ? requestPermissionsAsync() : getPermissionsAsync())).granted,
  device: async () => {
    const [token, sandbox] = await Promise.all([appleToken(), sandboxed()]);
    if (typeof token.data !== "string") throw new Error("Apple gave this iPhone no push token.");
    return {
      token: token.data,
      platform: sandbox ? "apns_sandbox" : "apns",
    };
  },
};
