import { type Schemas } from "@piqueld/client";

import { type Installation } from "./session.ts";

export function permitted(
  { grants }: Installation,
  application: string | undefined,
  permission: Schemas["Permission"],
) {
  return (
    grants?.some(
      (grant) =>
        (grant.permission === "admin" || grant.permission === permission) &&
        (grant.applications === null ||
          grant.applications === undefined ||
          (application !== undefined && grant.applications.includes(application))),
    ) === true
  );
}
