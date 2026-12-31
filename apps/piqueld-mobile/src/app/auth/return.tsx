/**
 * The route of `piqueld-mobile://auth/return`, which the dashboard opens
 * after a device sign-in is approved or denied. Anyone can open it, so it
 * only wakes the sign-in in progress to poll its own daemon: it ignores its
 * parameters and closes at once, back to the screen the person left, or to
 * the profiles when the app wasn't open.
 */

import { router } from "expo-router";
import { useEffect } from "react";

import { SignIn } from "../../signIn.ts";

export default function AuthReturn() {
  useEffect(() => {
    SignIn.current?.wake();
    if (router.canGoBack()) router.back();
    else router.replace("/");
  }, []);
  return null;
}
