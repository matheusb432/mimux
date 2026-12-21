# Android app

[The product page](../android.md) describes what the app does.
`mimux-android` holds the app: [the library](../../crates/mimux-android/src/lib.rs), [its Slint screens](../../crates/mimux-android/ui/app.slint), [its languages](../../crates/mimux-android/src/language.rs), [its Brazilian Portuguese](../../crates/mimux-android/lang/pt_BR/LC_MESSAGES/mimux-android.po), [the process root on Android](../../crates/mimux-android/src/android.rs), and [the Gradle project](../../crates/mimux-android/android) that packages it.
[The architecture gate](../../xtask/src/verbs/check_structure.rs) classifies it as a native client.

## What builds where

On Linux, the crate builds the screens and their state without a windowing backend. Both `just check` and `just test` cover it on every box without opening a window or requiring the Android toolchain.
[The manifest](../../crates/mimux-android/Cargo.toml) adds Slint’s Skia-based Android backend and the Android logger for Android builds, which also compile the process root.
On other targets, the tests use Slint’s testing backend and software renderer through dev-dependencies.

[The Android recipes](../../just/android.justfile) require the SDK and NDK versions specified by [the app's Gradle build](../../crates/mimux-android/android/app/build.gradle.kts) in `ANDROID_HOME` and `ANDROID_NDK_ROOT`, respectively. They also require the cargo-ndk version pinned in [mise.toml](../../mise.toml).
The recipes set the environment for Skia and Slint, use cargo-ndk to build the Rust library into the Gradle project’s `jniLibs` for each ABI, then run the Gradle wrapper.
Skia has no prebuilt libraries for 32-bit ARM or x86. The first build of each ABI in a checkout takes minutes to compile Skia from source. Later builds reuse it.
[gradle.properties](../../crates/mimux-android/android/gradle.properties) holds the application ID and the minimum API level, which both Gradle and the recipes read.

| Recipe | Does |
| -- | -- |
| `just android build [abi...]` | Release APKs for the given ABIs, every ABI by default, one APK each |
| `just android install <serial>` | Builds the APK for the device's ABI, installs it with `adb install -r`, and [writes the computer list](#the-computer-list) |
| `just android update` | [Publishes the release on this box and updates eligible USB phones](#updating-the-phone) |
| `just android computers <serial>` | [Writes the computer list](#the-computer-list) onto the device from this box's configuration |
| `just android run <serial>` | Starts the installed app |
| `just android check <serial>` | [The device check](verification.md#android-app) |
| `just android lint` | Clippy on the library built for 32-bit ARM, then Android lint with warnings denied |
| `just android render` | PNGs from the software renderer, under `.artifacts/android-render/`: every home screen state and screen in both languages, and one state in each theme |
| `just android page-check [output]` | [The wake relay's page check](#wake-relay) in headless WebKit, with screenshots under `.artifacts/android-relay-page/` by default |

## Updating the phone

`just android update` publishes the signed app on this box even with no phone attached or no adb.
`just update` runs it last and reports a failure after the other steps have finished.
A box without the Android toolchain skips this step, as does a box installing another box's build through `mimux project deliver`.

### Publishing a release

[The build counter](../../xtask/src/verbs/android/version.rs) reserves increasing Android version codes across checkouts on this box, even for builds started in the same second. Reusing a build keeps its code.
The version name includes a [source fingerprint](../../xtask/src/verbs/android/source_fingerprint.rs) after `+`. It covers the files Git tracks or would track, as they are on disk, under `mimux-android` and the workspace packages it builds against, plus workspace build files.
[The update recipe](../../xtask/src/verbs/android.rs) publishes both ARM builds. It can reuse this checkout's last Gradle release if its fingerprint matches and its APKs are present for both architectures.
For reuse, the build must match or supersede both the published version and the versions found on eligible USB phones.
[The publisher](../../xtask/src/verbs/android/release.rs) reads Gradle's `output-metadata.json` and passes the release's APKs to [the server's local publish command](backend.md#android-app-releases).
For both publishing and writing the computer list, [the server helper](../../xtask/src/verbs/android/server.rs) uses the binary `just update` supplies in `MIMUX_SERVER_EXE` or builds the checkout's server into `target/install`.

### Self-update over Tailscale

[The app](../../crates/mimux-android/src/update.rs) checks the HTTPS servers listed in `page_origins` in [the computer list](#the-computer-list) at startup, when the server list changes, periodically in the foreground, and on return after a gap. Checks run one at a time and require at least one listed origin.
It offers the highest version code above the installed code with an APK for the installed app's ABI. The first server wins a tie.
[The home screen](../../crates/mimux-android/ui/home.slint) shows the version name and [the steps to install it](../android.md#updating-over-tailscale).

[Updater](../../crates/mimux-android/android/app/src/main/java/com/mimux/android/Updater.java) limits response sizes and transfer time, sets connection and read timeouts and declines redirects.
Tapping **Update** opens Android's install permission setting if needed. With permission, the tap starts streaming the APK into a `PackageInstaller` session for this app.
[The manifest](../../crates/mimux-android/android/app/src/main/AndroidManifest.xml) declares `REQUEST_INSTALL_PACKAGES` and [InstallReceiver](../../crates/mimux-android/android/app/src/main/java/com/mimux/android/InstallReceiver.java), which opens Android's confirmation and reports the result.
[The Rust bridge](../../crates/mimux-android/src/android/updater.rs) connects these Java calls to the update worker and maps the installer result back to the home screen.

### USB-started automatic updates

[Unattended updates](../android.md#unattended-updates-on-android-81) describes setup and lifetime.
[The management script](../../crates/mimux-android/auto-update/manage.sh) compiles the helper independently of the APK and starts it under the debugging shell on Android 8.1. [The worker](../../crates/mimux-android/auto-update/AutoUpdate.java) pulls from the publishing host and stages a bounded download in the shell’s private directory. [The installer](../../crates/mimux-android/auto-update/MimuxPackage.java) uses Android 8.1’s package parser to check both APKs and confirms the installed version after replacement.
See [Android verification](verification.md#android-app) for the signed upgrade check.

### USB updates

After publishing, the recipe installs the same build over adb on USB phones that already have the app and whose installed fingerprint differs. It skips emulators and wireless adb devices.
It renews [the battery optimisation exemption](#wake-relay) and refreshes [USB-managed computer lists](#the-computer-list) before installing, so a failed write leaves the old build in place for a retry.
It waits for `RelayService` to reach the foreground. If that takes too long it opens the app to start the service, checks again and presses Home.

## The computer list

[In-app setup](../android.md#the-computer-list) uses [the editor](../../crates/mimux-android/src/editor.rs) to save a reviewed list by rename. The first comment marks the file as phone-managed so automatic USB updates preserve it. Explicit USB sync replaces that file.
`mimux wake --qr` uses the server's `phone-computers --qr` to encode a fresh list as TOML. [The camera bridge](../../crates/mimux-android/src/android/scanner.rs) opens the embedded ZXing scanner through MainActivity and returns the decoded text to Slint for review.

`just android install`, `just android computers <serial>` and [USB updates of USB-managed lists](#usb-updates) write `computers.toml` over adb through [the writer](../../xtask/src/verbs/android/computer_list.rs), which pulls the device's present list, runs the checkout's `mimux-server phone-computers` on it and pushes the result.
[The server command](../../crates/mimux-server/src/phone_computer_list.rs) lists computers with a [wake entry](../waking-computers.md#wake-a-computer) in this box’s `[remote]` configuration and puts this box first. For a remote host it uses the saved home-network address and the Tailscale address of the machine reached by SSH, falling back to the hostname if Tailscale has no entry. For this box it uses the address on the network named in the wake entry and its own Tailscale address.
The command prints one line for each computer it omits because it lacks a wake entry or an address.
It writes `page_origins` from [the configured HTTPS proxy](../connections.md#your-own-https-address) and the Tailscale HTTPS names of this box and its `[remote]` hosts that SSH resolves to machines Tailscale lists. When it finds no origins, it retains the device's list of pages if present.
[The merge](../../crates/mimux-models/src/phone_computer_list.rs) preserves the kind from the device’s list for each matching computer name and defaults to `desktop`. If the existing list fails to parse, the command reports that and uses the default for every computer.
The file starts with a comment naming the box whose configuration it came from.

## Screens, components, and themes

- [The app window](../../crates/mimux-android/ui/app.slint) owns which screen shows and the Back key; each screen has a Slint file beside it.
- [The design tokens](../../crates/mimux-android/ui/theme.slint) hold the web app's five themes, its type scale, spacing and radii, and the `Theme` global that resolves the theme setting against the phone's light or dark setting. The app draws in Inter, which [the fonts directory](../../crates/mimux-android/fonts) bundles with its provenance.
- [The components](../../crates/mimux-android/ui/components) are domain-free: app bar and icon button, button, state tag, progress bar, notice, icons, and the tones that colour them. Screen-specific parts, such as the computer card and the settings rows, stay in their screen's file.
- [`HomeState`](../../crates/mimux-android/src/home.rs) records the phone’s computer list, each computer’s status, and whether the phone is on the computers’ network. `HomeState::show` prepares the home screen’s view, and `RelayStatus::show` prepares the relay status at the bottom. The window’s `wake-requested` callback identifies the computer selected with Wake or Try again.
- [The theme setting's file](../../crates/mimux-android/src/theme.rs) keeps the setting in the app's data directory; [the process root](../../crates/mimux-android/src/android.rs) loads it at start and saves each choice the window's `theme-chosen` callback hands it.

Mark user-visible text with `@tr` and add its translation to the Brazilian Portuguese `.po` file; the build bundles translations into the library without context, and [the screen tests](../../crates/mimux-android/tests/screens.rs) read the screens in both languages.
The build uses Slint's `material` style, whose `Palette.color-scheme` follows the phone's light or dark setting; the `Theme` global reads it from there.
Slint's royalty-free licence asks for its `AboutSlint` credit on an About screen reachable from the app's top level; keep it there.

## Waking

[The product page](../android.md#waking) describes how waking works in the app.

- [The computer list](../../crates/mimux-models/src/phone_computer_list.rs) is the typed list of computers, reusing the card address and wake target of [the wake decision](../../crates/mimux-models/src/terminal/remote_host/wake.rs); [its TOML](../../crates/mimux-wire/src/phone_computer_list.rs) is `computers.toml`'s format, and [the list file](../../crates/mimux-android/src/computer_list.rs) is where the app finds it.
- [The phone's networks](../../crates/mimux-android/src/phone_network.rs) read the kernel's neighbour table and the interfaces' addresses into the `LocalNetwork`s that the wake decision's `RemoteHostWakeTarget::route` takes, as the server's reader does from its routing table.
- [The probe](../../crates/mimux-android/src/probe.rs) tries a computer’s addresses in parallel. The tracker selects the shorter timeout when the phone has a wake route to that computer.
- [The tracker](../../crates/mimux-android/src/tracker.rs) schedules probes, interprets their results, and decides whether pressing Wake sends a packet. It also defines the probe intervals and wake deadline. The tracker and watch use [the boot clock](../../crates/mimux-android/src/boot_clock.rs), which keeps running while the phone suspends between relay reads.
- [The watch](../../crates/mimux-android/src/watch.rs) is shared by the home screen and wake relay in the same process. It reloads the computer list when the app comes to the foreground, after a pause in reads, or when the file’s modification time or length changes. Reads from either caller advance the tracker, so the phone probes computers while either caller displays them. The watch probes on separate threads, sends packets through the shared [wake use case](../../crates/mimux-application/src/wake_on_lan/send_wake_packet.rs) and [UDP sender](../../crates/mimux-wake-on-lan/src/lib.rs), and logs reads and sends under the `mimux` tag. Tests use `WatchPorts` to substitute network discovery, probes, and packet sends.
- [The process root](../../crates/mimux-android/src/android.rs) shares the watch between the two roots. While the app is in front, a completed check or failed packet send wakes the Android event loop to display a fresh snapshot. The timer drives scheduled checks, elapsed time and service status.

## Wake relay

[The product page](../android.md#wake-relay) describes how the wake relay works in the app.

- [The relay](../../crates/mimux-android/src/relay/mod.rs) manages settings, status, the port, and the interval for checking the phone’s tailnet address. Its thread runs [its listener](../../crates/mimux-android/src/relay/server.rs), which serves the page, cards, fonts, `POST /computers/{name}/wake`, and `GET /certificates`. The listener limits connections, header reads, and connection lifetimes. At each address check it also asks the kernel whether TCP still accepts connections. If the phone has lost the address or the socket has stopped listening, the relay closes both listeners and retries on the next check.
- [The access rule](../../crates/mimux-android/src/relay/access.rs) turns away a request addressed to a host other than the phone's tailnet address or a tailnet name, a wake whose `Origin` is not the page's own, and a WebTransport session whose `Origin` is not among the computer list's `page_origins`. `RelaySettings::page_origins` replaces the list with fixed origins, as the tests do for a page on the loopback address, and `RelaySettings::wall_clock` is the clock the certificates and sessions follow, which the tests set behind the real one. [The wake limit](../../crates/mimux-android/src/relay/wake_limit.rs) bounds wakes a minute across the page and the sessions.
- [The WebTransport listener](../../crates/mimux-android/src/relay/web_transport.rs) binds UDP at the HTTP listener’s address and port. It checks the session path, authority, and `Origin` against the protocol path and access rules. It serves [the session protocol](../../crates/mimux-models/src/phone_relay.rs) using [its JSON](../../crates/mimux-wire/src/phone_relay.rs) and [the shared framing](../../crates/mimux-wire/src/streaming.rs). On a watch stream, it responds to hello with certificates and state, then to each read with the state from `ComputerWatch::read`, preceded by certificates if they changed. A wake stream gets one outcome. If the certificate directory is missing or unusable, or the UDP bind fails, the HTTP listener runs on its own and logs the reason. The listener retries the bind at each certificate check. If the WebTransport endpoint stops accepting sessions, the relay brings that check forward and keeps serving HTTP. It limits handshakes, streams per session, and QUIC keep-alive and idle times.
- [The session book](../../crates/mimux-android/src/relay/sessions.rs) uses the wall clock to expire sessions that have been idle or open too long. It checks when a session sends a frame or opens a stream and when a new session arrives. At capacity it evicts the session that has been idle longest. The CPU can sleep between packets while the relay holds the Wi-Fi lock, so expiration checks happen on those events and during address checks while the CPU is awake.
- [The certificate schedule](../../crates/mimux-android/src/relay/certificates.rs) divides time into weeks aligned to the Unix epoch. It uses the wall clock to determine each slot’s validity window and which certificates to serve, mint, prune, or list. It drops expired certificates and retains up to the schedule’s capacity of unexpired certificates outside the schedule, such as those minted before the clock moved back, preferring those valid soonest. It lists up to the protocol limit, with currently valid certificates first. [The certificate store](../../crates/mimux-android/src/relay/certificate_store.rs) writes each certificate and key to a temporary PEM file, then renames it for its validity window in `relay-certificates/` under the app’s internal files directory. It deletes leftover and unreadable files on load. The relay updates the set on each session request and on a timer. It passes the current configuration to `Incoming::accept_with` so the request that triggers a weekly switch gets the new certificate too.
- [The snapshot](../../crates/mimux-android/src/relay/snapshot.rs) puts the home screen's state and the watch's wake outcomes in the protocol's terms.
- [The page](../../crates/mimux-android/src/relay/page.rs), with [its style](../../crates/mimux-android/src/relay/page.css) and [its script](../../crates/mimux-android/src/relay/page.js), draws the Cards look from the theme's tokens; [its wording](../../crates/mimux-android/src/relay/wording.rs) takes Brazilian Portuguese from the app's `.po` file, which also holds the page's own messages.
- In [the Java package](../../crates/mimux-android/android/app/src/main/java/com/mimux/android), `MainActivity` extends `NativeActivity` and starts `RelayService`. This foreground service holds a Wi-Fi lock and calls the library’s `startRelay` over JNI, passing the external files directory for the computer list and the internal files directory for certificates. [`BootReceiver`](../../crates/mimux-android/android/app/src/main/java/com/mimux/android/BootReceiver.java) starts the service at boot and on `MY_PACKAGE_REPLACED` after an update. [The manifest](../../crates/mimux-android/android/app/src/main/AndroidManifest.xml) declares these classes, the `specialUse` service type, and their permissions. [The resources](../../crates/mimux-android/android/app/src/main/res) supply the notification text and icon.

Android's Doze mode can suspend the relay's network access while the screen is off.
After the first install, run this command on an authorised device to exempt Mimux from battery optimisation.

```sh
adb -s <serial> shell dumpsys deviceidle whitelist +com.mimux.android
```

`adb -s <serial> shell dumpsys deviceidle whitelist` lists the exempt apps.
A device manufacturer's power manager can still put the app to sleep. The relay is unreachable if Wi-Fi drops, even while the service holds its Wi-Fi lock.

### Relay checks

- [The relay tests](../../crates/mimux-android/tests/relay.rs) exercise the TCP listener on loopback. [The fixture](../../crates/mimux-android/tests/support/relay_fixture.rs) substitutes network discovery, probes, and packet sends, and stores certificates in a separate directory. Run the tests with `just test`.
- [The WebTransport tests](../../crates/mimux-android/tests/relay_web_transport.rs) connect to the same fixture using a native wtransport client that pins the hashes from `GET /certificates`. They cover admission by origin and path, hello, reads, wakes, the wake limit shared with the page, and the session cap. They also check that certificates survive a restart using the same directory and that the relay serves a new certificate when its clock enters a new week. Run these with `just test`. Unit tests beside the certificate schedule and session book use fixed times.
- `just android page-check` runs [the page check](../../crates/mimux-android/tests/relay_page.rs) in headless WebKit at a phone viewport of 414 × 896 CSS pixels against that fixture, in both languages and colour schemes, through a wake's progress and outcome and off the home network.
- [The web app's home phone and device lock checks](verification.md#client-and-browser-changes) start the relay through the library's public `Relay::start`, `RelaySettings`, and `WatchPorts` from [their own stand-in](../../benchmarks/browser/src/home_phone_relay.rs), so the library also builds on a desktop host outside its tests.
- On a device, check for `RelayService` with `isForeground=true` in `adb -s <serial> shell dumpsys activity services com.mimux.android`. Without a tailnet address, the app logs `NoTailnetAddress`. With one, look for `wake relay: Listening` and `the wake relay takes WebTransport sessions at` with the same address. From a box on the tailnet, `curl http://<address>/certificates` lists the certificates.

## Release key

[`just android build`](../../just/android.justfile) passes `MIMUX_ANDROID_SIGNING` to Gradle as `mimux.signing` and stops if the variable is unset or names no file. Gradle signs the release with the key the file specifies.
That file holds `storeFile`, relative to the file, `storePassword`, `keyAlias`, and `keyPassword`; the key and its passwords stay out of the repository.
Android installs an update only when its key matches the installed app's.

## Java

`MainActivity` extends the framework's `NativeActivity`, which loads the library and calls its `android_main`; Slint's backend loads its own Java helper.
Java calls into the library through `native` methods whose Rust side, in [the process root](../../crates/mimux-android/src/android.rs), is an exported `Java_com_mimux_android_<Class>_<method>` function built on the `jni` crate that Slint's backend also uses.
Change a method’s Java declaration and Rust function together. Java finds the function by name alone, so a function with a mismatched signature can read arguments that are absent and crash the process when the service starts the relay.
