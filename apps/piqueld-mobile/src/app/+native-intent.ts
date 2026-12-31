import { RETURN_URI, SignIn } from "../signIn.ts";

/** Wake the current attempt without putting the return URL or its parameters in navigation. */
export function redirectSystemPath({
  path,
  initial,
}: {
  path: string;
  initial: boolean;
}): string | null {
  if (path.split(/[?#]/, 1)[0] !== RETURN_URI) return path;
  SignIn.current?.wake();
  return initial ? "/" : null;
}
