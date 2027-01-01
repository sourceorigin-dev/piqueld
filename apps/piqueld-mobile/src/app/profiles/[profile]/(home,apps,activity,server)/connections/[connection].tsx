import { Stack, useLocalSearchParams } from "expo-router";

import { Certificates } from "@/acme.tsx";
import { Addresses } from "@/addresses.tsx";
import { Unavailable } from "@/browse.tsx";
import { Collector } from "@/collector.tsx";
import { Providers } from "@/dns.tsx";
import { GitHub } from "@/github.tsx";
import { Capacity, HostConfiguration } from "@/host.tsx";
import { ProfileScreen } from "@/profileScreen.tsx";
import { Repositories } from "@/repositories.tsx";
import { BuildMachine } from "@/sources.tsx";
import { Tailnet } from "@/tailnet.tsx";
import { Tunnel } from "@/tunnel.tsx";

const screens = {
  addresses: { title: "Addresses", content: Addresses },
  tunnel: { title: "Cloudflare Tunnel", content: Tunnel },
  tailscale: { title: "Tailscale", content: Tailnet },
  dns: { title: "DNS providers", content: Providers },
  certificates: { title: "Certificates", content: Certificates },
  github: { title: "GitHub App", content: GitHub },
  repositories: { title: "SSH repositories", content: Repositories },
  builder: { title: "Build machine", content: BuildMachine },
  telemetry: { title: "Telemetry", content: Collector },
  capacity: { title: "Capacity", content: Capacity },
  host: { title: "Host configuration", content: HostConfiguration },
};

/** Something the installation connects to or runs on, which each have a screen here. */
export type Connection = keyof typeof screens;

export default function ConnectionScreen() {
  const { connection } = useLocalSearchParams<{ connection: string }>();
  const screen = Object.hasOwn(screens, connection)
    ? screens[connection as Connection]
    : { title: "Connection", content: Unavailable };
  return (
    <>
      <Stack.Screen options={{ title: screen.title }} />
      <ProfileScreen content={screen.content} />
    </>
  );
}
