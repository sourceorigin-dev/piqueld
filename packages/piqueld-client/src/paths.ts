import type { paths } from "./generated/openapi.ts";
import { routes } from "./generated/routes.ts";

export { routes };

/** The name of an API operation: its operation ID in lower camel case. */
export type OperationName = keyof typeof routes;

/** The method and path template of operation `Name`. */
export type OperationRoute<Name extends OperationName> = (typeof routes)[Name];

/** The `openapi-typescript` type of operation `Name`. */
export type Operation<Name extends OperationName> =
  paths[OperationRoute<Name>["path"]][OperationRoute<Name>["method"]];

/**
 * What `operationPath` takes: an operation's name, then its path parameters
 * by name unless it has none. Each name goes with its own parameters, so a
 * union of names can't leave one out.
 */
export type PathArguments = {
  [Name in OperationName]: Operation<Name> extends { parameters: { path: infer Parameters } }
    ? [name: Name, parameters: Parameters]
    : [name: Name];
}[OperationName];

/**
 * The characters `encodePath` escapes: controls, space, ``"#%/<>?\^`{}`` and
 * everything outside ASCII.
 */
const escaped = /[\0- "#%/<>?\\^`{}\x7F-\u{10FFFF}]/gu;

/**
 * Percent-encodes `segment` as one path segment, byte for byte as the Rust
 * client does: each character `escaped` matches becomes its UTF-8 bytes.
 *
 * @throws TypeError if `segment` is empty, `.` or `..`, which no URL can
 * carry as one path segment.
 * @throws URIError if `segment` holds a lone surrogate, which is not text.
 */
export function encodePath(segment: string): string {
  if (segment === "" || segment === "." || segment === "..") {
    throw new TypeError(`${JSON.stringify(segment)} can't be a path parameter`);
  }
  return segment.replace(escaped, encodeURIComponent);
}

/**
 * Fills each `{name}` in `template` with `parameters[name]`, escaped by
 * `encodePath`.
 *
 * @throws TypeError if a parameter is missing or neither a string nor a
 * number, or as `encodePath` does.
 */
export function fillPath(template: string, parameters: Partial<Record<string, unknown>>): string {
  return template.replace(/\{(\w+)\}/g, (_, name: string) => {
    const value = parameters[name];
    if (typeof value !== "string" && typeof value !== "number") {
      throw new TypeError(`${template} needs the path parameter ${name}`);
    }
    return encodePath(String(value));
  });
}

/**
 * The path of operation `name`, with each of its path parameters from
 * `parameters` escaped by `encodePath`. Leaving one out is a type error.
 *
 * ```ts
 * operationPath("getEnvironment", { id: "my env" }); // "/api/v1/environments/my%20env"
 * ```
 */
export function operationPath(...[name, parameters]: PathArguments): string {
  return fillPath(routes[name].path, parameters ?? {});
}
