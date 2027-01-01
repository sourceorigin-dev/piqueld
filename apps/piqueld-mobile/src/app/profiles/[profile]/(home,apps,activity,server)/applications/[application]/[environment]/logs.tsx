import { EnvironmentScreen } from "@/environment.tsx";
import { Logs } from "@/logs.tsx";

export default function Screen() {
  return <EnvironmentScreen bare content={Logs} />;
}
