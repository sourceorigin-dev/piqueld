/**
 * `piqueld-mobile://auth/return`, where the system browser sends the app back
 * after a device approval. Reaching it only wakes the app: it proves nothing
 * and carries no credentials, so it reads none of its parameters. It closes
 * at once, back to the screen the person left, or to the profiles when the
 * app wasn't open. Sign-in checks the approval with the daemon itself.
 */

import { router } from "expo-router";
import { useEffect } from "react";

export default function AuthReturn() {
  useEffect(() => {
    if (router.canGoBack()) router.back();
    else router.replace("/");
  }, []);
  return null;
}
