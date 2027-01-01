/** A built-in installation with made-up data and no session. */
import type { Schemas } from "@piqueld/client";

import type { Detail } from "./deployments.ts";
import type { Health } from "./health.ts";
import type { Saved } from "./manifest.tsx";
import type { Release } from "./releases.tsx";
import type { Snapshot } from "./runtime.tsx";
import type { Installation } from "./session.ts";

const indexerFailure = "The indexer service exited with status 1 before passing its health check.";
const now = Date.now();
const minutes = (count: number): number => now - count * 60_000;

/** An application of the sample installation, with an environment of each name and state. */
function application(
  name: string,
  environments: [string, Schemas["ApplicationState"]][],
): Schemas["ApplicationSummary"] {
  const id = `app-${name}`;
  return {
    id,
    name,
    generation: 5,
    delete_intent: false,
    created_at_ms: minutes(60 * 24 * 30),
    updated_at_ms: minutes(12),
    environments: environments.map(([environment, state]) => ({
      id: `${id}-${environment}`,
      application_id: id,
      name: environment,
      source:
        name === "billing" && environment === "production"
          ? { type: "promoted", environment: `${id}-staging` }
          : { type: "saved" },
      delete_intent: false,
      created_at_ms: minutes(60 * 24 * 30),
      updated_at_ms: minutes(12),
      status: { environment_id: `${id}-${environment}`, state, updated_at_ms: minutes(2) },
    })),
  };
}

const applications = [
  application("billing", [
    ["production", "degraded"],
    ["staging", "ready"],
  ]),
  application("docs", [["production", "ready"]]),
  application("internal-tools", []),
  application("search", [["production", "failed"]]),
  application("storefront", [
    ["production", "ready"],
    ["staging", "deploying"],
  ]),
];

export const sample = {
  id: "sample",
  name: "Sample installation",

  applications,
  overview: {
    as_of_ms: minutes(1),
    fresh_since_ms: minutes(10),
    applications: applications.length,
    environments: 6,
    previews: 3,
    healthy_replicas: 17,
    desired_replicas: 19,
    missing_observations: 0,
    stale_observations: 0,
    newest_observation_ms: minutes(1),
    oldest_observation_ms: minutes(4),
    problem_count: 2,
    problems: [
      {
        kind: "deployment_failed",
        application: "search",
        application_id: "app-search",
        environment: "production",
        environment_id: "app-search-production",
        preview: false,
        operation_id: "op-search-production-5",
        reason: indexerFailure,
        observed_at_ms: minutes(8),
        attempt: 2,
      },
      {
        kind: "unhealthy",
        application: "billing",
        application_id: "app-billing",
        environment: "production",
        environment_id: "app-billing-production",
        preview: false,
        reason: "1 of 3 api replicas is failing its health check.",
        observed_at_ms: minutes(3),
      },
    ],
    active_count: 1,
    active: [
      {
        kind: "apply",
        state: "running",
        application: "storefront",
        application_id: "app-storefront",
        environment: "staging",
        environment_id: "app-storefront-staging",
        operation_id: "op-storefront-staging-5",
        preview: false,
        attempt: 1,
        target_generation: 5,
        current_generation: 4,
        updated_at_ms: minutes(1),
      },
    ],
  },
} satisfies Installation & { id: string; name: string; overview: Schemas["Overview"] };

