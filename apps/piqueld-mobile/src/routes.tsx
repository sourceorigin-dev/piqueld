import { Choice, Items, NumberInput, type PartProps } from "./config.tsx";
import { Input, Section, Toggle } from "./ui.tsx";

const visibilities = { Private: "private", Public: "public" } as const;
const statuses = {
  "308 Permanent": 308,
  "307 Temporary": 307,
  "301 Moved": 301,
  "302 Found": 302,
  "303 See other": 303,
} as const;
const redirection = { to: "", status: 308, preserve_path: true } as const;

/** The addresses that lead to the application’s services, or redirect elsewhere. */
export function Routes(props: PartProps) {
  const services = (props.spec.services ?? []).map(({ name }) => name);
  return (
    <Items
      {...props}
      title="Routes"
      noun="route"
      items={props.spec.routes ?? []}
      row={({ hostname, service, port, redirect, visibility }) => ({
        title: hostname,
        detail:
          typeof service === "string"
            ? `${service}, port ${String(port)}`
            : `Redirects to ${redirect?.to ?? ""}`,
        value: visibility === "public" ? "Public" : "Private",
      })}
      empty={{
        hostname: "",
        visibility: "private",
        ...(services[0] === undefined
          ? { redirect: redirection }
          : { service: services[0], port: null }),
      }}
      valid={({ hostname, service, port, redirect }) =>
        hostname.trim() !== "" &&
        (typeof service === "string" ? typeof port === "number" : redirect?.to.trim() !== "")
      }
      edit={(value) => ({ part: "routes", body: { value } })}
      removal="The address stops working once you deploy."
    >
      {({ hostname, name, service, port, redirect, visibility }, change) => (
        <>
          <Section footer="*.example.com serves every name one label below it. ${{ vars.domain }} takes a variable, so each environment has its own address.">
            <Input
              label="Hostname"
              placeholder="app.example.com"
              keyboardType="url"
              value={hostname}
              onChangeText={(text) => {
                change({ hostname: text.trim() });
              }}
            />
            <Choice
              label="Visibility"
              options={visibilities}
              value={visibility}
              onChange={(value) => {
                change({ visibility: value });
              }}
            />
          </Section>
          <Section title="Leads to">
            <Choice
              label="Destination"
              options={{
                ...Object.fromEntries(services.map((value) => [value, value])),
                "Another address": null,
              }}
              value={service ?? null}
              onChange={(value) => {
                change(
                  value === null
                    ? { service: null, port: null, redirect: redirect ?? redirection }
                    : { service: value, redirect: null },
                );
              }}
            />
            {typeof service === "string" ? (
              <NumberInput
                label="Port it listens on"
                placeholder="8080"
                value={port}
                onChange={(value) => {
                  change({ port: value });
                }}
              />
            ) : null}
            {redirect === null || redirect === undefined ? null : (
              <>
                <Input
                  label="Redirect to"
                  placeholder="https://www.example.com"
                  keyboardType="url"
                  value={redirect.to}
                  onChangeText={(text) => {
                    change({ redirect: { ...redirect, to: text.trim() } });
                  }}
                />
                <Choice
                  label="Status"
                  options={statuses}
                  value={redirect.status}
                  onChange={(status) => {
                    change({ redirect: { ...redirect, status } });
                  }}
                />
                <Toggle
                  title="Keep the path and query"
                  value={redirect.preserve_path}
                  onChange={(preserve_path) => {
                    change({ redirect: { ...redirect, preserve_path } });
                  }}
                />
              </>
            )}
          </Section>
          <Section footer="Identifies the route in every environment and preview, whatever its hostname is there.">
            <Input
              label="Name (optional)"
              placeholder="shop"
              value={name ?? ""}
              onChangeText={(text) => {
                change({ name: text.trim() === "" ? null : text.trim() });
              }}
            />
          </Section>
        </>
      )}
    </Items>
  );
}
