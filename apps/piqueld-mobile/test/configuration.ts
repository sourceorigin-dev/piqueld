import type { Schemas } from "@piqueld/client";

import type { configure, ServiceSetting } from "../src/commands.ts";

/** Compile the same request bodies against their own endpoints and incompatible ones. */
export function configurationEdits(
  save: (edit: Parameters<typeof configure>[3]) => void,
  setting: (edit: ServiceSetting) => void,
  variables: Schemas["VariablesValue"],
  routes: Schemas["RoutesValue"],
) {
  const replicas = { value: 2 };
  const source = { value: { type: "image", image: "api:v6" } } as const;
  setting({ part: "replicas", body: replicas });
  save({ service: "api", part: "source", body: source });
  save({ part: "variables", body: variables });
  save({ part: "routes", body: routes });

  // @ts-expect-error -- A service form cannot send the source to the replica count endpoint.
  setting({ part: "replicas", body: source });
  // @ts-expect-error -- A replica count is not a service source.
  save({ service: "api", part: "source", body: replicas });
  // @ts-expect-error -- The application routes endpoint cannot take the variables body.
  save({ part: "routes", body: variables });
  // @ts-expect-error -- Routes belong to the application, never to an individual service.
  save({ service: "api", part: "routes", body: routes });
}
