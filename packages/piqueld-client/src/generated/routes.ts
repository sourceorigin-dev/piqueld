// Generated from the OpenAPI document. Run `just generate`; do not edit.

/** Each API operation's HTTP method and path template, by operation name. */
export const routes = {
  /** `GET /api/v1/system/acme` */
  acmeAccount: { method: "get", path: "/api/v1/system/acme" },
  /** `POST /api/v1/applications/{id}/services` */
  addApplicationService: { method: "post", path: "/api/v1/applications/{id}/services" },
  /** `POST /api/v1/applications/{id}/volumes` */
  addApplicationVolume: { method: "post", path: "/api/v1/applications/{id}/volumes" },
  /** `GET /api/v1/system/addresses` */
  addresses: { method: "get", path: "/api/v1/system/addresses" },
  /** `GET /api/v1/applications/{id}/secrets` */
  applicationSecrets: { method: "get", path: "/api/v1/applications/{id}/secrets" },
  /** `POST /api/v1/applications/apply` */
  applyApplication: { method: "post", path: "/api/v1/applications/apply" },
  /** `POST /api/v1/system/updates/apply` */
  applyUpdate: { method: "post", path: "/api/v1/system/updates/apply" },
  /** `PUT /api/v1/environments/{id}/volumes/{name}` */
  attachVolume: { method: "put", path: "/api/v1/environments/{id}/volumes/{name}" },
  /** `POST /api/v1/auth/device/approve` */
  authDeviceApprove: { method: "post", path: "/api/v1/auth/device/approve" },
  /** `POST /api/v1/auth/device/confirm` */
  authDeviceConfirm: { method: "post", path: "/api/v1/auth/device/confirm" },
  /** `POST /api/v1/auth/device/inspect` */
  authDeviceInspect: { method: "post", path: "/api/v1/auth/device/inspect" },
  /** `POST /api/v1/auth/device/poll` */
  authDevicePoll: { method: "post", path: "/api/v1/auth/device/poll" },
  /** `POST /api/v1/auth/device/start` */
  authDeviceStart: { method: "post", path: "/api/v1/auth/device/start" },
  /** `GET /api/v1/auth/directory` */
  authDirectory: { method: "get", path: "/api/v1/auth/directory" },
  /** `POST /api/v1/auth/login/finish` */
  authLoginFinish: { method: "post", path: "/api/v1/auth/login/finish" },
  /** `POST /api/v1/auth/login/start` */
  authLoginStart: { method: "post", path: "/api/v1/auth/login/start" },
  /** `POST /api/v1/auth/logout` */
  authLogout: { method: "post", path: "/api/v1/auth/logout" },
  /** `POST /api/v1/auth/manage` */
  authManage: { method: "post", path: "/api/v1/auth/manage" },
  /** `GET /api/v1/auth/me` */
  authMe: { method: "get", path: "/api/v1/auth/me" },
  /** `POST /api/v1/auth/oauth/approve` */
  authOauthApprove: { method: "post", path: "/api/v1/auth/oauth/approve" },
  /** `POST /api/v1/auth/oauth/client` */
  authOauthClient: { method: "post", path: "/api/v1/auth/oauth/client" },
  /** `POST /api/v1/auth/login/operator` */
  authOperatorSignIn: { method: "post", path: "/api/v1/auth/login/operator" },
  /** `POST /api/v1/auth/reauthenticate/finish` */
  authReauthenticateFinish: { method: "post", path: "/api/v1/auth/reauthenticate/finish" },
  /** `POST /api/v1/auth/reauthenticate/start` */
  authReauthenticateStart: { method: "post", path: "/api/v1/auth/reauthenticate/start" },
  /** `POST /api/v1/auth/recovery` */
  authRecoverAdmin: { method: "post", path: "/api/v1/auth/recovery" },
  /** `POST /api/v1/auth/register/finish` */
  authRegistrationFinish: { method: "post", path: "/api/v1/auth/register/finish" },
  /** `POST /api/v1/auth/register/start` */
  authRegistrationStart: { method: "post", path: "/api/v1/auth/register/start" },
  /** `GET /api/v1/auth/setup-link` */
  authSetupLink: { method: "get", path: "/api/v1/auth/setup-link" },
  /** `POST /api/v1/auth/sign-in-link` */
  authSignInLink: { method: "post", path: "/api/v1/auth/sign-in-link" },
  /** `GET /api/v1/auth/status` */
  authStatus: { method: "get", path: "/api/v1/auth/status" },
  /** `GET /api/v1/backup/repositories` */
  backupRepositories: { method: "get", path: "/api/v1/backup/repositories" },
  /** `GET /api/v1/builds/{id}/logs` */
  buildLogs: { method: "get", path: "/api/v1/builds/{id}/logs" },
  /** `GET /api/v1/system/build-machine` */
  buildMachine: { method: "get", path: "/api/v1/system/build-machine" },
  /** `POST /api/v1/system/tunnel` */
  changeTunnel: { method: "post", path: "/api/v1/system/tunnel" },
  /** `POST /api/v1/backup/repositories/{name}/check` */
  checkBackupRepository: { method: "post", path: "/api/v1/backup/repositories/{name}/check" },
  /** `POST /api/v1/system/builder/check` */
  checkBuilder: { method: "post", path: "/api/v1/system/builder/check" },
  /** `POST /api/v1/system/addresses/dashboard/check` */
  checkDashboardMove: { method: "post", path: "/api/v1/system/addresses/dashboard/check" },
  /** `POST /api/v1/system/updates/check` */
  checkForUpdates: { method: "post", path: "/api/v1/system/updates/check" },
  /** `GET /api/v1/github/check` */
  checkGithubApp: { method: "get", path: "/api/v1/github/check" },
  /** `POST /api/v1/system/public-dns/addresses/check` */
  checkPublicAddresses: { method: "post", path: "/api/v1/system/public-dns/addresses/check" },
  /** `POST /api/v1/system/ssh-repositories/{repository}/check` */
  checkSshRepository: { method: "post", path: "/api/v1/system/ssh-repositories/{repository}/check" },
  /** `POST /api/v1/system/addresses/webhook/check` */
  checkWebhookHostname: { method: "post", path: "/api/v1/system/addresses/webhook/check" },
  /** `POST /api/v1/github/app` */
  connectGithubApp: { method: "post", path: "/api/v1/github/app" },
  /** `PUT /api/v1/system/tailnet` */
  connectTailnet: { method: "put", path: "/api/v1/system/tailnet" },
  /** `PUT /api/v1/system/tailscale` */
  connectTailscale: { method: "put", path: "/api/v1/system/tailscale" },
  /** `POST /api/v1/applications` */
  createApplication: { method: "post", path: "/api/v1/applications" },
  /** `POST /api/v1/backup/repositories/{name}` */
  createBackupRepository: { method: "post", path: "/api/v1/backup/repositories/{name}" },
  /** `POST /api/v1/applications/{id}/environments` */
  createEnvironment: { method: "post", path: "/api/v1/applications/{id}/environments" },
  /** `POST /api/v1/applications/{id}/previews` */
  createPreview: { method: "post", path: "/api/v1/applications/{id}/previews" },
  /** `DELETE /api/v1/applications/{id}` */
  deleteApplication: { method: "delete", path: "/api/v1/applications/{id}" },
  /** `DELETE /api/v1/applications/{id}/secrets/{name}` */
  deleteApplicationSecret: { method: "delete", path: "/api/v1/applications/{id}/secrets/{name}" },
  /** `DELETE /api/v1/backup/repositories/{name}` */
  deleteBackupRepository: { method: "delete", path: "/api/v1/backup/repositories/{name}" },
  /** `DELETE /api/v1/system/build-machine` */
  deleteBuildMachine: { method: "delete", path: "/api/v1/system/build-machine" },
  /** `DELETE /api/v1/system/dns/providers/{name}` */
  deleteDnsProvider: { method: "delete", path: "/api/v1/system/dns/providers/{name}" },
  /** `DELETE /api/v1/environments/{id}` */
  deleteEnvironment: { method: "delete", path: "/api/v1/environments/{id}" },
  /** `DELETE /api/v1/environments/{id}/secrets/{name}` */
  deleteEnvironmentSecret: { method: "delete", path: "/api/v1/environments/{id}/secrets/{name}" },
  /** `DELETE /api/v1/notifications/destinations/{name}` */
  deleteNotificationDestination: { method: "delete", path: "/api/v1/notifications/destinations/{name}" },
  /** `DELETE /api/v1/previews/{id}` */
  deletePreview: { method: "delete", path: "/api/v1/previews/{id}" },
  /** `DELETE /api/v1/system/ssh-repositories/{repository}` */
  deleteSshRepository: { method: "delete", path: "/api/v1/system/ssh-repositories/{repository}" },
  /** `DELETE /api/v1/system/tailnet-services` */
  deleteTailnetServices: { method: "delete", path: "/api/v1/system/tailnet-services" },
  /** `DELETE /api/v1/system/telemetry/export` */
  deleteTelemetryExport: { method: "delete", path: "/api/v1/system/telemetry/export" },
  /** `DELETE /api/v1/volumes/{volume}` */
  deleteVolume: { method: "delete", path: "/api/v1/volumes/{volume}" },
  /** `POST /api/v1/environments/{id}/deploy` */
  deployEnvironment: { method: "post", path: "/api/v1/environments/{id}/deploy" },
  /** `POST /api/v1/applications/{id}/previews/local` */
  deployLocalPreview: { method: "post", path: "/api/v1/applications/{id}/previews/local" },
  /** `POST /api/v1/previews/{id}/deploy` */
  deployPreview: { method: "post", path: "/api/v1/previews/{id}/deploy" },
  /** `GET /api/v1/analytics/deployments` */
  deploymentAnalytics: { method: "get", path: "/api/v1/analytics/deployments" },
  /** `DELETE /api/v1/github/app/webhook` */
  disableGithubWebhook: { method: "delete", path: "/api/v1/github/app/webhook" },
  /** `DELETE /api/v1/github/app` */
  disconnectGithubApp: { method: "delete", path: "/api/v1/github/app" },
  /** `DELETE /api/v1/applications/{id}/repository` */
  disconnectManifestRepository: { method: "delete", path: "/api/v1/applications/{id}/repository" },
  /** `DELETE /api/v1/system/tailnet` */
  disconnectTailnet: { method: "delete", path: "/api/v1/system/tailnet" },
  /** `DELETE /api/v1/system/tailscale` */
  disconnectTailscale: { method: "delete", path: "/api/v1/system/tailscale" },
  /** `GET /api/v1/system/dns/providers` */
  dnsProviders: { method: "get", path: "/api/v1/system/dns/providers" },
  /** `GET /api/v1/applications/{id}/manifest` */
  downloadApplicationManifest: { method: "get", path: "/api/v1/applications/{id}/manifest" },
  /** `PUT /api/v1/github/app/webhook` */
  enableGithubWebhook: { method: "put", path: "/api/v1/github/app/webhook" },
  /** `GET /api/v1/environments/{id}/logs` */
  environmentLogs: { method: "get", path: "/api/v1/environments/{id}/logs" },
  /** `GET /api/v1/environments/{id}/secrets` */
  environmentSecrets: { method: "get", path: "/api/v1/environments/{id}/secrets" },
  /** `GET /api/v1/environments/{id}/status` */
  environmentStatus: { method: "get", path: "/api/v1/environments/{id}/status" },
  /** `GET /api/v1/environments/{id}/traffic` */
  environmentTraffic: { method: "get", path: "/api/v1/environments/{id}/traffic" },
  /** `GET /api/v1/environments/{id}/exec` */
  execEnvironmentCommand: { method: "get", path: "/api/v1/environments/{id}/exec" },
  /** `GET /api/v1/applications/{id}` */
  getApplication: { method: "get", path: "/api/v1/applications/{id}" },
  /** `GET /api/v1/environments/{id}/deployments/{deployment}` */
  getDeployment: { method: "get", path: "/api/v1/environments/{id}/deployments/{deployment}" },
  /** `GET /api/v1/diagnostics/{id}` */
  getDiagnostic: { method: "get", path: "/api/v1/diagnostics/{id}" },
  /** `GET /api/v1/environments/{id}` */
  getEnvironment: { method: "get", path: "/api/v1/environments/{id}" },
  /** `GET /api/v1/environments/{id}/detail` */
  getEnvironmentDetail: { method: "get", path: "/api/v1/environments/{id}/detail" },
  /** `GET /api/v1/operations/{id}` */
  getOperation: { method: "get", path: "/api/v1/operations/{id}" },
  /** `GET /api/v1/operations/{id}/timeline` */
  getOperationTimeline: { method: "get", path: "/api/v1/operations/{id}/timeline" },
  /** `GET /api/v1/overview` */
  getOverview: { method: "get", path: "/api/v1/overview" },
  /** `GET /api/v1/previews/{id}` */
  getPreview: { method: "get", path: "/api/v1/previews/{id}" },
  /** `GET /api/v1/volumes/{volume}` */
  getVolume: { method: "get", path: "/api/v1/volumes/{volume}" },
  /** `GET /api/v1/github` */
  github: { method: "get", path: "/api/v1/github" },
  /** `GET /api/v1/auth/accounts/{account}/hidden-setup-items` */
  hiddenSetupItems: { method: "get", path: "/api/v1/auth/accounts/{account}/hidden-setup-items" },
  /** `PUT /api/v1/auth/accounts/{account}/hidden-setup-items/{item}` */
  hideSetupItem: { method: "put", path: "/api/v1/auth/accounts/{account}/hidden-setup-items/{item}" },
  /** `POST /api/v1/auth/accounts/{account}/hidden-setup-items` */
  importSetupItems: { method: "post", path: "/api/v1/auth/accounts/{account}/hidden-setup-items" },
  /** `GET /api/v1/applications` */
  listApplications: { method: "get", path: "/api/v1/applications" },
  /** `GET /api/v1/audit` */
  listAudit: { method: "get", path: "/api/v1/audit" },
  /** `GET /api/v1/builds` */
  listBuilds: { method: "get", path: "/api/v1/builds" },
  /** `GET /api/v1/environments/{id}/deployments/{deployment}/attempts` */
  listDeploymentAttempts: { method: "get", path: "/api/v1/environments/{id}/deployments/{deployment}/attempts" },
  /** `GET /api/v1/environments/{id}/deployments` */
  listDeployments: { method: "get", path: "/api/v1/environments/{id}/deployments" },
  /** `GET /api/v1/environments/{id}/volumes` */
  listEnvironmentVolumes: { method: "get", path: "/api/v1/environments/{id}/volumes" },
  /** `GET /api/v1/events/kinds` */
  listEventKinds: { method: "get", path: "/api/v1/events/kinds" },
  /** `GET /api/v1/events` */
  listEvents: { method: "get", path: "/api/v1/events" },
  /** `GET /api/v1/applications/{id}/previews` */
  listPreviews: { method: "get", path: "/api/v1/applications/{id}/previews" },
  /** `GET /api/v1/applications/{id}/releases` */
  listReleases: { method: "get", path: "/api/v1/applications/{id}/releases" },
  /** `GET /api/v1/volumes` */
  listVolumes: { method: "get", path: "/api/v1/volumes" },
  /** `POST /api/v1/mcp` */
  mcp: { method: "post", path: "/api/v1/mcp" },
  /** `PUT /api/v1/system/addresses/dashboard` */
  moveDashboard: { method: "put", path: "/api/v1/system/addresses/dashboard" },
  /** `GET /api/v1/notifications/deliveries` */
  notificationDeliveries: { method: "get", path: "/api/v1/notifications/deliveries" },
  /** `GET /api/v1/notifications/destinations` */
  notificationDestinations: { method: "get", path: "/api/v1/notifications/destinations" },
  /** `GET /api/v1/openapi.json` */
  openApiDocument: { method: "get", path: "/api/v1/openapi.json" },
  /** `POST /api/v1/applications/plan` */
  planApplication: { method: "post", path: "/api/v1/applications/plan" },
  /** `POST /api/v1/environments/{id}/promote/plan` */
  planPromotion: { method: "post", path: "/api/v1/environments/{id}/promote/plan" },
  /** `POST /api/v1/environments/{id}/promote` */
  promoteEnvironment: { method: "post", path: "/api/v1/environments/{id}/promote" },
  /** `POST /api/v1/applications/{id}/previews/prune` */
  prunePreviews: { method: "post", path: "/api/v1/applications/{id}/previews/prune" },
  /** `GET /api/v1/system/public-dns` */
  publicDns: { method: "get", path: "/api/v1/system/public-dns" },
  /** `PUT /api/v1/applications/{id}/secrets/{name}` */
  putApplicationSecret: { method: "put", path: "/api/v1/applications/{id}/secrets/{name}" },
  /** `PUT /api/v1/system/build-machine` */
  putBuildMachine: { method: "put", path: "/api/v1/system/build-machine" },
  /** `PUT /api/v1/system/dns/providers/{name}` */
  putDnsProvider: { method: "put", path: "/api/v1/system/dns/providers/{name}" },
  /** `PUT /api/v1/notifications/destinations/{name}` */
  putNotificationDestination: { method: "put", path: "/api/v1/notifications/destinations/{name}" },
  /** `PUT /api/v1/system/settings/{key}` */
  putSetting: { method: "put", path: "/api/v1/system/settings/{key}" },
  /** `PUT /api/v1/system/ssh-repositories/{repository}` */
  putSshRepository: { method: "put", path: "/api/v1/system/ssh-repositories/{repository}" },
  /** `PUT /api/v1/system/tailnet-services` */
  putTailnetServices: { method: "put", path: "/api/v1/system/tailnet-services" },
  /** `PUT /api/v1/system/telemetry/export` */
  putTelemetryExport: { method: "put", path: "/api/v1/system/telemetry/export" },
  /** `POST /api/v1/environments/{id}/reconcile` */
  reconcileEnvironment: { method: "post", path: "/api/v1/environments/{id}/reconcile" },
  /** `POST /api/v1/system/secrets/recover-key` */
  recoverSecretKey: { method: "post", path: "/api/v1/system/secrets/recover-key" },
  /** `POST /api/v1/system/dns/refresh` */
  refreshDns: { method: "post", path: "/api/v1/system/dns/refresh" },
  /** `POST /api/v1/environments/{id}/secrets/{name}/regenerate` */
  regenerateEnvironmentSecret: { method: "post", path: "/api/v1/environments/{id}/secrets/{name}/regenerate" },
  /** `DELETE /api/v1/applications/{id}/services/{service}` */
  removeApplicationService: { method: "delete", path: "/api/v1/applications/{id}/services/{service}" },
  /** `DELETE /api/v1/applications/{id}/volumes/{volume}` */
  removeApplicationVolume: { method: "delete", path: "/api/v1/applications/{id}/volumes/{volume}" },
  /** `DELETE /api/v1/system/addresses/mcp` */
  removeMcpHostname: { method: "delete", path: "/api/v1/system/addresses/mcp" },
  /** `DELETE /api/v1/applications/{id}/services/{service}/environment/{key}` */
  removeServiceEnvironmentEntry: { method: "delete", path: "/api/v1/applications/{id}/services/{service}/environment/{key}" },
  /** `DELETE /api/v1/applications/{id}/services/{service}/file` */
  removeServiceFile: { method: "delete", path: "/api/v1/applications/{id}/services/{service}/file" },
  /** `DELETE /api/v1/applications/{id}/services/{service}/mount` */
  removeServiceMount: { method: "delete", path: "/api/v1/applications/{id}/services/{service}/mount" },
  /** `DELETE /api/v1/system/addresses/webhook` */
  removeWebhookHostname: { method: "delete", path: "/api/v1/system/addresses/webhook" },
  /** `POST /api/v1/environments/{id}/rename` */
  renameEnvironment: { method: "post", path: "/api/v1/environments/{id}/rename" },
  /** `DELETE /api/v1/system/acme` */
  resetAcmeAccount: { method: "delete", path: "/api/v1/system/acme" },
  /** `DELETE /api/v1/system/public-dns/addresses` */
  resetPublicAddresses: { method: "delete", path: "/api/v1/system/public-dns/addresses" },
  /** `DELETE /api/v1/system/settings/{key}` */
  resetSetting: { method: "delete", path: "/api/v1/system/settings/{key}" },
  /** `POST /api/v1/system/updates/restore` */
  restoreBackup: { method: "post", path: "/api/v1/system/updates/restore" },
  /** `POST /api/v1/environments/{id}/restore` */
  restoreDeployment: { method: "post", path: "/api/v1/environments/{id}/restore" },
  /** `POST /api/v1/previews/{id}/restore` */
  restorePreviewDeployment: { method: "post", path: "/api/v1/previews/{id}/restore" },
  /** `POST /api/v1/notifications/deliveries/{id}/retry` */
  retryNotificationDelivery: { method: "post", path: "/api/v1/notifications/deliveries/{id}/retry" },
  /** `POST /api/v1/system/addresses/dashboard/rollback` */
  rollBackDashboardMove: { method: "post", path: "/api/v1/system/addresses/dashboard/rollback" },
  /** `POST /api/v1/system/updates/rollback` */
  rollbackUpdate: { method: "post", path: "/api/v1/system/updates/rollback" },
  /** `POST /api/v1/system/ssh-hosts/{host}/scan` */
  scanSshHost: { method: "post", path: "/api/v1/system/ssh-hosts/{host}/scan" },
  /** `PUT /api/v1/system/acme` */
  setAcmeAccount: { method: "put", path: "/api/v1/system/acme" },
  /** `PUT /api/v1/applications/{id}/exports` */
  setApplicationExports: { method: "put", path: "/api/v1/applications/{id}/exports" },
  /** `PUT /api/v1/applications/{id}/generated-secrets` */
  setApplicationGeneratedSecrets: { method: "put", path: "/api/v1/applications/{id}/generated-secrets" },
  /** `PUT /api/v1/applications/{id}/imports` */
  setApplicationImports: { method: "put", path: "/api/v1/applications/{id}/imports" },
  /** `PUT /api/v1/applications/{id}/jobs` */
  setApplicationJobs: { method: "put", path: "/api/v1/applications/{id}/jobs" },
  /** `PUT /api/v1/applications/{id}/name` */
  setApplicationName: { method: "put", path: "/api/v1/applications/{id}/name" },
  /** `PUT /api/v1/applications/{id}/routes` */
  setApplicationRoutes: { method: "put", path: "/api/v1/applications/{id}/routes" },
  /** `PUT /api/v1/applications/{id}/variables` */
  setApplicationVariables: { method: "put", path: "/api/v1/applications/{id}/variables" },
  /** `PUT /api/v1/applications/{id}/volumes` */
  setApplicationVolumes: { method: "put", path: "/api/v1/applications/{id}/volumes" },
  /** `PUT /api/v1/environments/{id}/branch` */
  setEnvironmentBranch: { method: "put", path: "/api/v1/environments/{id}/branch" },
  /** `PUT /api/v1/applications/{id}/environments/{environment}/rollback` */
  setEnvironmentRollback: { method: "put", path: "/api/v1/applications/{id}/environments/{environment}/rollback" },
  /** `PUT /api/v1/environments/{id}/source` */
  setEnvironmentSource: { method: "put", path: "/api/v1/environments/{id}/source" },
  /** `PUT /api/v1/environments/{id}/sync` */
  setEnvironmentSync: { method: "put", path: "/api/v1/environments/{id}/sync" },
  /** `PUT /api/v1/environments/{id}/telemetry` */
  setEnvironmentTelemetry: { method: "put", path: "/api/v1/environments/{id}/telemetry" },
  /** `PUT /api/v1/applications/{id}/environments/{environment}/visibility` */
  setEnvironmentVisibility: { method: "put", path: "/api/v1/applications/{id}/environments/{environment}/visibility" },
  /** `PUT /api/v1/applications/{id}/repository` */
  setManifestRepository: { method: "put", path: "/api/v1/applications/{id}/repository" },
  /** `PUT /api/v1/applications/{id}/repository/path` */
  setManifestRepositoryPath: { method: "put", path: "/api/v1/applications/{id}/repository/path" },
  /** `PUT /api/v1/applications/{id}/repository/sync` */
  setManifestRepositorySync: { method: "put", path: "/api/v1/applications/{id}/repository/sync" },
  /** `PUT /api/v1/applications/{id}/repository/url` */
  setManifestRepositoryUrl: { method: "put", path: "/api/v1/applications/{id}/repository/url" },
  /** `PUT /api/v1/system/addresses/mcp` */
  setMcpHostname: { method: "put", path: "/api/v1/system/addresses/mcp" },
  /** `PUT /api/v1/system/public-dns/addresses` */
  setPublicAddresses: { method: "put", path: "/api/v1/system/public-dns/addresses" },
  /** `PUT /api/v1/applications/{id}/secrets/{name}/access` */
  setSecretAccess: { method: "put", path: "/api/v1/applications/{id}/secrets/{name}/access" },
  /** `PUT /api/v1/applications/{id}/services/{service}/arguments` */
  setServiceArguments: { method: "put", path: "/api/v1/applications/{id}/services/{service}/arguments" },
  /** `PUT /api/v1/applications/{id}/services/{service}/command` */
  setServiceCommand: { method: "put", path: "/api/v1/applications/{id}/services/{service}/command" },
  /** `PUT /api/v1/applications/{id}/services/{service}/source/git/context` */
  setServiceContext: { method: "put", path: "/api/v1/applications/{id}/services/{service}/source/git/context" },
  /** `PUT /api/v1/applications/{id}/services/{service}/resources/cpu` */
  setServiceCpu: { method: "put", path: "/api/v1/applications/{id}/services/{service}/resources/cpu" },
  /** `PUT /api/v1/applications/{id}/services/{service}/depends-on` */
  setServiceDependsOn: { method: "put", path: "/api/v1/applications/{id}/services/{service}/depends-on" },
  /** `PUT /api/v1/applications/{id}/services/{service}/source/git/dockerfile` */
  setServiceDockerfile: { method: "put", path: "/api/v1/applications/{id}/services/{service}/source/git/dockerfile" },
  /** `PUT /api/v1/applications/{id}/services/{service}/environment` */
  setServiceEnvironment: { method: "put", path: "/api/v1/applications/{id}/services/{service}/environment" },
  /** `PUT /api/v1/applications/{id}/services/{service}/environment/{key}` */
  setServiceEnvironmentEntry: { method: "put", path: "/api/v1/applications/{id}/services/{service}/environment/{key}" },
  /** `PUT /api/v1/applications/{id}/services/{service}/file` */
  setServiceFile: { method: "put", path: "/api/v1/applications/{id}/services/{service}/file" },
  /** `PUT /api/v1/applications/{id}/services/{service}/files` */
  setServiceFiles: { method: "put", path: "/api/v1/applications/{id}/services/{service}/files" },
  /** `PUT /api/v1/applications/{id}/services/{service}/general` */
  setServiceGeneral: { method: "put", path: "/api/v1/applications/{id}/services/{service}/general" },
  /** `PUT /api/v1/applications/{id}/services/{service}/source/git/branch` */
  setServiceGitBranch: { method: "put", path: "/api/v1/applications/{id}/services/{service}/source/git/branch" },
  /** `PUT /api/v1/applications/{id}/services/{service}/source/git/commit` */
  setServiceGitCommit: { method: "put", path: "/api/v1/applications/{id}/services/{service}/source/git/commit" },
  /** `PUT /api/v1/applications/{id}/services/{service}/source/git/url` */
  setServiceGitUrl: { method: "put", path: "/api/v1/applications/{id}/services/{service}/source/git/url" },
  /** `PUT /api/v1/applications/{id}/services/{service}/healthcheck/command` */
  setServiceHealthCommand: { method: "put", path: "/api/v1/applications/{id}/services/{service}/healthcheck/command" },
  /** `PUT /api/v1/applications/{id}/services/{service}/healthcheck/interval` */
  setServiceHealthInterval: { method: "put", path: "/api/v1/applications/{id}/services/{service}/healthcheck/interval" },
  /** `PUT /api/v1/applications/{id}/services/{service}/healthcheck/path` */
  setServiceHealthPath: { method: "put", path: "/api/v1/applications/{id}/services/{service}/healthcheck/path" },
  /** `PUT /api/v1/applications/{id}/services/{service}/healthcheck/port` */
  setServiceHealthPort: { method: "put", path: "/api/v1/applications/{id}/services/{service}/healthcheck/port" },
  /** `PUT /api/v1/applications/{id}/services/{service}/healthcheck/retries` */
  setServiceHealthRetries: { method: "put", path: "/api/v1/applications/{id}/services/{service}/healthcheck/retries" },
  /** `PUT /api/v1/applications/{id}/services/{service}/healthcheck/start-period` */
  setServiceHealthStartPeriod: { method: "put", path: "/api/v1/applications/{id}/services/{service}/healthcheck/start-period" },
  /** `PUT /api/v1/applications/{id}/services/{service}/healthcheck/timeout` */
  setServiceHealthTimeout: { method: "put", path: "/api/v1/applications/{id}/services/{service}/healthcheck/timeout" },
  /** `PUT /api/v1/applications/{id}/services/{service}/healthcheck` */
  setServiceHealthcheck: { method: "put", path: "/api/v1/applications/{id}/services/{service}/healthcheck" },
  /** `PUT /api/v1/applications/{id}/services/{service}/source/image` */
  setServiceImage: { method: "put", path: "/api/v1/applications/{id}/services/{service}/source/image" },
  /** `PUT /api/v1/applications/{id}/services/{service}/resources/memory` */
  setServiceMemory: { method: "put", path: "/api/v1/applications/{id}/services/{service}/resources/memory" },
  /** `PUT /api/v1/applications/{id}/services/{service}/mount` */
  setServiceMount: { method: "put", path: "/api/v1/applications/{id}/services/{service}/mount" },
  /** `PUT /api/v1/applications/{id}/services/{service}/mounts` */
  setServiceMounts: { method: "put", path: "/api/v1/applications/{id}/services/{service}/mounts" },
  /** `PUT /api/v1/applications/{id}/services/{service}/name` */
  setServiceName: { method: "put", path: "/api/v1/applications/{id}/services/{service}/name" },
  /** `PUT /api/v1/applications/{id}/services/{service}/process` */
  setServiceProcess: { method: "put", path: "/api/v1/applications/{id}/services/{service}/process" },
  /** `PUT /api/v1/applications/{id}/services/{service}/receives-telemetry` */
  setServiceReceivesTelemetry: { method: "put", path: "/api/v1/applications/{id}/services/{service}/receives-telemetry" },
  /** `PUT /api/v1/applications/{id}/services/{service}/replicas` */
  setServiceReplicas: { method: "put", path: "/api/v1/applications/{id}/services/{service}/replicas" },
  /** `PUT /api/v1/applications/{id}/services/{service}/resources` */
  setServiceResources: { method: "put", path: "/api/v1/applications/{id}/services/{service}/resources" },
  /** `PUT /api/v1/applications/{id}/services/{service}/rollout` */
  setServiceRollout: { method: "put", path: "/api/v1/applications/{id}/services/{service}/rollout" },
  /** `PUT /api/v1/applications/{id}/services/{service}/secrets` */
  setServiceSecrets: { method: "put", path: "/api/v1/applications/{id}/services/{service}/secrets" },
  /** `PUT /api/v1/applications/{id}/services/{service}/security` */
  setServiceSecurity: { method: "put", path: "/api/v1/applications/{id}/services/{service}/security" },
  /** `PUT /api/v1/applications/{id}/services/{service}/source` */
  setServiceSource: { method: "put", path: "/api/v1/applications/{id}/services/{service}/source" },
  /** `PUT /api/v1/system/addresses/webhook` */
  setWebhookHostname: { method: "put", path: "/api/v1/system/addresses/webhook" },
  /** `GET /api/v1/system/settings` */
  settings: { method: "get", path: "/api/v1/system/settings" },
  /** `POST /api/v1/setup/advance` */
  setupAdvance: { method: "post", path: "/api/v1/setup/advance" },
  /** `POST /api/v1/setup/tunnel` */
  setupChangeTunnel: { method: "post", path: "/api/v1/setup/tunnel" },
  /** `PUT /api/v1/setup/tailnet` */
  setupConnectTailnet: { method: "put", path: "/api/v1/setup/tailnet" },
  /** `DELETE /api/v1/setup/dns/providers/{name}` */
  setupDeleteDnsProvider: { method: "delete", path: "/api/v1/setup/dns/providers/{name}" },
  /** `DELETE /api/v1/setup/tailnet` */
  setupDisconnectTailnet: { method: "delete", path: "/api/v1/setup/tailnet" },
  /** `POST /api/v1/setup/plan` */
  setupPlan: { method: "post", path: "/api/v1/setup/plan" },
  /** `PUT /api/v1/setup/dns/providers/{name}` */
  setupPutDnsProvider: { method: "put", path: "/api/v1/setup/dns/providers/{name}" },
  /** `POST /api/v1/setup/dns/refresh` */
  setupRefreshDns: { method: "post", path: "/api/v1/setup/dns/refresh" },
  /** `PUT /api/v1/setup/routes` */
  setupSetRoutes: { method: "put", path: "/api/v1/setup/routes" },
  /** `POST /api/v1/setup/session` */
  setupStartSession: { method: "post", path: "/api/v1/setup/session" },
  /** `GET /api/v1/setup` */
  setupStatus: { method: "get", path: "/api/v1/setup" },
  /** `GET /api/v1/setup/tunnel/accounts/{provider}` */
  setupTunnelAccounts: { method: "get", path: "/api/v1/setup/tunnel/accounts/{provider}" },
  /** `DELETE /api/v1/auth/accounts/{account}/hidden-setup-items` */
  showSetupItems: { method: "delete", path: "/api/v1/auth/accounts/{account}/hidden-setup-items" },
  /** `GET /api/v1/system/ssh-repositories` */
  sshRepositories: { method: "get", path: "/api/v1/system/ssh-repositories" },
  /** `POST /api/v1/environments/{id}/start` */
  startEnvironment: { method: "post", path: "/api/v1/environments/{id}/start" },
  /** `POST /api/v1/github/app/form` */
  startGithubApp: { method: "post", path: "/api/v1/github/app/form" },
  /** `POST /api/v1/environments/{id}/stop` */
  stopEnvironment: { method: "post", path: "/api/v1/environments/{id}/stop" },
  /** `GET /api/v1/environments/{id}/logs/stream` */
  streamEnvironmentLogs: { method: "get", path: "/api/v1/environments/{id}/logs/stream" },
  /** `GET /api/v1/events/stream` */
  streamEvents: { method: "get", path: "/api/v1/events/stream" },
  /** `GET /api/v1/operations/{id}/timeline/stream` */
  streamOperationTimeline: { method: "get", path: "/api/v1/operations/{id}/timeline/stream" },
  /** `GET /api/v1/system/checks` */
  systemChecks: { method: "get", path: "/api/v1/system/checks" },
  /** `GET /api/v1/system/configuration` */
  systemConfiguration: { method: "get", path: "/api/v1/system/configuration" },
  /** `GET /api/v1/system/readiness` */
  systemReadiness: { method: "get", path: "/api/v1/system/readiness" },
  /** `GET /api/v1/system/resources` */
  systemResources: { method: "get", path: "/api/v1/system/resources" },
  /** `GET /api/v1/system/status` */
  systemStatus: { method: "get", path: "/api/v1/system/status" },
  /** `GET /api/v1/system/tailnet` */
  tailnet: { method: "get", path: "/api/v1/system/tailnet" },
  /** `GET /api/v1/system/tailnet-services` */
  tailnetServices: { method: "get", path: "/api/v1/system/tailnet-services" },
  /** `GET /api/v1/system/tailscale` */
  tailscale: { method: "get", path: "/api/v1/system/tailscale" },
  /** `GET /api/v1/system/telemetry/export` */
  telemetryExport: { method: "get", path: "/api/v1/system/telemetry/export" },
  /** `POST /api/v1/notifications/destinations/{name}/test` */
  testNotificationDestination: { method: "post", path: "/api/v1/notifications/destinations/{name}/test" },
  /** `POST /api/v1/system/telemetry/export/test` */
  testTelemetryExport: { method: "post", path: "/api/v1/system/telemetry/export/test" },
  /** `GET /api/v1/system/tunnel/accounts/{provider}` */
  tunnelAccounts: { method: "get", path: "/api/v1/system/tunnel/accounts/{provider}" },
  /** `GET /api/v1/system/tunnel` */
  tunnelState: { method: "get", path: "/api/v1/system/tunnel" },
  /** `GET /api/v1/system/updates` */
  updateStatus: { method: "get", path: "/api/v1/system/updates" },
  /** `GET /api/v1/audit/verify` */
  verifyAudit: { method: "get", path: "/api/v1/audit/verify" },
} as const;
