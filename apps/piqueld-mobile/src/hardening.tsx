import { Form, type ServicePartProps } from "./config.tsx";
import { Input, Section, Toggle } from "./ui.tsx";

const unrestricted = {
  user: null,
  read_only_root: false,
  drop_capabilities: false,
  no_new_privileges: false,
};

/** What the containers of one service, and of its jobs, may do. */
export function Security({ service, ...context }: ServicePartProps) {
  const saved = service.security ?? unrestricted;
  return (
    <Form
      {...context}
      noun="security"
      saved={saved}
      empty={saved}
      valid={() => true}
      edit={(value) => ({ service: service.name, part: "security", body: { value } })}
    >
      {(security, change) => (
        <>
          <Section footer="A user ID, or a user and group such as 1000:1000. Leave it empty for the image’s own.">
            <Input
              label="Runs as"
              placeholder="The image’s user"
              keyboardType="numbers-and-punctuation"
              value={security.user ?? ""}
              onChangeText={(text) => {
                change({ user: text.trim() === "" ? null : text.trim() });
              }}
            />
          </Section>
          <Section footer="An image that runs as root, writes outside its volumes and /tmp, or needs a capability may not start with these on.">
            <Toggle
              title="Read-only filesystem"
              detail="Only its volumes and /tmp, in memory, are writable"
              value={security.read_only_root}
              onChange={(read_only_root) => {
                change({ read_only_root });
              }}
            />
            <Toggle
              title="Drop every capability"
              detail="Even root can’t bypass file permissions or change owners"
              value={security.drop_capabilities}
              onChange={(drop_capabilities) => {
                change({ drop_capabilities });
              }}
            />
            <Toggle
              title="Block new privileges"
              detail="Such as through sudo"
              value={security.no_new_privileges}
              onChange={(no_new_privileges) => {
                change({ no_new_privileges });
              }}
            />
          </Section>
        </>
      )}
    </Form>
  );
}

/** Whether one service receives the daemon’s telemetry. */
export function Telemetry({ service, ...context }: ServicePartProps) {
  const saved = { value: service.receives_telemetry };
  return (
    <Form
      {...context}
      noun="telemetry"
      saved={saved}
      empty={saved}
      valid={() => true}
      edit={(body) => ({ service: service.name, part: "receives-telemetry", body })}
    >
      {({ value }, change) => (
        <Section footer="In environments allowed to, it gets the traces, metrics and logs of the daemon and every application, over a socket at /run/piqueld/telemetry/otlp.sock. One service per application can.">
          <Toggle
            title="Receives telemetry"
            value={value}
            onChange={(on) => {
              change({ value: on });
            }}
          />
        </Section>
      )}
    </Form>
  );
}