/** Recent deployments and their steps, for the built-in installation only. */
export function sampleDeployments(environment: Schemas["EnvironmentSummary"]): Detail[] {
  const failed = environment.status?.state === "failed";
  const active = environment.status?.state === "deploying";
  function deployment(
    generation: number,
    age: number,
    state: "failed" | "running" | "succeeded",
  ): Detail {
    const resource = failed ? "indexer" : "web";
    return {
      succeeded: state === "succeeded",
      origin:
        environment.source.type === "promoted"
          ? {
              type: "promotion",
              environment: environment.source.environment,
              deployment: `op-billing-staging-${String(generation)}`,
            }
          : { type: "build" },
      release: `release-${String(generation)}`,
      current_target: generation === (active ? 4 : 5),
      git_sha: generation === 5 ? "c193a72e4a95c8968358b456f2178cfd28a93a77" : null,
      operation: {
        id: `op-${environment.id.slice(4)}-${String(generation)}`,
        environment_id: environment.id,
        kind: state === "running" ? "apply" : "refresh",
        state,
        generation,
        attempt: state === "failed" ? 2 : 1,
        created_at_ms: minutes(age + 3),
        updated_at_ms: minutes(age),
        ...(state === "failed" ? { phase: "wait_for_service", error_message: indexerFailure } : {}),
      },
      steps: [
        {
          phase: "preparing",
          state: "succeeded",
          started_at_ms: minutes(age + 3),
          finished_at_ms: minutes(age + 3) + 1200,
        },
        {
          phase: "ensure_service",
          resource,
          state: "succeeded",
          started_at_ms: minutes(age + 3) + 1200,
          finished_at_ms: minutes(age + 2),
        },
        {
          phase: "wait_for_service",
          resource,
          state,
          started_at_ms: minutes(age + 2),
          finished_at_ms: state === "running" ? null : minutes(age),
          wait_reason: state === "running" ? "service" : null,
        },
      ],
    };
  }
  return [
    deployment(5, active ? 1 : 8, failed ? "failed" : active ? "running" : "succeeded"),
    deployment(4, 82, "succeeded"),
    ...(environment.application_id === "app-docs"
      ? Array.from({ length: 10 }, (_, i) => {
          const item = deployment(3, 240 * (i + 1), "succeeded");
          item.operation.id += `-${String(i + 1)}`;
          return item;
        })
      : []),
  ];
}

export function sampleRuntime(environment: Schemas["EnvironmentSummary"]): Snapshot {
  const degraded = environment.status?.state === "degraded";
  const failed = environment.status?.state === "failed";
  const service =
    environment.application_id === "app-search" ? "indexer" : degraded ? "api" : "web";
  return {
    diagnostics: failed
      ? [{ code: "service_failed", message: indexerFailure }]
      : degraded
        ? [{ code: "health_check_failed", message: "The api service did not answer on port 8080." }]
        : [],
    release: environment.status?.state === "deploying" ? "release-4" : "release-5",
    observed: {
      network_count: 1,
      volume_count: 0,
      services: [
        {
          name: service,
          image: `registry.example/${service}:2026.12`,
          convergence: failed ? "failed" : degraded ? "degraded" : "converged",
          desired_replicas: 3,
          healthy_replicas: failed ? 0 : degraded ? 2 : 3,
          observed_replicas: failed ? 0 : 3,
          diagnostics: [],
        },
        ...(degraded
          ? [
              {
                name: "web",
                image: "registry.example/web:2026.12",
                convergence: "converged" as const,
                desired_replicas: 1,
                healthy_replicas: 1,
                observed_replicas: 1,
                diagnostics: [],
              },
            ]
          : []),
      ],
    },
    urls: [
      {
        url: `https://${environment.name}.${environment.application_id.slice(4)}.example`,
        service,
        port: 8080,
        visibility: "public",
        state: "ready",
        pending: [],
      },
    ],
  };
}

export function sampleLogs(
  environment: Schemas["EnvironmentSummary"],
  stream: string,
  selected?: string,
): Schemas["ApplicationLogs"] {
  const service = sampleRuntime(environment).observed.services[0]?.name ?? "web";
  const failed = environment.status?.state === "failed";
  const lines = failed
    ? [
        ["stdout", "Starting indexer…"],
        ["stderr", "Unable to open the search index"],
        ["stderr", "Index directory is read-only. Exiting with status 1."],
      ]
    : [
        ["stdout", "Listening on 0.0.0.0:8080"],
        ["stdout", "GET /health 200  3ms"],
        [
          "stdout",
          "GET /v1/products 200  28ms",
          environment.status?.state === "degraded" ? "web" : service,
        ],
        ...(environment.status?.state === "degraded"
          ? [
              ["stderr", "Database connection timed out after 5s"],
              ["stderr", "GET /health 503  5042ms"],
            ]
          : []),
        ["stdout", "GET /health 200  4ms"],
      ];
  return {
    truncated: false,
    items: lines
      .map(([source = "", message = "", name = service], index) => ({
        service: name,
        stream: source,
        message,
        task_id: index === 3 || index === 4 ? "55e09f34" : "92d3c720",
        timestamp: new Date(
          (failed ? minutes(8) : now) - (lines.length - index) * 8000,
        ).toISOString(),
      }))
      .filter(
        (item) =>
          (stream === "All output" || stream === item.stream) &&
          (selected === undefined || item.service === selected),
      ),
  };
}

