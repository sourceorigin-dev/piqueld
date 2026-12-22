# Mobile app

This page shows how to run and build the piqueld app for iPhone and Android,
in `apps/piqueld-mobile`, and who holds what to sign it.

The app is [Expo](https://docs.expo.dev) and React Native, in TypeScript, in
the [TypeScript workspace](typescript.md). Expo Router turns each file under
`src/app/` into a screen of a native stack, and the screens use React Native's
own components, plus [Expo UI](https://docs.expo.dev/versions/latest/sdk/ui/)
for native controls such as the applications filter. It has three screens:

- **Profiles**, the first screen: the installations the app can show.
- **Overview**: what needs attention, what is changing, and the
  installation's size.
- **Applications**: each application and the state of its environments.

Until sign-in exists, the only profile is a built-in sample installation of
made-up data, in `src/profiles.ts`. The app therefore runs without a daemon,
network access or credentials.

## Before you start

1. Install the workspace's packages, from the repository root:

   ```console
   just setup-typescript
   ```

2. For Android, on Linux or macOS, enter the flake's `android` shell. It
   provides the Android SDK, the NDK, an emulator and JDK 17. Entering it
   accepts the
   [Android SDK licence](https://developer.android.com/studio/terms), which
   Nix asks you to do yourself:

   ```console
   NIXPKGS_ALLOW_UNFREE=1 NIXPKGS_ACCEPT_ANDROID_SDK_LICENSE=1 nix develop --impure .#android
   ```

   Without Nix, install Android Studio with SDK platform 37, build tools
   37.0.0 and 36.0.0, NDK 27.1.12297006 and JDK 17, and set `ANDROID_HOME` to
   the SDK. Create the emulator in its Device Manager.

3. For iOS, use macOS with Xcode and CocoaPods.

## Run the app while you change it

From the repository root, build the native app, install it on a running
emulator or simulator, and start Metro, which serves the JavaScript:

```console
pnpm --filter @piqueld/mobile android
pnpm --filter @piqueld/mobile ios
```

Each opens the **Profiles** screen. Metro reloads a screen when you save one
of its files. Once the app is installed, `pnpm --filter @piqueld/mobile start`
starts Metro alone.

The Expo CLI writes the native projects to `android/` and `ios/`, which Git
ignores: `app.json` and the config plugins it names are their source.

## Build for Android

Build a debug APK, from the repository root, in the `android` shell:

```console
just mobile-android
```

It prints the APK's path,
`apps/piqueld-mobile/android/app/build/outputs/apk/debug/app-debug.apk`. To
run it on an emulator:

1. Start one, from the `android` shell:

   ```console
   abi=$(ls "$ANDROID_HOME/system-images/android-37.0/google_apis_ps16k")
   avdmanager create avd --name piqueld --package "system-images;android-37.0;google_apis_ps16k;$abi"
   emulator -avd piqueld
   ```

2. Install the APK, and let the emulator reach Metro on your machine:

   ```console
   adb install -r apps/piqueld-mobile/android/app/build/outputs/apk/debug/app-debug.apk
   adb reverse tcp:8081 tcp:8081
   ```

3. Start Metro, then open **piqueld** on the emulator:

   ```console
   pnpm --filter @piqueld/mobile start
   ```

## Build for the iOS simulator

Build the app for the simulator, from the repository root, on macOS:

```console
just mobile-ios
```

It prints the app's path. Start Metro, which the app loads its JavaScript
from:

```console
pnpm --filter @piqueld/mobile start
```

In another terminal, install and open the app on a booted simulator:

```console
xcrun simctl install booted apps/piqueld-mobile/ios/build/Build/Products/Debug-iphonesimulator/piqueld.app
xcrun simctl launch booted dev.piqueld.mobile
```

## Run on your iPhone

A development build runs on your own iPhone, signed with your Apple account.
It loads its JavaScript from Metro on your Mac, over your local network.

1. On the iPhone, turn on **Developer Mode** in **Settings** > **Privacy &
   Security**, and restart it.
2. Connect it to the Mac with a cable, and tap **Trust** on the iPhone.
3. In Xcode, open **Settings** > **Accounts** and add your Apple account. A
   free account signs builds that run for seven days; an Apple Developer
   Program membership, for a year.
4. Select your team there, choose **Manage Certificates**, and add an **Apple
   Development** certificate. The Expo CLI needs one before it builds.
5. Build, install and open the app, from the repository root:

   ```console
   pnpm --filter @piqueld/mobile ios --device
   ```

   Pick your iPhone, then your certificate, when the Expo CLI asks.

Xcode keeps the certificate in your keychain, and creates a provisioning
profile for the bundle identifier `dev.piqueld.mobile` in your account. If
another team already registered that identifier, Xcode refuses it: change
`ios.bundleIdentifier` in `app.json` on your machine only, and delete
`apps/piqueld-mobile/ios`, so the next build generates the project with it.

## Signing and credentials

| Build | Signed with | Held by |
| --- | --- | --- |
| Android debug | The public debug key in Expo's template, which `expo prebuild` writes to `android/app/debug.keystore` | Nobody: it is the same everywhere |
| iOS simulator | Nothing | |
| iPhone development | A development certificate and provisioning profile | The developer's Apple account and keychain |

None of them is in the repository, so CI builds the first two with no
secrets. Release builds for the App Store and Google Play are not set up.
Their signing keys will belong to the project owner's Apple Developer and
Google Play accounts.

## Build in the cloud with EAS Build

[EAS Build](https://docs.expo.dev/build/introduction/) builds the app on
Expo's servers, which can build the iPhone app from Linux. It is optional and
not set up: there is no `eas.json`, and `app.json` names no Expo account or
project. Using it uploads the app's source to Expo and gives Expo the
signing credentials, or lets it manage them in the Apple account, so only
the project owner may set it up. The local builds above keep working
without it.

## No Expo services at runtime

The app depends on no Expo service once built:

- It has no `expo-updates`: it runs the JavaScript built into it, or Metro's
  in development, never a bundle hosted by Expo.
- It has no analytics or crash reporting.
- Its scripts set `EXPO_NO_TELEMETRY=1`, so the Expo CLI sends no usage data.
  Set it yourself when you run `pnpm exec expo` directly.

## The sign-in return address

The system browser sends the app back to `piqueld-mobile://auth/return` after
someone approves or denies a device sign-in. `app.json` registers the
`piqueld-mobile` scheme, and `src/app/auth/return.tsx` is its route.

Opening that address only brings the app forward: anyone can open it, so it
proves nothing. The route reads none of its parameters and closes at once:
the app shows the screen the person left, or the profiles when it wasn't
open. Never put a credential in it: the app checks the sign-in with the
daemon, with the device code it keeps.

## Add a screen

1. Create `src/app/<path>.tsx`, whose default export is the screen. Build it
   from `Screen`, `Section` and `Row` in `src/ui.tsx`, so it scrolls under
   the native header, follows the system's text size and appearance, and
   reads well to a screen reader.
2. Give it a title in `src/app/_layout.tsx`.
3. Put the words for any new API state in `src/status.ts`, whose tables must
   name every value.
4. Run `just ts-check`, then open the screen with
   `pnpm --filter @piqueld/mobile android` or `ios`.

## Check a change

`just ts-check` formats, lints and type-checks the app with the rest of the
workspace. The `mobile (Android)` and `mobile (iOS)` CI jobs run
`just mobile-android` and `just mobile-ios` on pull requests marked ready.
To check that the JavaScript bundles for both platforms without building
them:

```console
pnpm --filter @piqueld/mobile bundle
```

## Troubleshooting

- **Gradle can't run `aapt2` on NixOS.** Gradle downloads its own, which
  NixOS can't run without `nix-ld`. The `android` shell points Gradle at the
  SDK's instead: build from inside it.
- **The app shows a red screen about Metro.** A debug build loads its
  JavaScript from Metro: start it with `pnpm --filter @piqueld/mobile start`.
  On an Android device or emulator, run `adb reverse tcp:8081 tcp:8081` too.
- **Android asks to find nearby devices.** On Android 17, a debug build asks
  for local network access to reach Metro; tap **Allow**. If you denied it,
  the app shows the red screen above: allow it in the app's settings. React
  Native's debug library declares that permission.
