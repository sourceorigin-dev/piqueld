# Mobile app

Run piqueld in the iOS simulator or on your iPhone. The app comes with
a sample installation, so you can explore it without a daemon or a login,
and signs in to a daemon's dashboard with a passkey.

Run `just mobile` from the repository root to list the mobile commands.

## Run the app while you change it

1. On your development Mac, install the full Xcode app, an iOS simulator
   runtime and CocoaPods. Open Xcode to finish setup. The standalone
   Command Line Tools lack the simulator. Install the
   [TypeScript tools](typescript.md#before-you-start).
2. From the repository root, run the following command. It installs the
   locked packages, builds the app, opens it in Simulator and starts the
   development server. Leave the terminal open.

   ```console
   just mobile dev
   ```

3. Tap **Sample installation**. **Home** shows two applications that need
   attention. Open the **Apps** tab and filter by **Needs attention**. Only
   **billing** and **search** should remain.
4. Tap **search**, then **production** and the failed **Revision 5**.
   Check **Wait for healthy replicas** under **Steps**. Go back and open
   **Revision 4**. Its result should be **Succeeded**.
5. Save a change to the text in `apps/piqueld-mobile/src/fleet.tsx`. The
   card on **Home** changes without a restart.

Once the debug app is installed, you can restart just the development
server and open **piqueld** yourself. Run all recipes from the repository root.

```console
just mobile start
```

## Check app lock

The local Expo module in `modules/piqueld-lock` covers the app with an
opaque window as it resigns active. Only time in the background counts
towards the timeout. The keychain holds the timeout and an opaque enrollment
identifier separately from the profiles. The native window stays up until
the app is active and unlocked. Use `useUnlocked()` from `src/appLock.ts`
for foreground work and `appLock.whenUnlocked()` before handling a link.

Run `LockTests` in the iOS simulator test suite. Only simulator builds
compiled with `PIQUELD_UI_TESTS` accept scripted device authentication.
To check the system prompts in a regular build, [enable app
lock](../user/accounts/cli-and-tokens.md#lock-the-app-on-iphone) on a
disposable simulator with Face ID enrolled. Open **Sample installation**
and check that the app switcher hides it. Return, cancel **Unlock**,
then retry with a matching face. Change enrollment and check that only
**Use passcode** is available. The simulator tests substitute the prompt
responses and don't verify iOS's saved snapshot.

## App Review notes

The following walkthrough is for a standalone iOS build on a fresh device.
It needs no private network, credentials or TestFlight invitation.

1. Choose **Sample installation** on **Profiles**. Scroll down on **Home**
   for **How sign-in works**. All data and operations here are simulated.
2. Under **Needs attention**, open **search / production** and tap
   **Service logs**. The index directory is read-only. Tap **Edit volume
   mount**, turn off **Read-only** and choose **Save mount**, then **Save**.
3. Tap **Deploy revision 6** and confirm with **Deploy**. Check **Succeeded**.
   **Activity** shows the rollout. Under **Apps**, open **search**, then
   **production**. Check the healthy indexer and compare revisions 6 and 5.
   The earlier failure remains in history.
4. On **Home**, the remaining problem is **billing / production**. Try
   its **Traffic** and [**Terminal**](#check-the-ios-terminal). Use the
   environment menu to pin it, stop it and start it again. Under **Apps**,
   try **billing** → **Releases** and **storefront** → **Previews**.
5. Open **Server** for **Health**, **Updates**, **People and agents**,
   **Audit trail** and connections. Try **Verify the trail** and
   **GitHub App** → **Check with GitHub** for example results.
6. On **Home**, tap the counterclockwise arrow (**Reset sample**), then
   **Reset**. Both original problems return. The X (**Exit sample**) discards
   the sample and returns to **Profiles**.

### Coverage and release checks

Manifest edits, pins and environment operations change local state. Lists,
filters, deployment steps, build output, traffic, diagnostics, checks and
the terminal use synthetic data. Forms ending in **Done** preview their
confirmation only. These include access, secrets, preview management,
application settings, server connections and maintenance. Use dummy values.
The sample never issues credentials, imports keys, opens sites or shares output.
Live log streaming, daemon validation, permissions, actual rollouts, GitHub App
creation and passkey approval need a disposable installation. The last two
open in a browser from a real profile.

Run `node --test apps/piqueld-mobile/test/simulation.test.ts` from the
repository root to check recovery, reset and isolation with a populated
fake keychain and a transport that rejects requests. The simulator suite
`SampleRecoveryTests` exercises the [same repair](../user/accounts/cli-and-tokens.md#try-a-deployment-offline-on-iphone)
through the iOS controls.

Before using this sample in place of a review account, obtain prior approval
under [App Review Guideline 2.1](https://developer.apple.com/app-store/review/guidelines/#app-completeness).
If an account is needed, use a separate installation
with synthetic data and no access to the private tailnet. Internal TestFlight
testing is independent of this decision.

## Check accessibility on a small iPhone

On your Mac, run the accessibility suite from the repository root.

```console
just mobile test-ios AccessibilityTests
```

The suite uses a disposable iPhone SE simulator. It audits onboarding,
Home, a failed deployment, the service editor, its confirmation and the
terminal controls in light mode at the default text size and in dark mode
at **Accessibility Large**. It checks that actions fit on screen after
scrolling. Check the local test output for the failing screen and element.
For sample failures, look for `sample.png` in the run’s directory under
`target/ios-report/`. The suite suppresses no audit findings.

The invitation test opens a synthetic loopback link and closes the browser
sheet without registering a passkey. The address tests type without
tapping the field again to check keyboard focus after an error and on
return. The tests inspect the error text and the order of accessible
elements. With VoiceOver on, check that you hear the error, can swipe
through the controls in order and return to the address field. Keyboard
focus alone can’t confirm where VoiceOver lands or what it says.

## Check the iOS terminal

After a native change, rebuild with `just mobile ios`. Open **Sample
installation**, **Apps**, **billing**, **production** and **Terminal**, then
tap a service under **Open a shell**. Type `status`, open another session from the
ellipsis menu, and switch back. The first terminal still shows its output.
Choose **Find in terminal** and search for `HTTP`. Clear the search, close
it and type `exit` to see the exit status. The sample never starts a process.

The local Expo module in `apps/piqueld-mobile/modules/piqueld-terminal`
uses SwiftTerm. To update it, review the upstream revision, update the version,
archive URL and SHA-256 in `vendor/SwiftTerm.podspec` and match the version
in `ios/PiqueldTerminal.podspec`. The pod supplies the version metadata
normally generated by the Swift package build plugin.

## Use the simulator in T3 Code

In a thread on the Mac, open **Device** in the right panel. Start an
iPhone simulator, or attach to the one already running. The
[T3 Device panel](https://t3.codes/docs/devices) streams the simulator
and sends it your input. Xcode and the iOS runtime still run on the Mac.

Run `just mobile dev` on that Mac. Once the app opens, use the panel to
try larger text, dark mode and VoiceOver. For another session with the
same build, run `just mobile start` and open **piqueld** on the simulator.

## What runs where

The app has two parts. You usually change only the second.

1. **The native app** is the program iOS installs. On the first build,
   [Expo generates an Xcode project](https://docs.expo.dev/workflow/continuous-native-generation/)
   from the packages, settings in `app.json` and plugins such as Expo Router.
   CocoaPods connects native libraries to the project. Xcode compiles the
   program, including React Native and Hermes, the JavaScript engine.
2. **The screens and their behavior** live in TypeScript. Metro runs on
   your Mac, converts the TypeScript to JavaScript and serves it to the
   debug app. Hermes runs that code on the device. Fast Refresh sends
   edits to the running app. A release build includes the code and
   assets in the app itself.

[Expo Router](https://docs.expo.dev/router/basics/core-concepts/) maps
files in `src/app/` to screens. A profile opens four native tabs: **Home**,
**Apps**, **Activity** and **Server**. They share the routes in
`src/app/profiles/[profile]/(home,apps,activity,server)/`, so a screen opens in
whichever tab you are in and each tab keeps its own stack. Each screen resolves
the profile ID against the selected login. The application, environment and
deployment screens also take the IDs of the items you opened.

A list and its items share a route. `useItem` in `src/browse.tsx` opens an
item, or a form for a new one, on top of its list.

The sample data in `src/sample.ts` uses types from `@piqueld/client`.
Each visit has its own `Simulation` in `src/simulation.ts`. Reads use its
fixtures. Confirmed changes with a simulation callback update it in memory.
Opening the sample cancels cached requests and hides saved profiles until exit.

`src/profiles.ts` pairs each HTTPS origin with the account's immutable ID.
Expo SecureStore keeps the profile list, selected profile first, and a
separate token per profile in the iOS keychain. The origin, account and
token stay out of navigation. Opening a saved profile checks the account again
before reading its data.

Use `ProfileScreen` in `src/profileScreen.tsx` for screens that read the
installation, and `Read` in `src/browse.tsx` for what a screen reads itself.
Both keep the last data on display while they refresh, and say when a read
fails. `usePages` in `src/list.tsx` reads a list page by page as it scrolls.
TanStack Query keeps what was read in memory
under the profile ID, origin, account ID and login generation. Switching
clears the cache and aborts its requests. Returning to the foreground
refreshes the open installation.

## Test the client against disposable daemons

```console
just mobile test-daemon
```

Run this on Linux at the repository root with the [TypeScript tools](typescript.md#before-you-start),
Node.js 24.5 or later, OpenSSL and the Rust toolchain. A shallow checkout
also needs the release commit. Fetch it with `git fetch origin tag v0.3.0`
if the recipe reports it missing. The v0.3.0 daemon requires Linux.

The Linux `mobile-daemon` job runs the same command for daemon and TypeScript
changes. It builds the browser fixture for this checkout and for v0.3.0
in separate target directories. The patch in `apps/piqueld-mobile/test`
adapts only the released example to the HTTPS listener and test accounts.

Add a `*.integration.ts` file in that directory. Start a daemon with
`const fixture = await Fixture.start()` and register
`t.after(() => fixture.close())` immediately. Each instance has its own
loopback port, temporary store and certificate authority. Only the test
process trusts the root. The fixture uses the in-memory Docker engine.

Call `fixture.signIn(profiles, "ada")` for an administrator or use
`"ben"` for read-only access to `app-shared`. The fixture supplies a
signed-in browser account. The app still has to request approval, poll for
its login and verify the account. Pass a different `name` to `Fixture.start`
to distinguish installations with identical account and application IDs.

Use `disconnect()` to cut open connections and `connect()` to allow new
ones. To lose one reply after the server handles a write, call
`dropResponse("POST", "/api/v1/applications")` before submitting it.
`restart()` reopens the store on the same HTTPS origin.

## Check Home with a real daemon

1. Open a [saved profile](../user/accounts/cli-and-tokens.md#check-an-installation-on-iphone)
   on a disposable HTTPS daemon with `apps:read` and no `system:read`.
   Confirm that only the account's applications appear.
2. Make Docker unavailable on that disposable instance and pull down. **Ready
   to deploy** should name the failed dependency. Restore Docker.
3. For a dashboard reachable only over the tailnet, disconnect Tailscale
   on the test iPhone. Return to the app and check for **Couldn’t refresh**
   above the last data. Reconnect and tap **Try again**.
4. Open another tab or put the app in the background. Watch the daemon for a
   minute. Reads for **Home** should stop, and resume when you return.
   **Sample installation** makes no requests.

`src/health.ts` reads the public `/health` probe without a token, and
`/api/v1/system/readiness` and `/api/v1/overview` with the profile's session.
A screen subscribes to its reads only while it's in front. Unsubscribing
cancels those in flight. The list of applications refreshes every 30 seconds
for the whole profile, and every 4 seconds during a deployment.

## When to rebuild

| Change | What to do |
| --- | --- |
| Text, layout, sample data or filtering | Save with the development server running. |
| Closed the terminal or restarted the Mac | Run `just mobile start` and reopen the installed app. |
| App icon, launch screen, native dependency, Expo plugin, bundle identifier or URL scheme | Regenerate the project, then rebuild and reinstall the app. |

Regeneration **replaces** `apps/piqueld-mobile/ios/`, including any local
edits there. Git ignores that directory. Keep changes in the app configuration
or a plugin. To regenerate and run in the simulator, use these commands.

```console
just mobile prebuild
just mobile dev
```

## Update the logo

Export the PNGs in `apps/piqueld-mobile/assets/` from the repository's SVGs.

- For `icon.png`, render `apps/piqueld-ui/assets/favicon.svg` at 1024 × 1024
  over its border colour (`#544073`). Save it without an alpha channel.
  iOS rounds the corners.
- For `wordmark-light.png` and `wordmark-dark.png`, render
  `docs/images/wordmark.svg` at 594 × 168 on a transparent background
  in each appearance. If your renderer ignores `prefers-color-scheme`,
  set the name's fill to `#18181b` for light mode and `#ececf1` for dark
  mode when exporting. The launch screen and **Profiles** share these files.

Rebuild and reinstall the app. Check the icon on the Home Screen, then
launch the app in light and dark mode. The name beside the mark should
stay legible as the launch screen gives way to **Profiles**.

## Run on your iPhone

1. In **Xcode → Settings → Accounts**, add your Apple Account. Select the
   team enrolled in the Apple Developer Program if you have one. Under
   **Manage Certificates**, choose **+ → Apple Development** if you
   don't already have a development certificate on this Mac.
2. Unlock the iPhone and connect it to the Mac with a cable. Open
   **Xcode → Open Developer Tool → Device Hub** (in older Xcode versions,
   **Window → Devices and Simulators**). Select your phone, follow the
   pairing prompts and tap **Trust** on the phone. Keep both devices on
   the same local network so the app can reach Metro.
3. On the iPhone, open **Settings → Privacy & Security → Developer Mode**.
   Enable it, restart the phone and confirm **Turn On**. If the setting
   is missing, [start pairing in Xcode](https://developer.apple.com/documentation/xcode/managing-your-simulated-and-physical-devices-in-device-hub/)
   first.
4. Run the following command. Select the iPhone and, if asked, your
   development certificate.

   ```console
   just mobile device
   ```

5. Open **Sample installation** and check the same two problems. Try
   larger text, dark mode and VoiceOver.

The simulator needs no Apple account or signing secrets. On an iPhone,
the **bundle identifier** (`dev.piqueld.mobile`) identifies the app.
Xcode uses the private key in your Mac's keychain to sign the build.
A **provisioning profile** ties your team, certificate, app and permitted
devices together. Keep signing materials out of Git. A free
[Personal Team](https://developer.apple.com/support/compare-memberships/)
profile expires after seven days. Rebuild and install again when it expires.

Paid membership lets you distribute builds through TestFlight and the
App Store. TestFlight users install through Apple's app and need neither
Developer Mode nor a connection to your Mac for a release build.

## Install a private build

1. [Pair the iPhone and set up signing](#run-on-your-iphone). Use the same
   team and bundle identifier to update an existing installation. Installing
   replaces the build on that phone. Keep existing profiles by updating
   in place.
2. From a clean checkout on the Mac, run these commands. Choose
   the paired iPhone when prompted.

   ```console
   git rev-parse --short=12 HEAD
   just mobile release
   ```

3. Stop any Metro server you started. Disconnect the cable, quit the app
   and open it from the Home Screen. Under **Sample installation**, check
   that **Build** matches the commit you printed. A `-dirty` suffix means
   tracked files differed when you built it.

Xcode signs a Release build with the screens and assets bundled. It runs
without a development server, a hosted build service, a piqueld relay or
notification permission. It still needs a route to the dashboard for live data.

## Passkey registration

The app opens the selected dashboard in a browser sheet for registration
and approval. The dashboard owns the passkeys for its hostname. The same
build works with different hosts without an Associated Domains entitlement.
Use a disposable HTTPS installation to [try both registration paths](../user/accounts/accounts.md#on-iphone).
Closing the sheet of an invitation or passkey link returns to sign-in with
only the dashboard address filled in. It does not confirm registration or sign in the app.

## Verify a private build

### Run the interruption tests

1. Run `just mobile test-daemon` on Linux. The lifecycle suite switches
   accounts during a read and a live log stream. It checks logout, the
   shared deployment URL, recovery after a disconnect and the difference
   between a lost connection and a daemon that can't deploy.
2. On a Mac, run `just mobile test-ios LifecycleTests`. The app signs in
   to two disposable HTTPS origins with the same application IDs. The
   test cancels one browser sign-in, approves both profiles, relaunches,
   copies the deployment link and checks that logs and terminals close
   when you leave the app. It withdraws the second account's access and
   removes its profile, then opens the first again.

The simulator uses a test approval page in the system browser. The daemon
still issues and checks each mobile session. Neither suite exercises a
real passkey prompt or changes the host's network settings.

### Check a private installation

1. Open **Sample installation**. Under **Needs attention**, tap **search /
   production**. Check **Failed**, **Revision 5** and the failed **Wait for
   healthy replicas** step for **indexer**. Go back and tap **billing /
   production** to see its services. Under **In
   progress**, **storefront / staging** opens a running deployment.
2. On disposable HTTPS installations, [approve two test profiles](../user/accounts/cli-and-tokens.md#approve-the-mobile-app).
   Give one account access to an application with a failed deployment.
   Limit the second to another application. Use an [older supported
   daemon](#supported-daemons) for one profile. Avoid signing in again
   to an existing account and address pair, which replaces that login.
3. Quit and reopen the app. Check that the second profile comes first.
   Switch between profiles and compare each account, address and findings.
   Open the failure and [check the shared link](#inspect-a-deployment).
4. Withdraw the first account's application grant on the test daemon.
   Pull down on the deployment. Check that **No longer available** replaces
   the previous details and that the problem is gone from **Home**.
5. On a test phone using a tailnet-only dashboard, disconnect Tailscale.
   Return to the app and check for **Couldn’t refresh**, then reconnect and
   check that it goes away.
6. On the first test profile, tap the person icon on **Home** and choose
   **Remove profile**. Confirm the account and address before removing it.
   Reopen the app and check that the other account still works.

Record the **Build** value, iPhone model, iOS and daemon versions, and
which steps passed in the pull request. List simulator, sample and local
API checks separately. A simulated network error doesn't exercise Tailscale.

### Supported daemons

Mobile sign-in requires an initialized daemon with a matching HTTPS
`public_url` and [mobile device approval](architecture/authentication.md#device-login).
The first nightly with that approval is `v0.3.0-nightly.20261231T023119`.
The app checks the reply to the start request for `"client": "mobile"`.
If it's missing, the app cancels the request and asks you to update piqueld.
An older daemon can omit ingress details. An expired timeline or an
unsupported timeline endpoint leaves the result visible with **Step
history unavailable**.

## Check a change

Find the [dashboard workflow](mobile-workflows.md) and check what the
existing tests cover before choosing a simulator or daemon check.

```console
just ts-check
just mobile bundle
```

These work on Linux too. The first checks formatting, lint, types and
workspace tests. The second packages the iOS JavaScript and assets in
`apps/piqueld-mobile/dist/`. It catches missing imports but doesn't
compile an iOS app.

To check a Debug build without launching it, run the command below on a
Mac. It **replaces the generated project** and prints the path to the
unsigned simulator app.

```console
just mobile ios
```

### Test a standalone Release

On a Mac with Xcode 26, an iOS runtime that supports iPhone 16, CocoaPods
and the [TypeScript tools](typescript.md#before-you-start), run from the
repository root.

```console
just mobile test-ios SampleTests
just mobile test-ios
```

The first command runs the sample. The second runs every class in
`apps/piqueld-mobile/test/ios/*Tests.swift`. The runner builds once in
a temporary copy and creates a fresh simulator for each class. It removes
both after the run. You need no Apple team, phone, relay or Metro server.

Suites that use a disposable daemon also need Rust, OpenSSL 3 and
`pkg-config`. On Apple silicon, run `rustup target add aarch64-unknown-linux-musl`
for the embedded health probe. With Homebrew, check the fixture build with
the following commands. The sample alone needs none of these steps.

```console
export PATH="$(brew --prefix openssl@3)/bin:$PATH"
export PKG_CONFIG_PATH="$(brew --prefix openssl@3)/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
just mobile build-fixture
```

**SampleTests** checks the **Build** revision on cold launch, opens
**Sample installation** and follows **search / production** to the failed
**indexer** step. It backgrounds the app and checks that the same step
returns. System prompts fail the test. In this simulator build only, a
URL protocol blocks and records any request through Expo fetch, the
transport the app uses for sign-in and the daemon. The test fails if the
observer is missing or records a request. The runner checks the same
record for `SampleRecoveryTests`, `ApplicationEventsTests` and `WebhookTests`.
Only Expo fetch requests are monitored.

To add a suite, create a matching `<Name>Tests.swift` class extending
`PiqueldUITest` in the same directory. Call `app.launch()`. Use
`element("Sample installation")` or `tap("Sample installation")` for
a label or the title of a row. Run `just mobile test-ios <Name>Tests`.

Check `target/ios-report/` for the revision, tool versions, simulator,
elapsed times and failing source locations. CI retains this report and
the sample's failure screenshot for seven days. Raw Xcode results stay
out of the upload. Reproduce locally for the full build and test output.
An empty or skipped suite fails even if Xcode exits successfully.

## Add a screen

1. In `apps/piqueld-mobile`, create the screen under
   `src/app/profiles/[profile]/(home,apps,activity,server)/`. Export it as the
   default. Use `Section` and `Row` from `src/ui.tsx` for safe areas, system
   text size, appearance and VoiceOver labels, and `HeaderItems` from
   `src/header.tsx` for its header buttons and menus.
2. Add its title to `titles` in the `_layout.tsx` beside it, and link to it
   from another screen.
3. If the screen shows a new API state, give it a label in `src/status.ts`.
4. Run `just ts-check` and try the screen with `just mobile dev`.

## Check writes and recovery

Run the write suites from the repository root on Linux or macOS.

```console
just setup-typescript
just mobile build-fixture
node --test apps/piqueld-mobile/test/{writes,administration}.integration.ts
```

The tests sign in through the app and check saved changes with a separate
dashboard client. Each test has its own temporary database. The deployment
tests use a local Git repository and the in-memory Docker engine. Its
registry refuses `nginx:missing` to exercise retry and restore.

The administration suite loses the reply to an update request, restarts
the fixture and rolls back. The fixture reads the daemon’s updater request
and records the simulated build on restart. It never replaces a binary or
starts a system service.

On a Mac with Xcode, run the same save and deploy flow through the app.

```console
just mobile test-ios WritesTests
```

The simulator test also changes the revision while a form is open. The
draft should survive the rejected save. For **Connect on the dashboard**,
the browser opens a local test page. The daemon exchanges its code with
a loopback substitute for GitHub.

## Inspect a deployment

`src/deployments.ts` requests summaries for the recent history, then reads
the selected deployment and its operation timeline. `src/browse.tsx` uses
`Profiles.read` for both screens. Application summaries omit previews.
For a finding outside the listed environments, `src/session.ts` reads
`GET /api/v1/environments/{id}` and its `/status` in parallel. It checks
that the preview belongs to the selected application and the status
belongs to that preview. Neither request needs to list Git branches.

Use a disposable HTTPS daemon with a non-default port. Open a deployment,
choose **Share link** from the menu and copy the URL. Check the origin, port and deployment
ID. For a preview, check that the path contains `/previews/`. The URL
contains no mobile session token. Open the link in a signed-out browser
and check that the dashboard asks for sign-in. The sample installation
has no share action.

## Follow service output

On a disposable daemon, open an environment and tap **Logs**. Produce output
for longer than 30 seconds. Scroll up and check that the lines stay still while
new ones arrive. Pause, then follow again and check that the newer lines
appear. Go back and check that the daemon closes the stream.

`src/follow.ts` reads the daemon's server-sent events. The 30-second
request timeout applies until the stream opens. The request keeps the
query's cancellation signal for the life of the connection. When access
ends, the screen hides the output until a fresh read succeeds.

## Sign in to a daemon

**Add profile** signs the app in through the daemon's
[device login](architecture/authentication.md#device-login), as
`piquelctl login` does. `src/signIn.ts` runs each attempt:

1. It turns the address into an HTTPS origin and keeps any port. It checks
   that `GET /api/v1/auth/status` names that origin as `public_url`. The app
   sends no cookies and refuses redirects on every API request.
2. It starts a request with `"client": "mobile"`. It refuses a daemon that
   doesn't echo the client. The approval link must point to
   `/dashboard/auth#device=<code>` on that origin with the same user code.
3. The approval page opens by itself in
   [`expo-web-browser`](https://docs.expo.dev/versions/latest/sdk/webbrowser/)'s
   `openAuthSessionAsync`, the system authentication browser. The passkey
   prompt stays on the dashboard's origin there. The browser session is
   ephemeral, so iOS doesn't ask before it opens and the dashboard's login
   isn't kept. Approving needs a recent passkey anyway.
4. It polls the daemon it started with at the start response's `interval`,
   5 seconds longer after each `slow_down`, until the request expires. A
   poll that can't reach the daemon is retried. Each API request times out
   after 30 seconds. The request can expire while a poll is in flight.
5. It checks that `GET /api/v1/auth/me` with the new token identifies the
   approver. If verification fails, the app asks the daemon to revoke
   the session. After sign-in, **Home** reads the applications the
   account can read and their problems.

**Sign in again** and passkey confirmation run the same steps as soon as
their screen opens. The browser returning, the app returning to the foreground and
`piqueld-mobile://auth/return` all only call `SignIn.wake`. That polls as
soon as the interval allows, and does nothing more when called again.
Anyone can open the return address. `src/app/+native-intent.ts` discards
its parameters and leaves the current screen in place. A cold launch opens
**Profiles**. Only the original daemon can supply the result.

Closing the browser, leaving the screen or tapping **Cancel** asks the daemon to cancel
the request, even if the start response arrives later. If a poll returns a
token after cancellation or expiry, the app calls `POST /api/v1/auth/logout`
with that token. Both cleanup requests need a working connection.

### Check profile isolation

1. On a disposable pair of HTTPS daemons, sign in to two accounts on one
   and one account on the other. Give them different applications to read.
2. Switch profiles while a list loads. Check the address, account and
   applications together. Rename one profile and reopen the app. It
   should appear first with the new name.
3. Revoke that session on the dashboard. Reopen the profile and tap
   **Sign in again**. Check that the other two still work.
4. Disconnect the phone and remove a signed-in profile. Check for
   **Sign-out unconfirmed**, then reconnect and revoke it on the dashboard.

`test/profiles.test.ts` runs the switching and revocation cases with a
fake keychain and daemons that share an application ID.

### Try sign-in

To try it, run a disposable daemon whose dashboard has an HTTPS address
your Mac or iPhone reaches through Tailscale, such as
`https://piqueld.<tailnet>.ts.net`. `just dev` serves plain HTTP on
localhost, which the app refuses. Tap **Sign in** or **Add profile**,
enter the address and tap **Sign in**. Approve it on the dashboard with
your passkey, and **Home** opens. `test/signIn.test.ts` covers polling, `slow_down`, denial, expiry and
cancellation against a fake daemon, and `just ts-check` runs it.

On Android, `openAuthSessionAsync` opens a Custom Tab and returns through
the same scheme. The app doesn't build for Android yet, so that path is
untested.

## Alerts

`src/alerts.ts` turns alerts on and off for one profile through the daemon's
`/api/v1/auth/phone-alerts`, and [the relay and Apple](architecture/push-relay.md)
deliver them. The app never contacts the relay. `src/alerts.tsx` is the
**Alerts** screen in Home's profile menu.

- iOS asks for permission only when alerts are turned on.
- `src/phone.ts` gets the token from Apple with
  [`expo-notifications`](https://docs.expo.dev/versions/latest/sdk/notifications/),
  without Expo's push service, and whether Apple's sandbox or production
  servers know it. Development builds use the sandbox.
- The daemon answers with a random key, which every alert carries. The app
  saves it with the profile, and opens that profile's **Home** when the alert
  is tapped. A key it doesn't have, or of a profile that signed out, opens
  **Profiles**.
- Only turning alerts on saves a key. If the daemon answers with another, as
  after its answer to that was lost, the screen offers to turn alerts on or
  off.
- If the daemon no longer alerts a session that has a saved key, as when Apple
  dropped the token, **Home** shows **Stopped**. The app keeps the key until
  the user has seen that in **Alerts** and left it, so an old alert still
  opens the profile. Turning alerts on or off is saved as pending before it is
  sent, until one is answered. So after a lost answer, or if the app closes
  before it, alerts that may be on never show as off, and ones the user turned
  off never show **Stopped**. If turning them off never reached the daemon,
  that also hides **Stopped** when they end later, until alerts are turned on
  or off again.
- When **Home** or **Alerts** opens for a profile with alerts on, the app gives
  the daemon the current token, as Apple can change it, unless it already did
  since the app started. It sends the saved key along. The daemon ignores the
  token unless that key still is the session's, so this never turns alerts
  back on.

### Build with push notifications

Only a paid Apple Developer team can sign Apple's push entitlement, so builds
leave it out unless you ask for it. Without it, turning alerts on fails with
Apple's reason, and the rest of the app works the same. The simulator needs no
team. Replace the generated project to add it or leave it out again:

```console
PIQUELD_PUSH=1 just mobile prebuild
just mobile prebuild
```

`app.config.ts` reads the variable, and adds the `expo-notifications` plugin to
the configuration in `app.json`. Then run the app with `just mobile dev`, or
`just mobile device` on a phone. `just mobile ios` builds without signing, so
without the entitlement.

### Try an alert in the simulator

The simulator takes alerts from a file, so checking what one looks like and
opens needs no Apple team, push key or delivery by Apple. Turning alerts on still
needs a network connection, as iOS gets a token from Apple:

1. Run the app [with push notifications](#build-with-push-notifications), and a
   disposable daemon as in [Try sign-in](#try-sign-in), registered with
   [a relay you run yourself](architecture/push-relay.md#run-it-locally).
2. [Invite a second account](../user/accounts/accounts.md#invite-someone) from the
   daemon's dashboard. Sign in to both on the phone, and turn alerts on for the
   first in **Alerts** in the profile menu. **Send a test alert** fails without
   an Apple key, which is expected.
3. Get its key from the daemon's database, then turn alerts on for the second
   account and get the key that was added:

   ```console
   sqlite3 <data_dir>/piqueld.db 'SELECT profile FROM phone_alerts'
   ```

4. Save an alert as the relay sends it in `alert.apns`:

   ```json
   {
     "aps": {
       "alert": {
         "title": "Deployment failed",
         "body": "Open piqueld to see what went wrong."
       },
       "sound": "default"
     },
     "body": { "profile": "<key>", "category": "deployment_failed" }
   }
   ```

5. Push it, and tap it:

   ```console
   xcrun simctl push booted dev.piqueld.mobile alert.apns
   ```

Check each with the app open, in the background and closed
(`xcrun simctl terminate booted dev.piqueld.mobile`):

- An alert for the other profile opens that profile's **Home**.
- One with an unknown key or none, or for a profile that has since signed out,
  opens **Profiles**.

Then check what keeps alerts from arriving:

- Block piqueld's notifications in Settings. **Home** and **Alerts** say so, and
  no longer do once you allow them again.
- Run `DELETE FROM phone_alerts` in the database and return to the app. **Home**
  shows **Stopped** until you open **Alerts**, which explains it.

If Apple gives no token, there is no key to use, and only an alert with an
unknown key can be checked. With several simulators running, use the device's ID
in place of `booted`.

## Optional cloud builds

If your Mac is unavailable, the free tier of
[EAS Build](https://docs.expo.dev/build/introduction/) is an optional
fallback for manual development builds. It requires uploading source
to Expo. The project owner must authorize setup and decide who manages
signing credentials for device builds. The project has no EAS configuration
or automated distribution.

Local builds need no Expo account. The recipes disable Expo CLI telemetry.
The app uses no Expo hosting, remote updates or analytics. Fast Refresh
only changes the running development app. A change to a distributed app
currently needs a new build, even if you only changed TypeScript.

## Troubleshooting

- **The installed build asks for Metro or the revision is wrong.** Check
  the selected device and [install a private build](#install-a-private-build)
  from the intended checkout. Rebuilding the JavaScript bundle alone
  doesn't update the phone.
- **The app opens but the dashboard doesn't.** Open the same HTTPS address
  on the phone and check its hostname, port, certificate and Tailscale
  connection. The app refuses the plain HTTP address from `just dev`.
- **The debug app can't reach Metro.** Run `just mobile start`. On an
  iPhone, check local network access and that the phone can reach the Mac.
- **Xcode can't register the bundle identifier.** Another team may own
  it. Change `ios.bundleIdentifier` in `app.json` locally to a unique ID.
  [Regenerate the project](#when-to-rebuild) and run `just mobile device`.
  Keep the personal identifier out of the commit.
- **Xcode says a Personal Team doesn't support Push Notifications.** The
  generated project has the push entitlement. Run `just mobile prebuild`
  without `PIQUELD_PUSH` to [leave it out](#build-with-push-notifications).