export function sampleTraffic(
  days: number,
  env: Schemas["EnvironmentSummary"],
): Schemas["TrafficReport"] {
  const bucket_ms = days === 1 ? 3600000 : 86400000;
  const until_ms = Math.ceil(now / bucket_ms) * bucket_ms;
  const since_ms = until_ms - days * 86400000;
  function counts(requests: number) {
    return {
      requests,
      client_errors: Math.floor(requests / 50),
      server_errors: Math.floor(requests / 250),
      visitors: Math.floor(requests / 8),
      page_views: Math.floor(requests / 4),
      bytes_sent: requests * 2048,
      mean_duration_ms: 38,
    };
  }
  const totals = counts(0);
  const counters = Object.keys(totals).filter(
    (key): key is keyof typeof totals => key !== "mean_duration_ms" && Object.hasOwn(totals, key),
  );
  const series = Array.from({ length: days === 1 ? 24 : days }, (_, index) => {
    const point = counts(
      Math.round(
        (340 + 188 * Math.cos(index * 0.42) + 76 * Math.sin(index * 1.72)) * (days === 1 ? 1 : 24),
      ),
    );
    for (const key of counters) totals[key] += point[key];
    return { start_ms: since_ms + index * bucket_ms, counts: point };
  });
  return {
    since_ms,
    until_ms,
    bucket_ms,
    series,
    counting: true,
    totals,
    routes: [
      {
        hostname: `${env.name}.${env.application_id.slice(4)}.example`,
        service: "web",
        counts: totals,
      },
    ],
    pages: [{ value: "/", page_views: totals.page_views }],
    referrers: [],
  };
}

export const sampleEvents: Schemas["Event"][] = [
  {
    id: 24,
    kind: "operation_started",
    application_id: "app-storefront",
    environment_id: "app-storefront-staging",
    operation_id: "op-storefront-staging-5",
    attempt: 1,
    created_at_ms: minutes(1),
    message: "Deploying revision 5",
  },
  {
    id: 23,
    kind: "diagnostic",
    application_id: "app-billing",
    environment_id: "app-billing-production",
    created_at_ms: minutes(3),
    diagnostic: {
      id: "d-billing",
      code: "health_check_failed",
      summary: "One api replica is unhealthy.",
      scope: "application",
      retryable: true,
      causes: ["GET /health returned 503."],
      next_action: "Check the api service logs.",
    },
  },
  {
    id: 22,
    kind: "operation_failed",
    application_id: "app-search",
    environment_id: "app-search-production",
    operation_id: "op-search-production-5",
    attempt: 2,
    created_at_ms: minutes(8),
    diagnostic: {
      id: "d-indexer",
      code: "service_failed",
      summary: indexerFailure,
      scope: "application",
      retryable: true,
      causes: ["Container exited with status 1."],
      next_action: "Check the indexer logs before retrying.",
    },
  },
  {
    id: 21,
    kind: "operation_started",
    application_id: "app-search",
    environment_id: "app-search-production",
    operation_id: "op-search-production-5",
    attempt: 2,
    created_at_ms: minutes(11),
    message: "Retrying revision 5",
  },
  {
    id: 20,
    kind: "operation_failed",
    application_id: "app-search",
    environment_id: "app-search-production",
    operation_id: "op-search-production-5",
    attempt: 1,
    created_at_ms: minutes(12),
    message: indexerFailure,
    error_code: "service_failed",
  },
  {
    id: 19,
    kind: "configuration_changed",
    scope: "daemon",
    created_at_ms: minutes(35),
    message: "Updated the public gateway.",
  },
];

