# Exporting telemetry

Send traces, metrics and logs to one or more collectors. Choose where
you want to read them.

| Where the collector runs | How to connect it | How to stop |
| --- | --- | --- |
| An existing endpoint the host can reach | Set the endpoint in the [dashboard](#set-the-collector-from-the-dashboard) or [configuration file](#set-the-collector-in-the-configuration-file) | [Remove the endpoint](#stop-export-to-an-external-collector) |
| A service in this installation | [Grant its environment access](#receive-telemetry-in-an-application) | Stop the environment if the collector needs the socket, then revoke telemetry |
| You still need a collector | [Deploy the example Grafana stack](observability-stack.md) | [Disconnect the example](observability-stack.md#disconnect-the-example) |

Check [what piqueld sends](#what-piqueld-sends) before connecting a receiver.
Container output can include data from other applications.

## Before you start

You need a collector that receives OTLP over gRPC, such as the OpenTelemetry
Collector or Grafana Alloy, either:

- reachable from the piqueld host, which this page sets up; or
- deployed as a piqueld application, which then
  [receives telemetry directly](#receive-telemetry-in-an-application). The
  [observability stack](observability-stack.md) is a ready-made one.

Setting the collector needs the `settings:manage` permission. You can set it
from the dashboard or `piquelctl` without a restart, or in the daemon's
configuration on the host, which then takes the place of the saved one.

## Set the collector from iPhone

From **Administration → Connections → Network**, expand **Telemetry
collector**. Enter the OTLP gRPC address. To add or replace headers,
choose **Replace** and enter one `name: value` pair per field. Use **Add
header** for another. You can only **Keep** saved headers at the same
endpoint.

Check the destination before tapping **Test and save**. The test sends
one log record. If it succeeds, export starts immediately. **Send test**
checks the active collector. **Remove saved collector** stops export to
the saved endpoint. A collector set in the configuration file stays active.

## Set the collector from the dashboard

1. Open **Settings**, then **Connections**, and find the **Telemetry
   collector** card.
2. Select **Set collector**, enter the collector's endpoint, and, if it needs
   a token, its headers: gRPC metadata, one `name: value` per line, such as
   `authorization: Bearer <token>`.
3. Select **Save**. piqueld sends the collector a test log record first, and
   saves nothing if it's refused. Export starts at once.

piqueld encrypts the headers and never shows them again. Leave **Headers**
empty to keep them for the same endpoint. Before changing endpoints, enter
new headers or select **Remove the saved headers**. **Send test** sends
another test record. **Remove** stops export to that collector.

![The Telemetry collector card shows the saved endpoint, whether headers are set, and buttons to change, test or remove the collector](../../images/operations/telemetry-collector.png)

With `piquelctl`, give the headers in a file:

```console
piquelctl telemetry set --endpoint https://otel.example.com:4317 --headers-file ./otlp-headers
piquelctl telemetry test
piquelctl telemetry remove
```

`--no-headers` removes the saved headers. While the configuration file sets
`[telemetry] endpoint`, the collector can't be changed here. A collector
saved earlier stays unused until you remove it from the file, or delete it
with **Delete saved** or `piquelctl telemetry remove`.

## Set the collector in the configuration file

1. If the collector needs a token, save it as gRPC metadata, one `name: value`
   per line, in a file only root can read, such as `/etc/piqueld/otlp-headers`:

   ```text
   authorization: Bearer <token>
   ```

2. Set the collector's address in the daemon's configuration. Give its port:
   without one, it's 443 for `https://` and 80 for `http://`, not the usual
   4317. On NixOS, where the module hands the headers file to the daemon:

   ```nix
   services.piqueld.settings.telemetry = {
     endpoint = "https://otel.example.com:4317";
     headers_file = config.age.secrets.otlp-headers.path; # optional
   };
   ```

   In `config.toml`, without a token, set only `endpoint`. With one, pass
   the file to the service by adding to its unit's `[Service]` section:

   ```ini
   LoadCredential=otlp-headers:/etc/piqueld/otlp-headers
   ```

   Then refer to it by that name:

   ```toml
   [telemetry]
   endpoint = "https://otel.example.com:4317"
   headers_file = "otlp-headers"
   ```

   The [endpoint](../reference/configuration-settings.md#telemetryendpoint) is `https://`, `http://`, or a
   Unix socket such as `unix:///run/otel/otlp.sock`. `http://` isn't encrypted: use it only on
   the host or a private network. The endpoint can't contain credentials, a
   path or a query.

3. Restart the daemon, which only reads its configuration when it starts. On
   NixOS, `sudo nixos-rebuild switch` restarts it. Elsewhere, reload the edited
   unit first:

   ```console
   sudo systemctl daemon-reload
   sudo systemctl restart piqueld
   ```

## Stop export to an external collector

On **Settings** → **Connections** → **Telemetry collector**, select
**Remove** for a saved endpoint. If the file sets the endpoint, check
for **Delete saved** first. An older saved collector becomes active
again when you remove the file setting and restart piqueld. Delete the
saved collector too if you want neither destination.

If the file sets the endpoint, remove both `endpoint` and any
`headers_file` from `[telemetry]`. Leaving `headers_file` on its own
prevents the daemon from starting.

- On NixOS, make the change in `services.piqueld.settings.telemetry` and
  run `sudo nixos-rebuild switch`.
- On other systems, remove any `LoadCredential=` line you added for the
  collector, run `sudo systemctl daemon-reload`, then `sudo systemctl restart piqueld`.

Check **Daemon status** → **Telemetry export**. Applications with a
telemetry grant can still receive data.

## Choose whether to export container telemetry

By default, piqueld also exports the output and resource usage of every container it runs.
To export only its own telemetry, turn off **Export containers' output and
usage** under **Settings → General → Telemetry**, or run:

```console
piquelctl settings set telemetry.containers false
```

Collection stops within seconds. Destinations can still receive container
records already queued for delivery. Turning collection back on starts from
the present.

To pin export off in TOML, set [`containers = false`](../reference/configuration-settings.md#telemetrycontainers)
under either `[telemetry]` or `[settings.telemetry]`. On NixOS, use either
`services.piqueld.settings.telemetry.containers` or
`services.piqueld.daemonSettings.telemetry.containers`. Choose only one path.
Both `true` and `false` pin the setting.

To make the setting editable again, remove the TOML entry and restart
piqueld. On NixOS, remove the option and run `sudo nixos-rebuild switch` to
regenerate and activate the configuration.

## Check that it works

The **Telemetry export** card on the dashboard's **Daemon status** page shows
where telemetry goes, whether the collector is connected, when the last
export succeeded, and how many records were dropped.

With `piquelctl`, the `Telemetry` line of `piquelctl status` shows the same:

```console
piquelctl status
```

If the collector refuses exports for a minute, piqueld records a
`telemetry_export_failed` diagnostic. If that lasts two minutes, it's sent to
the `daemon_failures` [notification](notifications.md) category, or to
`service_degradation` for a receiving application. Exports never slow down deployments
or the API: when the collector can't keep up, records are dropped.

## Receive telemetry in an application

A collector deployed as a piqueld application can receive the daemon's
telemetry over a Unix socket that piqueld mounts into it, without publishing
any port.

> **Warning:** the receiving application sees the telemetry of every
> application, including every line their containers print, their failures,
> and the daemon's own logs. Grant it only to an application whose deployers
> you would trust to read every application's logs.

1. Mark the collector's service as the one that
   [receives telemetry](../reference/manifest-settings.md#specservicesreceives_telemetry).
   An application can have one, with one replica. On the service's **Security**
   tab, select **Show** beside **Telemetry**. Tick **Receive telemetry**
   and select **Save changes**. With `piquelctl`, run
   `piquelctl app service telemetry <app> collector on`. In the manifest:

   ```toml
   [[spec.services]]
   name = "collector"
   receives_telemetry = true

   [spec.services.source]
   type = "image"
   image = "otel/opentelemetry-collector-contrib:0.163.2"
   ```

2. Make the collector listen on `/run/piqueld/telemetry/otlp.sock`, and use
   that receiver in its pipelines. This minimal configuration prints what it
   receives; replace `debug` with the exporters you use:

   ```yaml
   receivers:
     otlp:
       protocols:
         grpc:
           endpoint: /run/piqueld/telemetry/otlp.sock
           transport: unix
   exporters:
     debug:
   service:
     pipelines:
       traces: { receivers: [otlp], exporters: [debug] }
       metrics: { receivers: [otlp], exporters: [debug] }
       logs: { receivers: [otlp], exporters: [debug] }
   ```

   Mount it as a file at the path your collector reads, such as
   `/etc/otelcol-contrib/config.yaml` for the OpenTelemetry Collector's
   contrib image. On the service's **Configuration** tab, select **Show** on
   **Files**. You can also mount it with
   [`piquelctl app file add`](../reference/cli-commands.md#piquelctl-app-file-add),
   or as a [file](../reference/manifest.md#files) in the manifest.

3. If you wrote a manifest, save it:

   ```console
   piquelctl app apply --file collector.toml
   ```

4. Grant the environment telemetry, before deploying it, so the collector
   finds its socket's directory when it starts. This needs the
   `telemetry:grant` permission. An account with `admin` on every application
   has it, and it can be granted on its own; no preset includes it.

   In the dashboard, select **Grant telemetry** on the environment's
   **Settings** tab:

   ![The Telemetry card of the collector's production environment, which says Not granted, with a Grant telemetry button](../../images/operations/telemetry-grant.png)

   With `piquelctl`:

   ```console
   piquelctl env telemetry <app> production on
   ```

5. Deploy it: select **Deploy** on the environment's page, or run:

   ```console
   piquelctl env deploy <app> production --yes
   ```

piqueld mounts the socket's directory into the service and starts exporting.
The **Telemetry** card on the environment's **Settings** tab and
`piquelctl env show <app> production` show
whether the daemon is connected. **Revoke telemetry**, or
`piquelctl env telemetry <app> production off`, stops it at once, and removes
the mount within seconds, which restarts the service.

Without an `endpoint`, the containers' telemetry goes to granted receivers
only. A receiving service's own output never goes back to receivers.

While granted, the receiving service runs as the daemon's user, so that the
daemon can connect to its socket. Previews are never granted telemetry.

## What piqueld sends

Every record from the daemon carries `service.name = piqueld`,
`service.version`, and `service.instance.id`, the installation's ID.

**Traces.** Each deployment and other operation is a trace, with a span for
each attempt and each step, such as `building_git`, `run_job`,
`ensure_service` or `wait_for_service`. Spans carry the application, the
environment and the failure code as `error.type`. API requests are spans too,
named after their method and route, such as `GET /api/v1/environments/{id}`.

**Metrics**, every 30 seconds:

| Metric | Labels | Meaning |
| --- | --- | --- |
| `piqueld.deployments` | `application`, `environment`, `outcome` | Finished deployment attempts: `succeeded`, `failed`, `cancelled`, `superseded` |
| `piqueld.deployment.duration` | same | Their duration in seconds |
| `piqueld.builds`, `piqueld.build.duration` | `application`, `environment`, `outcome` | Finished builds (`succeeded`, `failed`, `unknown`) and their duration |
| `piqueld.operations` | `state` (`running`, `queued`) | Operations waiting or running |
| `piqueld.service.replicas` | `application`, `environment`, `service`, `state` (`desired`, `running`, `healthy`) | Replicas of every deployed service |
| `http.server.request.duration` | `http.request.method`, `http.route`, `http.response.status_code` | API latency in seconds |
| `piqueld.access.denials` | | API requests refused for a missing credential or permission |
| `piqueld.database.size` | `file` (`database`, `wal`) | The database's size in bytes |
| `piqueld.notification.deliveries` | `state` (`pending`, `failed`) | Notifications waiting or failed |
| `piqueld.queue.oldest.age` | `queue` (`operations`, `deliveries`) | How long the oldest queued operation, or the oldest notification awaiting a retry, has waited, in seconds; absent while none waits |
| `piqueld.database.write.waiting` | | Database writes waiting for their turn, since the daemon writes one at a time |
| `piqueld.database.write.waits`, `piqueld.database.write.wait_time` | | Writes that had to wait for their turn since the daemon started, and how long they waited in all, in seconds |
| `piqueld.uptime`, `process.memory.usage`, `process.cpu.time`, `process.cpu.utilization`, `piqueld.disk.available`, `piqueld.events`, `piqueld.diagnostics`, `piqueld.build_output.size` | | The rest of what the **Daemon status** page shows |

Prometheus translates the names, such as `piqueld_deployments_total`.
piqueld doesn't serve a Prometheus scrape endpoint, but Prometheus 3 receives
OTLP itself, over HTTP with `--web.enable-otlp-receiver`.

**Logs.** The daemon's own logs, at the level `RUST_LOG` selects,
[with one exception](../reference/configuration.md#logs), and every history
event. Failures are `WARN`, everything else `INFO`.

**Container logs.** Every line a container prints, with `log.iostream` set to
`stdout` or `stderr`. piqueld doesn't guess a severity from the text. Lines
longer than 16 KiB are cut. Each container can send 200 lines a second, in
bursts of up to 2,000, and piqueld drops lines beyond that. After a restart, piqueld picks up where it
left off, as long as Docker still has the lines.

**Container metrics**, every 30 seconds:

| Metric | Labels | Meaning |
| --- | --- | --- |
| `container.cpu.time` | | CPU time used, in seconds |
| `container.cpu.usage` | | CPUs used since the previous poll; 1 is one full core |
| `container.memory.usage` | | Memory used, page cache included, in bytes |
| `container.memory.usage.limit` | | Its memory limit, or the host's memory without one |
| `container.network.io` | `network.interface.name`, `network.io.direction` | Network bytes received and sent |
| `container.disk.io` | `disk.io.direction` | Bytes read and written |

Each container's records say which container they're about:

| Attribute | Value |
| --- | --- |
| `service.name` | The service or job name; `piqueld-gateway`, `piqueld-tailscale` or `piqueld-cloudflared` for piqueld's ingress containers |
| `piqueld.workload` | `service`, `job`, or `infrastructure` |
| `piqueld.application`, `piqueld.environment`, `piqueld.environment.id` | Its environment, for services and jobs |
| `piqueld.preview` | The preview's slug, for previews |
| `container.id`, `container.name` | The Docker container |
| `piqueld.task.id` | The Swarm task, for services and jobs |

## Troubleshooting

- **The saved collector could not be loaded.** Check the daemon logs and
  [secret key](../reference/configuration.md#secret-storage). If the key is
  missing or wrong, restore it and restart piqueld. Saving new headers also
  needs a working key. If the collector accepts exports without headers,
  select **Remove the saved headers** or pass `--no-headers` to
  `piquelctl telemetry set`. If you can't restore the key, read about
  [lost-key recovery](../reference/configuration.md#recovering-from-a-lost-key)
  before discarding encrypted values.
- **Nothing arrives.** Check the `Telemetry` line of `piquelctl status`. If it
  says the collector is failing, check that the host can reach the endpoint,
  and the token in the headers file.
- **The receiving collector keeps restarting.** Its environment probably isn't
  granted telemetry, so the socket's directory is missing. Deploying it warns
  with `telemetry_not_granted` in that case.
- **Records are dropped.** The collector is too slow or unreachable. piqueld
  never waits for it, so it drops what it can't send.
