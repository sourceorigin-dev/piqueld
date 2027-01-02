# Notifications

Get a message in Slack, Discord or your own JSON receiver when a deployment
fails, a service degrades, or someone gains administrator access.

Start with [one destination](#add-a-destination) and
[choose which events to send](#choose-what-it-receives). If a message
doesn't arrive, [look up the delivery](#read-the-delivery-history)
before sending it again. [Remove the destination](#change-or-remove-a-destination)
when it's no longer needed.

For a record of who made a change, [read the audit trail](audit.md#read-it).
For request counts, [inspect traffic](traffic.md). For logs and traces
outside piqueld, [export telemetry](telemetry.md) to a collector such as
the one in the [observability stack](observability-stack.md).

## Before you start

- You need the `notifications:manage` permission to add and change
  destinations. Seeing them needs it or `system:read`. Reading the delivery
  history needs `system:read`, and retrying a delivery `system:operate`.
  Administrators have all three; see
  [permissions](../accounts/permissions.md).
- For Slack, [create an incoming webhook](https://docs.slack.dev/messaging/sending-messages-using-incoming-webhooks/)
  for the channel that should receive alerts. For Discord, create a channel
  webhook. You can also use your own JSON endpoint. The URL must use HTTPS
  except on `localhost` or a loopback IP address.
- Run the `piquelctl` commands on the host, or on any machine where
  `piquelctl` is [signed in](../getting-started/first-account.md#sign-piquelctl-in).

## Add a destination

The webhook URL is a credential: anyone who has it can post to your channel.
piqueld never shows it again. It encrypts URLs you save through the
dashboard, iPhone app, CLI or API. A URL read from a credential file stays in memory.

Destinations belong to the whole installation, not to an application, so the
manifest can't set them. Use the dashboard, iPhone app or `piquelctl`, or
[declare them in the configuration file](#declare-destinations-in-the-configuration-file).

In the dashboard:

1. On the **Notifications** page, select **Add destination**.
2. Enter a **Name**, such as `ops`. Choose **Slack webhook**, **Discord
   webhook** or **JSON webhook** under **Kind** and paste the **Webhook URL**.
   The form also chooses
   [what it receives](#choose-what-it-receives).
3. Select **Save destination**, then **Test** on its row to send a test
   notification.

On iPhone, webhooks send alerts for the whole installation. They don't
change the alerts you receive on your phone.

1. Open **Server** → **Webhooks** → **Add destination**.
2. Enter a **Name**, choose **Slack**, **Discord** or **JSON** under
   **Kind**, then paste the **Webhook URL**.
3. Choose the [applications, previews and categories](#choose-what-it-receives).
   For Discord and JSON, enter any optional **Messages**.
4. Tap the checkmark and confirm **Save**.
5. Open the saved destination and confirm **Send test**. Check the
   receiver if you don't get a reply before sending another test.

With `piquelctl`:

1. Create the destination, then paste the webhook URL and press Enter:

   ```console
   piquelctl notification set ops --kind slack --url-stdin
   ```

   For Discord, use `--kind discord`. For your own receiver, use `--kind json`.

   `ops` is its name. The URL is read from standard input rather than the
   command line, so it stays out of your shell's history, and it isn't shown
   as you paste it.

2. Send a test notification:

   ```console
   $ piquelctl notification test ops
   ops acknowledged the test notification.
   ```

A new destination receives every category but successful deployments, about
every application, without previews.

In Slack, look for **🔔 Test notification**. Alerts show the title, the
application and environment when known, and an **Open dashboard** link
when there is a page to visit. Slack alerts omit logs, diagnostic text,
branch names and custom category messages.

![Slack webhook settings for deployment failures and recoveries in shop](../../images/operations/slack.png)

In Discord, each notification shows as a card coloured by category, such as
red for failures and green for recoveries. It names the application,
environment and branch, with the cause and next step of a failure, and links
to its page or diagnostic in the dashboard.

## Choose what it receives

Each destination picks:

- its categories, from the table below. For Discord and JSON, each can
  carry a message of up to 1000 characters. In Discord, that text is the
  message, so mentions in it notify people.
- the applications it's about: every application, including later ones, or
  some, which stay selected when renamed. Daemon notifications, such as
  security events, reach every destination, whatever its applications.
- whether it covers [previews](../reference/manifest.md#previews).

| Category | Dashboard label | Sent when |
| --- | --- | --- |
| `build_failures` | Build failures | A build fails, or the [build machine](../reference/configuration.md#build-machine) it needs is unavailable |
| `deployment_failures` | Deployment failures | A deployment fails |
| `service_degradation` | Service degradation | A deployed service stays unhealthy for two minutes |
| `daemon_failures` | Daemon failures | Docker, the Swarm or the ingress gateway stays unavailable for two minutes, a certificate piqueld needs keeps failing to renew in its last 14 days, or the daemon hits an internal error |
| `recovery` | Recoveries | A failure the destination was sent is resolved |
| `security` | Security events | Access to piqueld changes; see [the audit trail](audit.md#get-alerted) |
| `daemon_started` | Daemon starts | The daemon starts, including after an update |
| `daemon_rolled_back` | Roll-backs | The daemon starts after [`piqueld restore-compatible`](backups.md#roll-back) restored a backup |
| `deployment_succeeded` | Deployments | A deployment succeeds |
| `update_available` | Updates | A newer piqueld build is out on the [channel the daemon follows](updates.md) |
| `update_succeeded` | Installed updates | An [update, rollback or backup restore of piqueld](updates.md) finishes, and piqueld runs on the build it went to |
| `update_failed` | Failed updates | An update, rollback or backup restore of piqueld fails, with why and what runs instead |

For example, to send only deployment failures and recoveries about `shop`, and
to mention a Discord role with each failure, select **Edit** on the
destination's row in the dashboard, choose them, then select **Save
destination**:

![The Notification destination form of ops, with Deployment failures, whose message mentions a Discord role, and Recoveries ticked](../../images/operations/destination.png)

Or, with `piquelctl`:

```console
piquelctl notification set ops \
  --categories deployment_failures,recovery \
  --apps shop \
  --message 'deployment_failures=<@&123456789012345678>'
```

- `--categories` replaces the list.
- `--message CATEGORY=TEXT` sets a category's message, and subscribes the
  destination to it. `--no-message CATEGORY` removes only the message: the
  destination still receives the category. Use `--categories` to stop
  receiving it.
- `--apps` limits it to some applications, by name or ID. `--all-apps`
  covers every application.
- `--previews true` adds notifications about previews.

Options you don't give keep their current value. `piquelctl notification list`
shows what each destination receives, and the reference of
[`notification set`](../reference/cli-commands.md#piquelctl-notification-set)
lists every option.

For destinations saved through the dashboard, iPhone app or CLI, a category you add
starts with the next event.

## Change or remove a destination

On iPhone, open **Server** → **Webhooks** and tap the destination.
Leave **Webhook URL** blank to keep the saved URL. Tap the checkmark
and confirm **Save** after editing. **Send test** always uses the saved
settings. To cancel pending deliveries and remove the destination, tap
**Delete destination** and confirm **Delete**. Destinations set in the
configuration file are read-only.

- **Turn it off:** select **Edit** on its row, clear **Enabled**, and save.
  Or run `piquelctl notification set ops --enabled false`. This stops it, and
  cancels what it hadn't delivered yet. Turned back on, it starts with the
  next event.
- **Change its URL or kind:** change its **Webhook URL** or **Kind** in the
  same form, or pass `--url-stdin` or `--kind` to
  `piquelctl notification set`. It then counts as a new receiver. What it hadn't
  delivered is cancelled, and it won't receive the recovery of a failure sent
  to the old one.
- **Delete it:** select **Delete** on its row, or run
  `piquelctl notification delete ops`. This cancels what it hadn't delivered.
  Its deliveries stay in the history, under its name.

## Declare destinations in the configuration file

On a host you configure declaratively, such as with NixOS, list destinations
in the daemon's configuration file instead. Each `[[notifications.destinations]]`
table declares one, and its webhook URL comes from a
[credential file](../reference/configuration.md#credential-files):

```toml
[[notifications.destinations]]
name = "ops"
kind = "slack"
url_file = "ops-webhook"
categories = ["build_failures", "deployment_failures", "recovery"]
```

By default, the destination receives every category except
`deployment_succeeded` for every application. Set `categories = []` to
receive nothing or `applications = []` to receive only daemon-wide
notifications. See [the configuration reference](../reference/configuration.md#notification-destinations)
for every setting.

On **Notifications**, destinations from the configuration file appear as
**Read-only**. Run `piquelctl notification test ops` to send a test. To
change the destination, edit the file and restart piqueld.

At startup, piqueld looks for a past delivery to the same name, URL and
kind. With a match, it applies the current settings to events still waiting
for processing. A newly enabled category can therefore send alerts from
before the restart. This includes sustained failures that only cross the
alert threshold after the restart. Without a match, including when retention
has cleared
all matching deliveries, the destination starts with the next event.

If you already saved a destination with the same name, its row says
**Configuration file overrides a saved destination**. Only the destination
in the file receives notifications. Remove it from the file and restart
piqueld to resume sending to the saved one. If the file destination has
no remaining delivery history, the saved one can receive events still
waiting for processing.

To permanently delete the saved copy while the file still overrides it,
run `piquelctl notification delete ops`. The destination in the file
stays active.

## Read the delivery history

The **Deliveries** list on the **Notifications** page, or
`piquelctl notification deliveries`, shows each notification sent, newest
first. Test notifications aren't part of it.

![The Notifications page: the Discord destination ops, receiving 7 categories about every application, and two delivered notifications about broken / production, a deployment failure and its recovery](../../images/operations/notifications.png)

When the receiver can't be reached, times out, or answers 408, 429 or a 5xx
status, piqueld retries with increasing delays, for up to 24 hours. Any other
non-2xx answer fails the delivery at once. To send a failed delivery again, select
**Retry**, or run `piquelctl notification retry <delivery-id>`. Both need the
`system:operate` permission.

On iPhone, open **Server** → **Webhooks** → **Delivery history**. Scroll
for older deliveries. Tap a delivery to see its attempt count, last update
and any error. A pending delivery also shows its next attempt.

If the receiver got the message but its reply was lost, retrying can send
a duplicate. Check the receiver first. To try a failed delivery again with
the current settings, tap **Retry delivery** and confirm **Retry**. If
piqueld doesn't confirm the request, pull down to refresh the history
before trying again.

## When piqueld notifies

- A build or deployment failure notifies once. Later failures in the same
  environment and category stay silent until an operation there succeeds.
- Service and dependency problems notify only once they've lasted two minutes,
  so a quick restart doesn't page you. Once piqueld sees them recover, a new
  problem notifies again.
- Each kind of internal daemon error notifies only the first time it happens,
  and no recovery follows.
- A recovery goes only to the destinations that were sent the failure.
- When a deployment fixes a failure, the destination receives the recovery
  instead of a `deployment_succeeded` notification, unless the recovery
  couldn't be delivered.
- `daemon_started` is sent as soon as the daemon accepts requests, even
  before Docker is ready. After an update, Discord and JSON name the previous
  version, such as `piqueld 0.2.0 started (previously 0.1.0)`. A missing one
  doesn't prove the start failed: check the daemon's
  [history](history.md).
- In Discord and JSON, `daemon_rolled_back` names the backup, schema versions and
  where the state it replaced is.

## Receive notifications in your own service

You can also [start a read-only agent task on a build failure](../accounts/monitoring.md#start-a-task-from-a-webhook).

1. [Add a destination](#add-a-destination) pointing at your service, of kind
   **JSON webhook** in the dashboard, or with `piquelctl`:

   ```console
   piquelctl notification set hooks --kind json --url-stdin
   ```

2. Handle the POST request piqueld sends for each notification. This is a
   deployment failure, shortened:

   ```json
   {
     "version": 2,
     "instance_id": "instance-01a16b10b8307c61b5ac3d27d4bf7937",
     "delivery_id": "delivery-01a16b3c72347691b00a9c4fac1e1f9b",
     "category": "deployment_failures",
     "title": "Deployment failed",
     "subject": {
       "application": "broken",
       "environment": "production",
       "branch": null,
       "preview": false
     },
     "message": null,
     "event": {
       "id": 53,
       "kind": "operation_failed",
       "scope": "application",
       "created_at_ms": 1792800485797,
       "message": "container image was rejected by the registry while pull image",
       "error_code": "image_resolution_rejected",
       "diagnostic": {
         "summary": "container image was rejected by the registry while pull image",
         "next_action": "Check the image reference and registry credentials, then retry the deployment.",
         "causes": ["Docker operation: pull image", "Docker returned HTTP status 404"]
       }
     }
   }
   ```

   - `subject` names the application, the environment (or the preview's slug,
     when `preview` is `true`) and the branch, as they were when the
     notification was queued. Each is `null` when the notification isn't about
     one.
   - `message` is the destination's text for the category, or `null`.
   - `event` is the history event behind the notification, including who
     caused it, as `actor`.
   - A test notification has a `null` category, a `delivery_id` starting with
     `test-`, and an event of kind `notification_test`.

3. Answer with any 2xx status to acknowledge it.

When you write the receiver:

- A notification may arrive more than once. Every request carries an
  `Idempotency-Key` header with the delivery ID: ignore a key you've already
  handled.
- piqueld honours an integer `Retry-After` header, up to one hour.
- Requests time out after 10 seconds, and redirects aren't followed.
- Payloads aren't signed, so keep the URL secret.

## Troubleshooting

- **The test fails.** **Test** and `piquelctl notification test` say why. Check that the
  daemon's host can reach the URL, and that it accepts a POST request.
  piqueld connects to it directly: it never follows a redirect or uses a
  proxy, such as one set in `HTTPS_PROXY`.
- **A notification never arrived.** Look it up in the delivery history. If it
  isn't there, check the destination's categories, applications and previews:
  the dashboard's **Destinations** list sums them up, and
  `piquelctl notification list` lists them.
- **Retrying a delivery is refused.** The refusal, `delivery_not_retryable`,
  says why. Only a failed delivery can be sent again, while its destination
  still exists unchanged, is enabled, and still receives its category. A
  failure can't be sent again once its problem has been resolved, and a
  recovery can't once the problem has come back.
- **Destinations disappeared.** Recovering a lost
  [secret key](../reference/configuration.md#secret-storage) deletes stored
  destinations. Add them again. Destinations in the configuration file and
  their pending deliveries stay in place.
