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

The sample data in `src/sample.ts` uses types from `@piqueld/client`.
It needs no session and never enters the query cache.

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

## Verify a private build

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

```console
just ts-check
just mobile bundle
```

These work on Linux too. The first checks formatting, lint, types and
workspace tests. The second packages the iOS JavaScript and assets in
`apps/piqueld-mobile/dist/`. It catches missing imports but doesn't
compile an iOS app.

CI runs the workspace TypeScript checks for changes to the app. Build
and test iOS locally on your Mac. To check compilation without installing
or launching the app, run the command below. It **replaces the generated
project** and prints the path to the unsigned simulator app.

```console
just mobile ios
```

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

**Sign in again** runs the same steps as soon as its screen opens. The browser returning, the app returning to the foreground and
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
