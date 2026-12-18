# Mimux for Android

Install Mimux for Android on a phone that stays on your home network so it can wake your computers. The app opens to your computer list and uses the same themes as the web app. Use the web app for terminals.

![The home screen with a computer asleep in the Paper and Mimux themes, and the theme setting](android/home-and-settings.png)

## Screens

- **Home** shows a card for each computer in [the phone's computer list](#the-computer-list), with its state as a tag: **Checking…**, **Awake**, **Asleep or off**, **Unknown**, **Waking**, or **Didn't wake**.
  On opening or returning to the app, each card shows **Checking…** until its own result arrives. A [wake](#waking) in progress stays visible.
  When the check finishes, a computer that is asleep, off or unknown offers **Wake**.
  The cards scroll when they outgrow the screen.
  A phone with no computer list, or an empty one, says how to add computers.
  The gear button at its top opens **Settings**.
- **Settings** holds the theme setting and a link to **About**.
- **About** shows what the app is and Slint's credit, which the toolkit's royalty-free licence asks for.

**Back** at the top of a screen, or the phone's Back key, goes up a level, from About to Settings and from Settings home; the phone's Back key on the home screen closes the app.

## The computer list

After [installing the APK](#installing), open Mimux and tap **Add computer**. You can set up the list without a USB cable or adb.

### Scan from a computer

1. On a computer with [wake entries](connections.md#waking-a-host), run `mimux wake --qr`. Check the names printed above the code. Zoom out until the whole code fits without wrapping.
2. Tap **Scan QR code** on the phone, allow camera access and point it at the terminal.
3. Review the computers and the HTTPS servers you want to trust for wake requests and app updates. Tap **Import** to save, or go back to cancel.

Scanning adds computers and servers to the list. A matching computer name updates its network details and keeps its desktop or laptop icon. Computers missing from the code stay on the phone.

### Add by hand

Enter the computer name, choose **Desktop** or **Laptop**, and copy the two MAC addresses from the computer's [wake entry](connections.md#waking-a-host). Use the computer's network card for **Computer MAC** and the home gateway for **Router MAC**. Enter the IP addresses or host names the phone can reach, separated by commas. For example, use `192.168.1.10, desk`.
The optional trusted servers apply to the whole list. Enter HTTPS addresses such as `https://desk.example.ts.net`, separated by commas. Tap **Save**.
Use the edit button on a card to change a computer or remove it after confirmation.

### File and USB sync

The app stores `computers.toml` in its external files directory, `/sdcard/Android/data/com.mimux.android/files/`. A list with one computer looks like this.

```toml
[[computers]]
name = "desk"
kind = "desktop"
mac = "00:11:22:33:44:55"
home_gateway_mac = "66:77:88:99:aa:bb"
addresses = ["192.168.1.10", "desk"]
```

Use the MAC addresses from the [computer's `wake` configuration](connections.md#waking-a-host). Set `mac` to the address of the computer's network card that listens for wake packets and `home_gateway_mac` to the router's MAC address.
`kind`, `desktop` or `laptop`, picks the card's icon and defaults to `desktop`.
`addresses` are IP addresses or host names, such as a tailnet name, where the app looks for the computer.
An optional `page_origins = ["https://desk.example.ts.net", …]` before the computers names the web app's pages whose sessions [the wake relay](#wake-relay) admits and the servers the app checks for [updates](#updating-over-tailscale).
The app reloads the list when it comes to the foreground. If the home screen or [the relay's page](#wake-relay) is showing computers, changes to the file appear within seconds. The app ignores unknown keys. If parsing fails, it shows an empty computer list on Home and logs the error under the `mimux` tag.
Automatic USB updates keep lists saved or imported on the phone. To replace the list with the computer's [wake configuration](agents/android.md#the-computer-list) and resume automatic sync, run `just android computers <adb serial>` from that computer.

## Waking

The app looks for each computer when it comes to the front and every 15 seconds while Home is visible. It tries to open TCP connections to the computer's SSH port at all its addresses in parallel. At home it retries a missed connection within a short check. Away from home it allows a few seconds for slower routes.
A computer that accepts or refuses the connection shows as awake. If it does not answer, or its local address does not answer, it shows as asleep or off. If the phone cannot try any address, such as when it is offline, the computer shows as unknown.

Wake sends the computer's wake packet out of the phone's Wi-Fi interface, from its address there to that network's broadcast address, as `mimux wake` does, so Tailscale's VPN on the phone does not carry it.
The card then fills a bar towards the half minute a wake usually takes while the app looks for the computer every few seconds, and shows how long the wake took once it answers.
After three minutes without an answer, it says what to check and offers **Try again**.
Only Wake and Try again send a packet; [the tracker](../crates/mimux-android/src/tracker.rs) owns the timings.

Measured with a laptop suspended to sleep and woken through its wired card: the home screen showed it **Asleep or off** about 16 s after it suspended and **Awake** within 7 s of a press of Wake, and [the relay's page](#wake-relay) showed it asleep 14 s after it suspended and awake 10 s after a click of Wake.
SSH reached the laptop over the tailnet 19 to 29 s after the press.
A wake of a computer that was shut down has not been measured.

The phone sends wake packets only on the computer's home network. Like the Mimux server, it checks for the home router's MAC address in the kernel's table of nearby devices.
If the phone is on another network or Wi-Fi is off, the app reports that it is away from home Wi-Fi and disables the Wake buttons.
Android 10 and later keep that table from apps, and give an app the Wi-Fi network's name only with location access, so there the app says it cannot tell which network it is on and sends nothing.

## Wake relay

The app keeps a wake relay running, so another device on the tailnet, such as an iPhone away from home, can wake a computer through the phone while every computer is asleep.
The relay is a small web server in the app that listens only on the phone's Tailscale address, at port 7979: `http://<address>:7979/`, with the phone's Tailscale address or its tailnet name as the address.
The page has no login: tailnet policy decides who reaches it, and the web app's sessions also need a page the relay admits, as below.
The web app shows the computers on a home phone screen of its own, which reaches the relay over WebTransport as below and falls back to linking to this page, as [Waking through the home phone](connections.md#waking-through-the-home-phone) describes.

The page shows a card for each computer in [the phone's computer list](#the-computer-list) with the same states, **Wake** buttons, progress, and wording as the home screen, and refreshes every few seconds while it is open.
It follows the browser's language, English or Brazilian Portuguese, and its colour scheme, in Paper while the browser prefers light and Mimux while it prefers dark, and it loads nothing from beyond the phone.
Both the relay page and the home screen send wake packets from the computer's home network for computers marked asleep, off, or unknown.
The relay accepts plain HTTP wake requests from its own page and WebTransport wake requests from the permitted web app addresses below. Both routes share a limit of a handful of wake requests per minute.

The relay also takes WebTransport sessions at the same address and port, through which the web app shows the computers and wakes them with no Mimux server in the path, as while every computer sleeps.
Browsers block fetches from the HTTPS app to the relay's plain HTTP page. The app can use WebTransport if it has the relay's certificate hash. Mimux servers fetch the relay address and certificate information from `http://<address>:7979/certificates` and pass them to the web app.
The relay generates weekly certificates about a year in advance, each valid for slightly less than the two weeks browsers allow. It keeps them in private app storage across restarts, reboots, and reinstalls over an existing copy, so the web app can connect using hashes it received months earlier. If the phone's clock is temporarily wrong, such as just after boot, the relay adds certificates for the time shown and keeps the existing certificates. Uninstalling the app deletes the certificates, and the servers learn new ones from the next list they fetch. [The schedule](../crates/mimux-android/src/relay/certificates.rs) owns the timings.
The relay admits web app sessions from the HTTPS addresses in `page_origins` in [the computer list](#the-computer-list). With no addresses listed, the web app cannot wake computers through the relay. Add the trusted server addresses by hand or scan a fresh `mimux wake --qr` code from the computer. The relay's own page still works.
Each session ends once its page stops asking for the computers' state for a few seconds or after a while, when the page opens another, and a handful of sessions run at once, as [the session rules](../crates/mimux-android/src/relay/sessions.rs) bound them; wakes through sessions count towards the same limit as the page's.

The relay runs in a service that Android shows as a permanent **Wake relay** notification.
The service starts when the app opens and when the phone finishes booting, keeps running with the screen off and the app closed, and keeps the phone's Wi-Fi awake.
The line at the bottom of the home screen says whether the relay runs and at which address; while Tailscale is off on the phone, the relay listens on nothing and says so, and it starts listening within a few seconds of Tailscale connecting.

## Themes

The app carries the web app's five themes: Mimux, Clay, Paper, Nocturne, and Fjord.
Its theme setting starts on **Follow the phone**, which shows Paper while the phone is set to light and Mimux while it is set to dark.
The [oldest Android the app runs on](#devices) has no dark setting, so following the phone shows Paper there.
Choosing a theme in Settings shows it at once, and the app keeps the choice across restarts until it is uninstalled.

## Language

The app speaks Brazilian Portuguese on a phone set to Portuguese and English on any other.
It reads the phone's language each time it starts.

## Devices

The app runs on Android 8.1 (API level 27) and newer, the minimum [the build's properties](../crates/mimux-android/android/gradle.properties) set.
For the relay to stay reachable with the screen off, the app is exempt from Android's battery optimisation, which [the agent guide](agents/android.md#wake-relay) sets over adb.
Release APKs cover 32-bit ARM (`armeabi-v7a`) and 64-bit ARM (`arm64-v8a`). The build also supports x86 and x86_64 emulators. See [Waking](#waking) for the network restriction on Android 10 and later.

## Installing

Open the signed APK for your phone on Android and confirm the installation. If Android asks, allow the app that opened the APK to install apps. Open Mimux and [add your computers](#the-computer-list).

To get the APK from a Mimux server that [publishes builds](agents/android.md#publishing-a-release), open `/android-app/release` on that server over Tailscale, then download `/android-app/releases/{version_code}/{abi}` using the listed version code and your phone's architecture. For example, a 64-bit ARM phone uses `arm64-v8a`.

### Installing over USB

A box with [the Android toolchain](agents/android.md#what-builds-where) builds and installs the app over adb:

```sh
just android install <adb serial>
```

`adb devices -l` lists the serials of the attached phone and running emulators.
The install also writes [the computer list](#the-computer-list).
Once the app is installed on a phone attached over USB, `just update` on that box reinstalls it whenever its sources changed, refreshes the list if it is still USB-managed, and starts the wake relay again.
The build signs the app with the release key whose properties file `MIMUX_ANDROID_SIGNING` names, so a later install replaces the app in place; a build signed with another key installs only after the app is uninstalled.
When that variable is unset or names a missing file, the build stops before compiling the app.
[The agent guide](agents/android.md) covers building, checking, and the key.

## Updating over Tailscale

Once installed, Mimux can update itself without a cable, adb or browser pairing.
[Publishing a build](agents/android.md#publishing-a-release) with `just android update` makes it available from that computer's Mimux server.
With Tailscale connected, Mimux checks the servers in [the computer list](#the-computer-list) when it opens and periodically while in front.

1. On the home screen, tap **Update** under **Update available**.
2. If Android opens **Install unknown apps**, turn on **Allow from this source** for Mimux, go back and tap **Update** again.
3. After the download, tap **Install** in Android's confirmation window. Android asks for confirmation on each update.

Google Play Protect may also ask to send the app to Google for a scan. On some phones, **More details** shows **Install without scanning** for a build you trust.

The phone keeps its computer list and settings, and the wake relay starts again.
If the update fails, check that the computer is awake and the phone is on Tailscale, then tap **Try again**.

### Unattended updates on Android 8.1

With Mimux installed, connect the phone by USB to the computer that publishes Android builds. From its Mimux checkout, run `just android auto-update <serial> start` with the serial from `adb devices -l`. Once the first check reports, you can unplug the cable.

A helper runs on the phone with Android's debugging shell permissions. It checks that computer's Tailscale HTTPS address every five minutes, including when Mimux is in the background. It downloads newer Mimux releases for the phone's architecture and verifies the package name, signing certificate and version before installing. It opens no network listener. If the computer is asleep, the helper retries on the next check.

The helper survives a Mimux update. If the phone reboots or Android stops the helper, reconnect USB and run the start command again. With USB connected, use `just android auto-update <serial> status` for the last result and `just android auto-update <serial> stop` to go back to manual updates. An installation already in progress can finish.
