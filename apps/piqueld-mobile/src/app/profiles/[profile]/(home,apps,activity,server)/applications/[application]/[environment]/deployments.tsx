import { Deployments } from "@/deploymentList.tsx";
import { EnvironmentScreen } from "@/environment.tsx";

export default function Screen() {
  return <EnvironmentScreen bare content={Deployments} />;
}
