import { Analytics } from "@/analytics.tsx";
import { ScopedScreen } from "@/scoped.tsx";

export default function Screen() {
  return <ScopedScreen>{(scope) => <Analytics {...scope} />}</ScopedScreen>;
}
