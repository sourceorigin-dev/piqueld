import { Choice, Items, type PartProps, type ServicePartProps } from "./config.tsx";
import { Input, Row, Section, Toggle } from "./ui.tsx";

/** The volumes the application’s services can mount. */
export function Volumes(props: PartProps) {
  const { services = [], volumes = [] } = props.spec;
  return (
    <Items
      {...props}
      title="Volumes"
      noun="volume"
      footer="Data in a volume outlives deployments. Each environment has its own."
      items={volumes}
      row={({ name }) => {
        const users = services.filter(({ mounts = [] }) =>
          mounts.some(({ volume }) => volume === name),
        );
        return {
          title: name,
          detail:
            users.length === 0
              ? "Not mounted"
              : `Mounted by ${users.map((service) => service.name).join(", ")}`,
        };
      }}
      empty={{ name: "" }}
      valid={({ name }) => name !== ""}
      edit={(value) => ({ part: "volumes", body: { value } })}
      removal="Its data is kept in each environment, under this name."
    >
      {({ name }, change) => (
        <Section footer="A volume starts empty. Under a new name it’s a new volume, and the old one’s data stays where it is.">
          <Input
            label="Name"
            placeholder="data"
            value={name}
            onChangeText={(text) => {
              change({ name: text.trim() });
            }}
          />
        </Section>
      )}
    </Items>
  );
}

/** The volumes one service mounts, and where. */
export function Mounts({ service, ...props }: ServicePartProps) {
  const volumes = (props.spec.volumes ?? []).map(({ name }) => name);
  return (
    <Items
      {...props}
      noun="mount"
      footer="The image sees the volume’s files at this path."
      items={service.mounts ?? []}
      row={({ volume, target, read_only }) => ({
        title: target,
        detail: volume,
        ...(read_only ? { value: "Read-only" } : {}),
      })}
      empty={{ volume: volumes[0] ?? "", target: "", read_only: false }}
      valid={({ volume, target }) => volume !== "" && target.startsWith("/")}
      edit={(value) => ({ service: service.name, part: "mounts", body: { value } })}
      removal="The volume keeps its data. The service stops seeing it once you deploy."
    >
      {({ volume, target, read_only }, change) => (
        <Section footer="A service that can write to a volume stops before its replacement starts, so it’s briefly unavailable at each deployment.">
          {volumes.length === 0 ? (
            <Row title="No volumes yet" detail="Add one under Volumes on the manifest first." />
          ) : (
            <Choice
              label="Volume"
              options={Object.fromEntries(volumes.map((name) => [name, name]))}
              value={volume}
              onChange={(name) => {
                change({ volume: name });
              }}
            />
          )}
          <Input
            label="Path in the container"
            placeholder="/var/lib/data"
            value={target}
            onChangeText={(text) => {
              change({ target: text.trim() });
            }}
          />
          <Toggle
            title="Read-only"
            value={read_only}
            onChange={(value) => {
              change({ read_only: value });
            }}
          />
        </Section>
      )}
    </Items>
  );
}