export const sampleBuilds: Schemas["BuildRecord"][] = [
  {
    id: 54,
    environment_id: "app-storefront-staging",
    operation_id: "op-storefront-staging-5",
    service: "web",
    state: "running",
    started_at_ms: minutes(1),
    source: { type: "image", image: "registry.example/web:5" },
    log_expired: false,
    log_truncated: false,
    log_bytes: 44,
  },
  {
    id: 53,
    environment_id: "app-search-production",
    operation_id: "op-search-production-5",
    service: "indexer",
    state: "succeeded",
    started_at_ms: minutes(11),
    source: { type: "image", image: "registry.example/indexer:5" },
    commit: "c193a72e",
    log_expired: false,
    log_truncated: false,
    log_bytes: 128,
  },
  {
    id: 52,
    environment_id: "app-billing-production",
    operation_id: "op-billing-production-5",
    service: "api",
    job: "migrate",
    state: "succeeded",
    exit_code: 0,
    started_at_ms: minutes(24),
    source: { type: "image", image: "registry.example/api:5" },
    log_expired: false,
    log_truncated: false,
    log_bytes: 22,
  },
];

export function sampleOutput(id: number): Schemas["BuildLogPage"] {
  const text =
    id === 54
      ? "Preparing build context…"
      : id === 53
        ? "Compiling indexer v1.2.0\nFinished release build in 48s\nPushed registry.example/indexer:5"
        : "Migration complete.";
  return {
    items: [{ offset: 0, stream: "stdout", timestamp_ms: minutes(1), text }],
    expired: false,
    truncated: false,
  };
}

export function sampleAnalytics(days: number, scoped: boolean): Schemas["DeploymentAnalytics"] {
  const deployments = Math.min(days, 90) * (scoped ? 1 : 4);
  const failed = Math.ceil(deployments / 16);
  return {
    deployments,
    succeeded: deployments - failed,
    failed,
    failed_attempts: failed + 2,
    retry_attempts: 3,
    action_retries: 7,
    since_ms: minutes(days * 1440),
    until_ms: now,
    history_started_at_ms: minutes(90 * 1440),
    incomplete: days > 90,
    mean_duration_ms: 94000,
    actions: [
      { phase: "building_git", count: deployments, mean_ms: 48000 },
      { phase: "wait_for_service", count: deployments, mean_ms: 32400 },
      { phase: "ensure_service", count: deployments, mean_ms: 8400 },
      { phase: "planning", count: deployments, mean_ms: 2400 },
    ],
    failures: [{ code: "service_failed", count: failed }],
  };
}

export const samplePreviews: Schemas["PreviewView"][] = (
  [
    ["checkout", "feat/checkout", "moved"],
    ["new-search", "feat/new-search", "exists"],
    ["cart", "fix/cart", "local"],
  ] as const
).map(([name, branch, state]) => {
  const id = `preview-${name}`;
  const head = "1842b77f";
  return {
    preview: {
      id,
      application_id: "app-storefront",
      name,
      kind: { type: "preview", branch, slug: name },
      source: { type: "branch", branch },
      delete_intent: false,
      created_at_ms: minutes(1440),
      updated_at_ms: minutes(20),
    },
    status: { environment_id: id, state: "ready", updated_at_ms: minutes(1) },
    branch:
      state === "moved"
        ? { state, head, deployed: "ae64196a" }
        : state === "local"
          ? { state }
          : { state: "exists", head },
    sync: state === "exists" ? "following" : "off",
    hostnames: [`${name}.storefront.example`],
  };
});

