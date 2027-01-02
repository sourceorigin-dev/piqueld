import type { Schemas } from "@piqueld/client";

import type { Action, Configuration, Target } from "./commands.ts";
import type { Detail } from "./deployments.ts";
import {
  indexerFailure,
  sample,
  sampleDeployment,
  sampleDeployments,
  sampleEvents,
  sampleManifest,
  sampleRuntime,
} from "./sample.ts";

type Application = Target["application"];
type Environment = Target["environment"];
type Spec = Partial<Schemas["ApplicationSpec"]>;

function edited(spec: Spec, edit: Configuration): Spec {
  const services = spec.services ?? [];
  if ("add" in edit) return { ...spec, services: [...services, edit.add] };
  if ("remove" in edit)
    return { ...spec, services: services.filter(({ name }) => name !== edit.remove) };
  if ("service" in edit) {
    const patch =
      "value" in edit.body ? { [edit.part.replaceAll("-", "_")]: edit.body.value } : edit.body;
    return {
      ...spec,
      services: services.map((service) =>
        service.name === edit.service ? { ...service, ...patch } : service,
      ),
    };
  }
  if (edit.part === "variables") {
    const { defaults, previews, environments } = edit.body.value;
    return {
      ...spec,
      variables: defaults,
      previews: { visibility: "private", variables: previews },
      environments: Object.fromEntries(
        Object.entries(environments).map(([name, variables]) => [
          name,
          {
            branch: null,
            commit: null,
            promote_from: null,
            rollback: null,
            sync: null,
            visibility: "public",
            variables,
          },
        ]),
      ),
    };
  }
  return { ...spec, [edit.part === "generated-secrets" ? "secrets" : edit.part]: edit.body.value };
}

/** One visit to Sample installation. Only confirmed edits and operations change its snapshots. */
export class Simulation {
  applications = sample.applications;
  events = sampleEvents;
  pins: string[] = [];
  readonly #manifests = new Map<string, Spec>();
  readonly #history = new Map<string, Detail[]>();
  readonly #changed: () => void;

  constructor(changed: () => void) {
    this.#changed = changed;
  }

  get overview(): Schemas["Overview"] {
    const environments = this.applications.flatMap((app) => app.environments);
    const problems: Schemas["Problem"][] = [];
    let healthy_replicas = 0;
    let desired_replicas = 0;
    for (const env of environments) {
      if (env.run_state === "stopped") continue;
      for (const service of this.runtime(env).observed.services) {
        healthy_replicas += service.healthy_replicas;
        desired_replicas += service.desired_replicas;
      }
      const problem = sample.overview.problems.find((row) => row.environment_id === env.id);
      if (problem === undefined) continue;
      const latest = env.latest_operation;
      if (latest?.state === "failed") {
        problems.push({
          ...problem,
          operation_id: latest.id,
          attempt: latest.attempt,
          observed_at_ms: latest.updated_at_ms,
        });
      } else if (env.status?.state !== "ready") problems.push(problem);
    }
    const active = sample.overview.active.filter((row) =>
      environments.some(
        (env) =>
          env.id === row.environment_id &&
          env.status?.state === "deploying" &&
          env.run_state !== "stopped",
      ),
    );
    return {
      ...sample.overview,
      healthy_replicas,
      desired_replicas,
      problems,
      problem_count: problems.length,
      active,
      active_count: active.length,
    };
  }

  runtime(env: Environment) {
    const app = this.applications.find((item) => item.id === env.application_id);
    const generation = env.resolved_generation ?? (env.status?.state === "deploying" ? 4 : 5);
    const snapshot = sampleRuntime(
      env,
      app === undefined ? undefined : this.manifest(app, generation),
    );
    const release = this.#history.get(env.id)?.[0]?.release;
    return release === undefined ? snapshot : { ...snapshot, release };
  }

  pin(id: string) {
    this.pins = this.pins.includes(id)
      ? this.pins.filter((item) => item !== id)
      : [id, ...this.pins];
    this.#changed();
  }

  manifest(app: Application, generation = app.generation): Spec {
    return (
      this.#manifests.get(`${app.id}/${String(generation)}`) ??
      sampleManifest({ ...app, generation })
    );
  }

  writable(app: Application, generation = app.generation) {
    return (
      this.manifest(app, generation)
        .services?.find(({ name }) => name === "indexer")
        ?.mounts?.some((mount) => mount.target === "/data" && !mount.read_only) === true
    );
  }

  save(app: Application, edit: Configuration) {
    const generation = app.generation + 1;
    this.#manifests.set(`${app.id}/${String(generation)}`, edited(this.manifest(app), edit));
    this.#record(
      { ...app, generation },
      {
        kind: "configuration_changed",
        message: `Saved revision ${String(generation)}`,
      },
    );
    return generation;
  }

  deployments = (env: Environment) => this.#history.get(env.id) ?? sampleDeployments(env);

  run({ application: app, environment: env }: Target, action: Action) {
    const history = this.deployments(env);
    const restored =
      typeof action === "object" && "restore" in action
        ? history.find(({ operation }) => operation.id === action.restore)
        : undefined;
    const generation =
      restored?.operation.generation ??
      (action === "Retry" || action === "Start" || action === "Stop"
        ? (env.resolved_generation ?? 5)
        : app.generation);
    const failed = app.id === "app-search" && !this.writable(app, generation);
    const next = sampleDeployment(env, generation, 0, failed ? "failed" : "succeeded");
    const { operation } = next;
    operation.id += `-${String(history.length)}`;
    operation.updated_at_ms = Date.now();
    next.current_target = true;
    if (restored !== undefined)
      next.origin = { type: "restore", deployment: restored.operation.id };
    if (typeof action === "object" && "promote" in action) {
      next.release = action.release;
      next.origin =
        action.promote === "release"
          ? { type: "release" }
          : {
              type: "promotion",
              environment: action.source,
              deployment: action.promote.deployment,
            };
    }
    const stopped = action === "Stop";
    const updated: Environment = {
      ...env,
      run_state: stopped ? "stopped" : "running",
      ...(stopped || action === "Start"
        ? {}
        : {
            resolved_generation: generation,
            latest_operation: operation,
            status: {
              environment_id: env.id,
              state: failed ? "failed" : "ready",
              updated_at_ms: operation.updated_at_ms,
            },
          }),
    };
    const deployment = !stopped && action !== "Start";
    if (deployment) {
      this.#history.set(env.id, [
        next,
        ...history.map((item) => ({ ...item, current_target: false })),
      ]);
    }
    this.#record(
      {
        ...app,
        environments: app.environments.map((item) => (item.id === env.id ? updated : item)),
      },
      {
        environment_id: env.id,
        ...(deployment
          ? {
              operation_id: operation.id,
              attempt: operation.attempt,
              kind: failed ? "operation_failed" : "operation_succeeded",
              ...(failed ? { error_code: "service_failed" } : {}),
              message: failed ? indexerFailure : `Deployed revision ${String(generation)}`,
            }
          : {
              kind: "configuration_changed",
              message: stopped ? "Stopped services" : "Started services",
            }),
      },
    );
    return { environment_id: env.id, operation_id: operation.id, generation };
  }

  #record(
    app: Application,
    event: Omit<Schemas["Event"], "id" | "created_at_ms" | "application_id">,
  ) {
    this.applications = this.applications.map((item) => (item.id === app.id ? app : item));
    this.events = [
      {
        ...event,
        application_id: app.id,
        id: (this.events[0]?.id ?? 0) + 1,
        created_at_ms: Date.now(),
      },
      ...this.events,
    ];
    this.#changed();
  }
}
