# Android wake relay

This app turns an old Android phone that stays at home into a way to wake your computers. When every computer is asleep, nothing of Mimux is running to wake one, but the phone is.
It is for a phone on **Android 8.1 or 9**, connected to your home Wi-Fi and to Tailscale. On Android 10 and later it installs but cannot wake anything, because Android hides the network information it needs.

For terminals on your everyday phone, use [Mimux in the browser](connections.md) instead.

![The home screen with a computer asleep in the Paper and Mimux themes, and the theme setting](android/home-and-settings.png)

## What you need

- A phone on Android 8.1 or 9 that you can leave plugged in at home, with Tailscale installed and signed in.
- At least one computer [set up for waking](waking-computers.md#wake-a-computer).
- The APK, which you build and sign yourself. There is no public download.

## Installing

On a Linux computer with [the Android build tools](agents/android.md#what-builds-where) and [a signing key](agents/android.md#release-key), connect the phone by USB, find its serial with `adb devices -l`, and run this from the Mimux checkout:

```sh
just android install <adb serial>
```

This builds the app, installs it, and copies that computer's list of computers to the phone.
Then exempt it from battery optimisation, so it stays reachable with the screen off:

```sh
adb -s <adb serial> shell dumpsys deviceidle whitelist +com.mimux.android
```

To install without USB, get the APK from a Mimux server that [publishes builds](agents/android.md#publishing-a-release). Over Tailscale, open `/android-app/release` on that server for the version code, then download `/android-app/releases/{version_code}/{abi}`. The `abi` is `armeabi-v7a` for a 32-bit phone and `arm64-v8a` for a 64-bit one. Open the file on the phone and allow the installation.

Open the app once. It starts by itself after that, including when the phone restarts.

## The computer list

Skip this if you installed over USB. Otherwise, tap **Add computer** and scan or type.

### Scan from a computer

1. On a computer with [wake entries](waking-computers.md#wake-a-computer), run `mimux wake --qr`. Zoom out until the whole code fits without wrapping.
2. On the phone, tap **Scan QR code** and point the camera at it.
3. Check the computers and the servers it asks you to trust, then tap **Import**.

Scanning adds to the list and updates computers with the same name. It removes none.

### Add by hand

Enter a name, choose **Desktop** or **Laptop**, and copy the addresses from the computer's [wake entry](waking-computers.md#wake-a-computer):

- **Computer MAC** is the hardware address of the computer's network card.
- **Router MAC** is that of your home router.
- The IP addresses or host names are where the phone checks whether the computer is awake, such as `192.168.1.10, desk`.
- **Trusted servers** apply to the whole list. They are the HTTPS addresses you open Mimux at, such as `https://desk.example.ts.net`. Mimux in the browser can wake computers through this phone only from these addresses, and the app looks for updates there.

The edit button on a card changes or removes a computer.

### The file

The app keeps the list in `/sdcard/Android/data/com.mimux.android/files/computers.toml`:

```toml
page_origins = ["https://desk.example.ts.net"]

[[computers]]
name = "desk"
kind = "desktop"
mac = "00:11:22:33:44:55"
home_gateway_mac = "66:77:88:99:aa:bb"
addresses = ["192.168.1.10", "desk"]
```

`kind` is `desktop` or `laptop`, and `page_origins` holds the trusted servers. Changes to the file show within seconds. If it cannot be read, the list is empty and the reason is in the phone's log under `mimux`.
Once you save or import a list on the phone, USB updates leave it alone. Run `just android computers <adb serial>` to replace it with your computer's.

## Waking

Each computer has a card that says **Awake**, **Asleep or off**, or **Unknown**, which means the phone could not check, for example while offline. The app checks when you open it and every 15 seconds after that.

Tap **Wake**. The card fills a bar while the computer starts, usually about half a minute, and then says how long it took. After three minutes without an answer it says what to check and offers **Try again**.

A computer wakes only from its own network. If the phone is elsewhere or its Wi-Fi is off, the app says so and turns the Wake buttons off.

## Wake relay

The app also lets your other devices wake a computer through this phone, for example your iPhone away from home while every computer sleeps.

- In Mimux on your phone, open the [home phone screen](waking-computers.md#wake-through-a-phone-at-home). It works while no Mimux server answers, from the addresses in the list of trusted servers.
- In any browser on your Tailscale network, open `http://<phone's Tailscale address or name>:7979/`. The page shows the same cards and buttons.

**The page has no login.** Anyone your Tailscale network lets reach the phone can see the computer list and wake computers. The relay listens only on the phone's Tailscale address and accepts six wake requests a minute.

The line at the bottom of the app's home screen says whether the relay runs and at which address. While Tailscale is off on the phone, the relay waits for it. Android shows a permanent **Wake relay** notification while the relay runs, and the phone's Wi-Fi stays awake.
If you uninstall the app, Mimux in the browser cannot use this phone again until it has reached one of your servers.

## Updating over Tailscale

When one of your trusted servers [publishes a newer build](agents/android.md#publishing-a-release), the app's home screen shows **Update available**:

1. Tap **Update**.
2. If Android opens **Install unknown apps**, turn on **Allow from this source**, go back, and tap **Update** again.
3. Tap **Install** when Android asks. It asks for every update.

If Google Play Protect offers to scan the app, **More details** may show **Install without scanning**. Your list and settings stay, and the relay starts again.
If an update fails, check that the computer is awake and the phone is on Tailscale, then tap **Try again**. An update signed with another key installs only after you uninstall the app.

A phone attached over USB to the computer that builds the app also updates when you run `just update` there.

### Unattended updates on Android 8.1

On Android 8.1 the phone can also install updates by itself. Connect it by USB to the computer that publishes builds, and run this from its Mimux checkout:

```sh
just android auto-update <serial> start
```

Once the first check reports, unplug the cable. A helper on the phone then checks that computer every five minutes and installs newer builds after verifying their signature.
If the phone restarts, connect the cable and run the command again. `status` in place of `start` shows the last result, and `stop` returns to manual updates.

## Themes and language

The gear opens Settings, with five themes. **Follow the phone** uses the light Paper theme or the dark Mimux one. Android 8.1 has no dark setting, so it shows Paper there.
The app speaks Brazilian Portuguese on a phone set to Portuguese and English on any other.

## Devices

The app installs on Android 8.1 (API level 27) and newer, on 32-bit and 64-bit ARM phones. Waking needs Android 8.1 or 9.
