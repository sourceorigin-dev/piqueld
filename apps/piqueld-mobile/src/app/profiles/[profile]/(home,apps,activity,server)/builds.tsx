import { Builds } from "@/builds.tsx";
import { ScopedScreen } from "@/scoped.tsx";

export default function Screen() {
  return <ScopedScreen bare>{(scope) => <Builds {...scope} />}</ScopedScreen>;
}
