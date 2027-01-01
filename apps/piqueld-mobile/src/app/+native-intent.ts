import { RETURN_URI, SignIn } from "../signIn.ts";

/** Wake the current attempt without putting the return URL or its parameters in navigation. */
export function redirectSystemPath({
  path,
  initial,
}: {
  path: string;
  initial: boolean;
}): string | null | Promise<string> {
  if (path.split(/[?#]/, 1)[0] !== RETURN_URI) {
    if (initial) return path;
    return import("../appLock.ts").then(async ({ appLock }) => {
      await appLock.whenUnlocked();
      return path;
    });
  }
  SignIn.current?.wake();
  return initial ? "/" : null;
}
