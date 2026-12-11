# Android app

[The product page](../android.md) describes what the app does.
`mimux-android` holds the app: [the library](../../crates/mimux-android/src/lib.rs), [its Slint screens](../../crates/mimux-android/ui/app.slint), [its languages](../../crates/mimux-android/src/language.rs), [its Brazilian Portuguese](../../crates/mimux-android/lang/pt_BR/LC_MESSAGES/mimux-android.po), [the process root on Android](../../crates/mimux-android/src/android.rs), and [the Gradle project](../../crates/mimux-android/android) that packages it.
[The architecture gate](../../xtask/src/verbs/check_structure.rs) classifies it as a native client.

## What builds where

On Linux the crate builds its screens and their state with no windowing backend, so the gates open no window and need no Android toolchain; `just check` and `just test` cover it on every box.
[The manifest](../../crates/mimux-android/Cargo.toml) adds Slint's Android backend, which draws with Skia, and the Android logger only when building for Android, which alone compiles the process root.
The tests reach Slint's testing backend and software renderer through dev-dependencies that every target but Android has.

The Android build lives in [the `android` recipes](../../just/android.justfile), which need the Android SDK and NDK, at the versions [the app's Gradle build](../../crates/mimux-android/android/app/build.gradle.kts) names, in the folders `ANDROID_HOME` and `ANDROID_NDK_ROOT` name, and the cargo-ndk that [mise.toml](../../mise.toml) pins.
They build the Rust library with cargo-ndk for each ABI into the Gradle project's `jniLibs`, then run its Gradle wrapper; the recipe sets the environment Skia's and Slint's Android builds read.
Skia has no prebuilt libraries for 32-bit ARM or x86, so the first build of each ABI in a checkout compiles Skia from source, which takes minutes; later builds reuse it.
[gradle.properties](../../crates/mimux-android/android/gradle.properties) holds the application ID and the minimum API level, which both Gradle and the recipes read.

| Recipe | Does |
| -- | -- |
| `just android build [abi...]` | Release APKs for the given ABIs, every ABI by default, one APK each |
| `just android install <serial>` | Builds the APK for the device's ABI, installs it with `adb install -r`, and [writes the computer list](#the-computer-list) |
| `just android update` | [Updates the app on the attached phones](#updating-the-phone) whose build is of other sources |
| `just android computers <serial>` | [Writes the computer list](#the-computer-list) onto the device from this box's configuration |
| `just android run <serial>` | Starts the installed app |
| `just android check <serial>` | [The device check](verification.md#android-app) |
| `just android lint` | Clippy on the library built for 32-bit ARM, then Android lint with warnings denied |
| `just android render` | PNGs from the software renderer, under `.artifacts/android-render/`: every home screen state and screen in both languages, and one state in each theme |
| `just android page-check [output]` | [The wake relay's page check](#wake-relay) in headless WebKit, with screenshots under `.artifacts/android-relay-page/` by default |

## Updating the phone

`just android update`, which `just update` runs last, updates the app on each phone that adb reaches over USB and that already has the app installed; emulators, devices over wireless adb, and devices without the app are left alone, so the rule needs no configuration and a phone joins once the app was installed on it with `just android install`.
[The update](../../xtask/src/verbs/android.rs) repeats [the battery-optimisation exemption](#wake-relay), writes [the computer list](#the-computer-list), installs over the app, which keeps its data, and waits for `RelayService` to be in the foreground, which `BootReceiver` starts once the install replaced the app; if it is not, the update opens the app, which starts it, and presses Home.
Writing the list before the install leaves a phone whose write failed on its old build, so the next update retries the write.

Each release build carries a fingerprint of the sources it compiles after a `+` in its version name: the files Git tracks or would track, as they are on disk, under `mimux-android` and each workspace package it builds against, and the workspace's build files ([the fingerprint](../../xtask/src/verbs/android/source_fingerprint.rs) lists them).
A phone whose installed version name carries this checkout's fingerprint already runs these sources, and the update leaves it alone.
The update says in one line why it skips: the box lacks the Android toolchain, no phone qualifies, or a phone runs these sources.

In `just update` it runs after every other step, so whether it updates, skips, or fails, the rest of the update does what it did; a failure fails `just update` once the rest is done.
A `just update` that `mimux project deliver` runs with another box's build skips it, since that install compiles nothing; `just android update` on the box with the phone updates it then.

## The computer list

`just android install`, `just android computers <serial>`, and the update write `computers.toml` over adb through [the writer](../../xtask/src/verbs/android/computer_list.rs), which pulls the device's present list, runs the checkout's `mimux-server phone-computers` on it, and pushes the result; `just update` hands it the server it just built in `MIMUX_SERVER_EXE`, and otherwise the writer builds one into `target/install`.
[The server's command](../../crates/mimux-server/src/phone_computer_list.rs) lists each machine whose [wake entry](../connections.md#waking-a-host) this box's `[remote]` configuration holds, this box's own entry first, at the addresses the app looks at: for another host, the home-network address the server kept for it and the Tailscale address of the machine its `ssh` configuration connects to, or that name when Tailscale does not list the machine; for this box, its own address on the network the wake entry names and its own Tailscale address.
It prints one line for each machine it leaves out, without a wake entry or an address, and the list holds no other computers.
It also writes `page_origins`, the pages whose WebTransport sessions [the relay](#wake-relay) admits: the Tailscale HTTPS origin, `https://` and the `MagicDNS` name, of this box and of each `[remote]` host whose `ssh` configuration connects to a machine Tailscale lists, as Mimux's Tailscale Serve mapping serves the app there; when Tailscale's status is unreadable or names none of them, it keeps the pages the device's present list names, or leaves the key out when that list names none, and says which.
[The write's decision](../../crates/mimux-models/src/phone_computer_list.rs) gives each computer the kind the device's list gave a computer of its name, as the configuration gives none, and `desktop` otherwise; a present list that does not parse gives no kinds, which the command says.
The file starts with a comment naming the box whose configuration it came from.

## Screens, components, and themes

- [The app window](../../crates/mimux-android/ui/app.slint) owns which screen shows and the Back key; each screen has a Slint file beside it.
- [The design tokens](../../crates/mimux-android/ui/theme.slint) hold the web app's five themes, its type scale, spacing and radii, and the `Theme` global that resolves the theme setting against the phone's light or dark setting. The app draws in Inter, which [the fonts directory](../../crates/mimux-android/fonts) bundles with its provenance.
- [The components](../../crates/mimux-android/ui/components) are domain-free: app bar and icon button, button, state tag, progress bar, notice, icons, and the tones that colour them. Screen-specific parts, such as the computer card and the settings rows, stay in their screen's file.
- [The home screen's state](../../crates/mimux-android/src/home.rs), `HomeState`, says which computers the phone has, what each is doing, and whether the phone is on their network; `HomeState::show` turns it into the view the home screen draws, and `RelayStatus::show` fills the relay line at its bottom. The window's `wake-requested` callback names the computer whose Wake or Try again was pressed.
- [The theme setting's file](../../crates/mimux-android/src/theme.rs) keeps the setting in the app's data directory; [the process root](../../crates/mimux-android/src/android.rs) loads it at start and saves each choice the window's `theme-chosen` callback hands it.

Mark user-visible text with `@tr` and add its translation to the Brazilian Portuguese `.po` file; the build bundles translations into the library without context, and [the screen tests](../../crates/mimux-android/tests/screens.rs) read the screens in both languages.
The build uses Slint's `material` style, whose `Palette.color-scheme` follows the phone's light or dark setting; the `Theme` global reads it from there.
Slint's royalty-free licence asks for its `AboutSlint` credit on an About screen reachable from the app's top level; keep it there.

## Waking

[The product page](../android.md#waking) describes the behaviour; these own it:

- [The computer list](../../crates/mimux-models/src/phone_computer_list.rs) is the typed list of computers, reusing the card address and wake target of [the wake decision](../../crates/mimux-models/src/terminal/remote_host/wake.rs); [its TOML](../../crates/mimux-wire/src/phone_computer_list.rs) is `computers.toml`'s format, and [the list file](../../crates/mimux-android/src/computer_list.rs) is where the app finds it.
- [The phone's networks](../../crates/mimux-android/src/phone_network.rs) read the kernel's neighbour table and the interfaces' addresses into the `LocalNetwork`s that the wake decision's `RemoteHostWakeTarget::route` takes, as the server's reader does from its routing table.
- [The probe](../../crates/mimux-android/src/probe.rs) looks for a computer at its addresses within a bound.
- [The tracker](../../crates/mimux-android/src/tracker.rs) is the functional core: it decides when each look is due, what each answer means, and whether a press of Wake sends a packet, and holds the intervals and the wake's deadline. It and the watch measure them on [the boot clock](../../crates/mimux-android/src/boot_clock.rs), which runs on while the phone suspends between the relay's reads.
- [The watch](../../crates/mimux-android/src/watch.rs) is the shell the home screen and the wake relay share in the app's process: it reads the list again when the app comes to the front, after a pause in reads, or once the file's modification time or length changed, moves the tracker on whenever one of them reads it, so the phone looks for its computers only while one of them shows them, runs the looks on their own threads, sends the packets through the shared [wake use case](../../crates/mimux-application/src/wake_on_lan/send_wake_packet.rs) and [UDP sender](../../crates/mimux-wake-on-lan/src/lib.rs), and logs what it read and sent under the `mimux` tag. Its `WatchPorts` are where the tests put stand-ins for the networks, looks, and packets.
- [The process root](../../crates/mimux-android/src/android.rs) makes the one watch both roots share and shows the watch and the relay on the home screen every second while the app is in front.

## Wake relay

[The product page](../android.md#wake-relay) describes the behaviour; these own it:

- [The relay](../../crates/mimux-android/src/relay/mod.rs) holds its port, how often it looks for the phone's tailnet address, its status, its settings, and the thread that runs [its listener](../../crates/mimux-android/src/relay/server.rs), which serves the page, its cards, the fonts, `POST /computers/{name}/wake`, and `GET /certificates`, and bounds connections, header reads, and connection lifetimes.
- [The access rule](../../crates/mimux-android/src/relay/access.rs) turns away a request addressed to a host other than the phone's tailnet address or a tailnet name, a wake whose `Origin` is not the page's own, and a WebTransport session whose `Origin` is not an admitted page: one the computer list's `page_origins` names, or without that key any HTTPS origin under `ts.net`. `RelaySettings::page_origins` replaces the list with fixed origins, as the tests do for a page on the loopback address, and `RelaySettings::wall_clock` is the clock the certificates and sessions follow, which the tests set behind the real one. [The wake limit](../../crates/mimux-android/src/relay/wake_limit.rs) bounds wakes a minute across the page and the sessions.
- [The WebTransport listener](../../crates/mimux-android/src/relay/web_transport.rs) binds UDP at the HTTP listener's address and port and admits sessions at the protocol's path whose authority passes the host rule and whose `Origin` passes the page rule. It answers [the session protocol](../../crates/mimux-models/src/phone_relay.rs) in [its JSON](../../crates/mimux-wire/src/phone_relay.rs) within the frames of [the shared framing](../../crates/mimux-wire/src/streaming.rs): a watch stream, whose hello it answers with the certificates and the state and each read with the state after `ComputerWatch::read`, listing the certificates again first when they changed; and a wake stream, which it answers with one outcome. Without a certificate directory, or when the directory or the UDP bind fails, the HTTP listener runs alone and the log says why; the listener tries the bind again at each certificate check. It bounds handshakes, streams per session, and QUIC keep-alive and idle time.
- [The session book](../../crates/mimux-android/src/relay/sessions.rs) decides from the wall clock which sessions end: one quiet too long or open too long, checked whenever a session sends a frame or opens a stream and whenever a new session arrives, and at the cap the session quiet longest, which gives way to the new one. The phone's CPU sleeps between packets while only the Wi-Fi lock is held, so no decision waits on a timer of the relay's; the address check also sweeps while the CPU is awake.
- [The certificate schedule](../../crates/mimux-android/src/relay/certificates.rs) is the functional core of the certificates: weekly slots aligned to the Unix epoch, each slot's validity window, which certificate to serve, which to mint, which to prune, and which to list, all from the wall clock. It prunes a certificate once it expired, keeps unexpired ones outside the schedule, such as those minted before the clock jumped back, up to as many as the schedule holds, preferring those valid soonest, and lists at most the protocol's count, those valid now first. [The certificate store](../../crates/mimux-android/src/relay/certificate_store.rs) keeps each certificate with its key in one PEM file named by its window in `relay-certificates/` of the app's internal files directory, written to a temporary file and renamed, and deletes leftovers and unreadable files as it loads; the relay brings the set up to the wall clock at each session request and on a timer, and serves another certificate through `Endpoint::reload_config` once the week changed.
- [The snapshot](../../crates/mimux-android/src/relay/snapshot.rs) puts the home screen's state and the watch's wake outcomes in the protocol's terms.
- [The page](../../crates/mimux-android/src/relay/page.rs), with [its style](../../crates/mimux-android/src/relay/page.css) and [its script](../../crates/mimux-android/src/relay/page.js), draws the Cards look from the theme's tokens; [its wording](../../crates/mimux-android/src/relay/wording.rs) takes Brazilian Portuguese from the app's `.po` file, which also holds the page's own messages.
- [The Java classes](../../crates/mimux-android/android/app/src/main/java/com/mimux/android): `MainActivity` extends `NativeActivity` and starts `RelayService`, the foreground service that holds a Wi-Fi lock and calls the library's `startRelay` over JNI with the external files directory, which holds the computer list, and the internal files directory, which holds the certificates; `BootReceiver` starts the service at boot and after an install replaced the app. [The manifest](../../crates/mimux-android/android/app/src/main/AndroidManifest.xml) declares them, the `specialUse` service type, and their permissions, and [its resources](../../crates/mimux-android/android/app/src/main/res) hold the notification's words and icon.

The app is exempt from battery optimisation on the home phone, so Doze leaves its network open with the screen off.
After installing the app on a phone for the first time, exempt it with:

```sh
adb -s <serial> shell dumpsys deviceidle whitelist +com.mimux.android
```

`adb shell dumpsys deviceidle whitelist` lists the exempt apps.

Measured on the home phone:

- After a reboot of the phone, `BootReceiver` started the relay with no app opened, and its page answered 18 s after boot completed.
- Through 24 h 22 min on battery, while Doze reached light idle only, the relay's process and foreground service ran without a restart and held the Wi-Fi lock. The screen stayed off for the first 23 h 41 min, until the app was opened by hand from the launcher, and the listener logged page reads only after that opening. Wi-Fi dropped once for 16 min despite the lock and came back at one of Doze's maintenance windows; the page cannot be reached during such a drop.
- The phone's own power monitor, separate from battery optimisation, can put apps to sleep; Mimux is exempt from it on the home phone.

Checks:

- [The relay tests](../../crates/mimux-android/tests/relay.rs) drive the listener over TCP on the loopback address, in front of [a fixture](../../crates/mimux-android/tests/support/relay_fixture.rs) whose networks, looks, and packets are stand-ins and whose certificates live in a directory of its own; `just test` runs them.
- [The WebTransport tests](../../crates/mimux-android/tests/relay_web_transport.rs) reach that fixture with a native wtransport client that pins the hashes `GET /certificates` lists: admission by origin and path, hello, reads and wakes, the wake limit shared with the page, the session cap, certificates that outlive a restart from the same directory, and the certificate served once the relay's clock enters a new week; `just test` runs them too. The schedule's and the session book's decisions have unit tests beside them, with fixed times.
- `just android page-check` runs [the page check](../../crates/mimux-android/tests/relay_page.rs) in headless WebKit at the iPhone 11's size against that fixture, in both languages and colour schemes, through a wake's progress and outcome and off the home network.
- [The web app's home phone and device lock checks](verification.md#client-and-browser-changes) start the relay through the library's public `Relay::start`, `RelaySettings`, and `WatchPorts` from [their own stand-in](../../benchmarks/browser/src/home_phone_relay.rs), so the library also builds on a desktop host outside its tests.
- On a device, `adb shell dumpsys activity services com.mimux.android` shows `RelayService` with `isForeground=true`, and the app's log says `wake relay: Listening` with the address, or `NoTailnetAddress` on an emulator, which has no tailnet, then `the wake relay takes WebTransport sessions at` the same address. `curl http://<address>/certificates` from a box on the tailnet lists the certificates.

## Release key

Gradle signs the release build with the key whose properties file the `mimux.signing` Gradle property names; the recipes pass `MIMUX_ANDROID_SIGNING`, and [`just android build`](../../just/android.justfile), which `install` and `update` run, stops when it is unset or names no file.
That file holds `storeFile`, relative to the file, `storePassword`, `keyAlias`, and `keyPassword`; the key and its passwords stay out of the repository.
Android installs an update only when its key matches the installed app's.

## Java

`MainActivity` extends the framework's `NativeActivity`, which loads the library and calls its `android_main`; Slint's backend loads its own Java helper.
Java calls into the library through `native` methods whose Rust side, in [the process root](../../crates/mimux-android/src/android.rs), is an exported `Java_com_mimux_android_<Class>_<method>` function built on the `jni` crate that Slint's backend also uses.
Change a method's Java declaration and its Rust function together: Java finds the function by its name alone, so a function whose parameters differ from the declaration's reads arguments that are not there, and the process can crash as the service starts the relay.
