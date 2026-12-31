/**
 * The route of `piqueld-mobile://auth/return`, which the system browser opens
 * after a device sign-in is approved or denied. It ignores its parameters and
 * closes at once, back to the screen the person left, or to the profiles when
 * the app wasn't open.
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
