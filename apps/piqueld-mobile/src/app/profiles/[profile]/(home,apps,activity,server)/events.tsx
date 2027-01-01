import { Events } from "@/events.tsx";
import { ScopedScreen } from "@/scoped.tsx";

export default function Screen() {
  return <ScopedScreen bare>{(scope) => <Events {...scope} />}</ScopedScreen>;
}