export const sampleStats: Schemas["DaemonStats"] = {
  sampled_at_ms: now,
  uptime_seconds: 378215,
  cpu_percent: 3.1,
  memory_bytes: 42249615,
  queued_operations: 0,
  running_operations: 1,
  available_disk_bytes: 82218930176,
  database_bytes: 46388566,
  wal_bytes: 1984567,
  build_output_bytes: 2561048576,
  diagnostics: 18,
  events: 2032,
  pending_deliveries: 0,
  failed_deliveries: 0,
};

export const sampleChecks: Schemas["SystemCheck"][] = [
  {
    id: "heartbeat",
    status: "skip",
    state: "unconfigured",
    message: "Off, no check-ins to https://push.piqueld.dev",
  },
  { id: "docker", status: "pass", message: "Docker Engine is reachable." },
  { id: "ingress", status: "pass", message: "The HTTPS listener is ready." },
  {
    id: "backups",
    status: "warn",
    message: "No recent backup found.",
    next_step: "Check the backup schedule.",
  },
  { id: "dns", status: "pass", message: "Public addresses match the configured records." },
];

export function sampleManifest(application: Schemas["ApplicationSummary"]): Saved {
  const billing = application.name === "billing";
  const service = application.name === "search" ? "indexer" : "web";
  const saved: Omit<Saved, "spec"> = {
    generation: application.generation,
    ...(application.name === "internal-tools"
      ? { source: "Saved on daemon" }
      : {
          source: "piqueld.toml on main",
          repository: {
            repository: {
              url: "https://github.com/example/" + application.name + ".git",
              branch: "main",
            },
            path: "piqueld.toml",
            sync: { mode: "webhook" },
          },
        }),
    services: [
      ...(billing
        ? [
            {
              title: "api",
              value: "3 replicas",
              replicas: 3,
              image: "registry.example/api:2026.12",
              detail: "registry.example/api:2026.12\nHTTP check on port 8080\n500 mCPU, 256 MiB",
            },
          ]
        : []),
      {
        title: service,
        value: "1 replica",
        replicas: 1,
        image: `registry.example/${service}:2026.12`,
        detail: `registry.example/${service}:2026.12\nHTTP check on port 8080${billing ? "\nDepends on api" : ""}`,
      },
    ],
    jobs: billing ? [{ title: "migrate", value: "120s timeout", detail: "api" }] : [],
    routes: [
      { title: `${application.name}.example`, detail: `${service} • port 8080`, value: "public" },
    ],
    volumes: ["data"],
    drift: [],
  };
  return {
    ...saved,
    spec: {
      services: saved.services.map(({ title, image = "", replicas = 1 }) => ({
        name: title,
        replicas,
        receives_telemetry: false,
        source: { type: "image", image },
        environment: { LOG_LEVEL: "info", REGION: "${{ vars.region }}" },
        healthcheck: {
          type: "http",
          port: 8080,
          path: "/health",
          interval_seconds: 10,
          timeout_seconds: 3,
          retries: 3,
          start_period_seconds: 5,
        },
        ...(billing && title === "web" ? { depends_on: ["api"] } : {}),
        secrets: [{ name: "db-password", target: "/run/secrets/db-password" }],
        mounts: [{ volume: "data", target: "/data", read_only: false }],
        ...(title === "api" ? { resources: { cpu_millis: 500, memory_bytes: 268435456 } } : {}),
      })),
      routes: [
        { hostname: `${application.name}.example`, service, port: 8080, visibility: "public" },
      ],
      volumes: [{ name: "data" }],
      jobs: saved.jobs.map(({ title }) => ({
        name: title,
        service: "api",
        command: ["/app/migrate"],
        run: "before-rollout",
        timeout_seconds: 120,
        volume_access: "read-only",
        stop_service: false,
      })),
      variables: { region: "eu-west", workers: 3 },
    },
  };
}

