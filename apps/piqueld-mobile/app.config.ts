import type { ConfigContext, ExpoConfig } from "expo/config";

declare const process: { env: { PIQUELD_PUSH?: string } };

/**
 * `app.json` with notifications. Only `PIQUELD_PUSH=1` asks for Apple's push entitlement, which a
 * Personal Team can't sign, so other builds can't turn alerts on.
 */
export default ({ config }: ConfigContext): Partial<ExpoConfig> => ({
  ...config,
  plugins: [
    ...(config.plugins ?? []),
    ["expo-notifications", { enableRemoteNotifications: process.env.PIQUELD_PUSH === "1" }],
  ],
});
