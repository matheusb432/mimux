# Android app

[The product page](../android.md) describes what the app does.
`mimux-android` holds the app: [the library](../../crates/mimux-android/src/lib.rs), [its Slint screens](../../crates/mimux-android/ui/app.slint), [its languages](../../crates/mimux-android/src/language.rs), [its Brazilian Portuguese](../../crates/mimux-android/lang/pt_BR/LC_MESSAGES/mimux-android.po), [the process root on Android](../../crates/mimux-android/src/android.rs), and [the Gradle project](../../crates/mimux-android/android) that packages it.
[The architecture gate](../../xtask/src/verbs/check_structure.rs) classifies it as a native client.

## What builds where

On Linux the crate builds its screens and their state with no windowing backend, so the gates open no window and need no Android toolchain; `just check` and `just test` cover it on every box.
[The manifest](../../crates/mimux-android/Cargo.toml) adds Slint's Android backend, which draws with Skia, and the Android logger only when building for Android, which alone compiles the process root.
The tests reach Slint's testing backend and software renderer through dev-dependencies that every target but Android has.

The Android build lives in [the `android` recipes](../../just/android.justfile), which need Harbor's Android toolchain: the SDK and NDK that `ANDROID_HOME` and `ANDROID_NDK_ROOT` name, and cargo-ndk.
They build the Rust library with cargo-ndk for each ABI into the Gradle project's `jniLibs`, then run its Gradle wrapper; the recipe sets the environment Skia's and Slint's Android builds read.
Skia has no prebuilt libraries for 32-bit ARM or x86, so the first build of each ABI in a checkout compiles Skia from source, which takes minutes; later builds reuse it.
[gradle.properties](../../crates/mimux-android/android/gradle.properties) holds the application ID and the minimum API level, which both Gradle and the recipes read.

| Recipe | Does |
| -- | -- |
| `just android build [abi...]` | Release APKs for the given ABIs, every ABI by default, one APK each |
| `just android install <serial>` | Builds the APK for the device's ABI and installs it with `adb install -r` |
| `just android run <serial>` | Starts the installed app |
| `just android check <serial>` | [The device check](verification.md#android-app) |
| `just android lint` | Clippy on the library built for 32-bit ARM, then Android lint with warnings denied |
| `just android render` | PNGs from the software renderer, under `.artifacts/android-render/`: every home screen state and screen in both languages, and one state in each theme |

## Screens, components, and themes

- [The app window](../../crates/mimux-android/ui/app.slint) owns which screen shows and the Back key; each screen has a Slint file beside it.
- [The design tokens](../../crates/mimux-android/ui/theme.slint) hold the web app's five themes, its type scale, spacing and radii, and the `Theme` global that resolves the theme setting against the phone's light or dark setting. The app draws in Inter, which [the fonts directory](../../crates/mimux-android/fonts) bundles with its provenance.
- [The components](../../crates/mimux-android/ui/components) are domain-free: app bar and icon button, button, state tag, progress bar, notice, icons, and the tones that colour them. Screen-specific parts, such as the computer card and the settings rows, stay in their screen's file.
- [The home screen's state](../../crates/mimux-android/src/home.rs), `HomeState`, says which computers the phone has, what each is doing, and whether the phone is on their network; `HomeState::show` turns it into the view the home screen draws. The window's `wake-requested` callback names the computer whose Wake or Try again was pressed.
- [The theme setting's file](../../crates/mimux-android/src/theme.rs) keeps the setting in the app's data directory; [the process root](../../crates/mimux-android/src/android.rs) loads it at start and saves each choice the window's `theme-chosen` callback hands it.

Mark user-visible text with `@tr` and add its translation to the Brazilian Portuguese `.po` file; the build bundles translations into the library without context, and [the screen tests](../../crates/mimux-android/tests/screens.rs) read the screens in both languages.
The build uses Slint's `material` style, whose `Palette.color-scheme` follows the phone's light or dark setting; the `Theme` global reads it from there.
Slint's royalty-free licence asks for its `AboutSlint` credit on an About screen reachable from the app's top level; keep it there.

## Waking

[The product page](../android.md#waking) describes the behaviour; these own it:

- [The computer list](../../crates/mimux-android/src/computer_list.rs) parses `computers.toml` into typed computers, reusing the card address and wake target of [the wake decision](../../crates/mimux-models/src/terminal/remote_host/wake.rs), so a writer can copy a host's `[remote]` `wake` entry into it.
- [The phone's networks](../../crates/mimux-android/src/phone_network.rs) read the kernel's neighbour table and the interfaces' addresses into the `LocalNetwork`s that the wake decision's `RemoteHostWakeTarget::route` takes, as the server's reader does from its routing table.
- [The probe](../../crates/mimux-android/src/probe.rs) looks for a computer at its addresses within a bound.
- [The tracker](../../crates/mimux-android/src/tracker.rs) is the functional core: it decides when each look is due, what each answer means, and whether a press of Wake sends a packet, and holds the intervals and the wake's deadline.
- [The process root](../../crates/mimux-android/src/android.rs) is the shell: it reads the list and the networks again whenever the app comes to the front, runs the looks on their own threads, sends the packets through the shared [wake use case](../../crates/mimux-application/src/wake_on_lan/send_wake_packet.rs) and [UDP sender](../../crates/mimux-wake-on-lan/src/lib.rs), and logs what it read and sent under the `mimux` tag.

## Release key

Gradle signs the release build with the key whose properties file the `mimux.signing` Gradle property names; the recipes pass `MIMUX_ANDROID_SIGNING`, or `~/.config/mimux/android-signing/mimux-release.properties` when it is unset.
That file holds `storeFile`, relative to the file, `storePassword`, `keyAlias`, and `keyPassword`; the key and its passwords stay out of the repository.
Android installs an update only when its key matches the installed app's.

## Java

The manifest runs the framework's `NativeActivity`, which loads the library and calls its `android_main`, and declares that the app has no code of its own; Slint's backend loads its own Java helper.
A Java class, such as a service that calls into Rust, needs Java sources in the Gradle project and `android:hasCode` removed from [the manifest](../../crates/mimux-android/android/app/src/main/AndroidManifest.xml).