export function sampleReleases(application: Schemas["ApplicationSummary"]): Release[] {
  const environment = application.environments[0];
  if (environment === undefined) return [];
  const { services } = sampleManifest(application);
  return sampleDeployments(environment)
    .slice(0, 2)
    .map(({ operation, release, git_sha, origin }, i) => ({
      id: release ?? operation.id,
      time: operation.created_at_ms,
      commit: git_sha ?? null,
      state: i === 0 ? "present" : "pullable",
      images: services.map(({ title }, j) => ({
        name: title,
        image: `registry.example/${title}@sha256:${String(10 + 2 * i + j).repeat(32)}`,
        source: `registry.example/${title}:${String(operation.generation)}`,
      })),
      destinations:
        origin?.type === "promotion"
          ? [
              {
                deployment_id: operation.id,
                environment_id: environment.id,
                created_at_ms: operation.created_at_ms,
                origin,
              },
            ]
          : [],
    }));
}

/** The daemon checks of the built-in installation, which all pass. */
export const sampleHealth = {
  dependencies: {
    data: {
      ready: true,
      database: { status: "ready" },
      docker: { status: "ready" },
      swarm: { status: "ready" },
      ingress: { enabled: true, healthy: true, message: "", routes: [] },
    },
  },
  applications: { data: sample.overview },
} satisfies Health;

/** The daemon status of the built-in installation. */
export const sampleStatus: Schemas["SystemStatus"] = {
  api_version: "v1",
  daemon_version: "0.9.0",
  instance_id: "sample",
  status: "ready",
  dns: {
    providers: [
      {
        name: "public-zone",
        healthy: true,
        kind: "Cloudflare",
        message: "Zone verified",
        zones: ["example.com"],
      },
    ],
    certificates: [
      { name: "public", hostnames: ["*.example.com"], expires_at_ms: Date.now() + 6048000000 },
    ],
  },
  previews: {
    total: 3,
    cpu_millis: 1250,
    memory_bytes: 2147483648,
    applications: [{ id: "app-billing", name: "billing", previews: 3 }],
    limits: {
      max_per_application: 5,
      max_replicas: 2,
      max_total: 20,
      default_cpu_millis: 250,
      default_memory_bytes: 268435456,
    },
  },
  images: { images: 24, reclaimed_bytes: 104857600 },
  snapshots: { max_files: 20000, max_upload_bytes: 104857600, max_tree_bytes: 524288000 },
};

export const sampleUpdates: Schemas["UpdateStatus"] = {
  current: { number: "0.9.0" },
  channel: "stable",
  available: true,
  checks: true,
  install: "script",
  latest: {
    version: { number: "0.11.0" },
    archive_sha256: "sample",
    archive_url: "",
    notes_url: "",
  },
  previous: "0.8.0",
  checked_at_ms: minutes(1),
  backups: [
    {
      name: "pre-41-example",
      created_at_ms: minutes(60 * 24),
      taken_by: "0.8.0",
      schema_version: 41,
    },
  ],
  rollback_restores: "pre-41-example",
  release_notes: [
    {
      version: { number: "0.11.0" },
      sections: [
        {
          heading: "Highlights",
          changes: [
            "Deployment history: See how long each step took, and compare an attempt with the one before it.",
            "Traffic reports: Requests, errors and response times for each route, kept for 90 days.",
            "Safer updates: An update that fails part of the way returns to the last working build.",
          ],
        },
        {
          heading: "Breaking changes and upgrading",
          changes: [
            "On a server set up with the install script, check that id -nG piqueld lists docker before you update. If it doesn’t, run this once:\nsudo usermod --append --groups docker piqueld\nMembers of docker have root access to the host.",
            "DNS provider responses no longer include pinned. Update piquelctl with the daemon.",
          ],
        },
        {
          heading: "Deployments",
          changes: [
            "A repair no longer looks like a new release in the history.",
            "Stopping an environment finishes even if the client that asked disconnects.",
          ],
        },
        { heading: "Other fixes and performance improvements · 8", changes: [] },
      ],
    },
    {
      version: { number: "0.10.0" },
      sections: [
        {
          heading: "Highlights",
          changes: ["Previews: Deploy a branch or local changes to an environment of its own."],
        },
      ],
    },
  ],
};
