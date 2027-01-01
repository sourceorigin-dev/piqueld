import { useLocalSearchParams } from "expo-router";

import { Shown, Unavailable } from "@/browse.tsx";
import { useDeployment } from "@/deploymentList.tsx";
import { EnvironmentScreen, type EnvironmentProps } from "@/environment.tsx";
import { Captured } from "@/manifest.tsx";

export default function Screen() {
  return <EnvironmentScreen content={Content} />;
}

function Content(props: EnvironmentProps) {
  const { deployment } = useLocalSearchParams<{ deployment: string }>();
  return (
    <Shown reply={useDeployment(props, deployment)} label="configuration">
      {(detail) =>
        detail === undefined ? <Unavailable /> : <Captured {...props} detail={detail} />
      }
    </Shown>
  );
}
