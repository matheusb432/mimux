# Mimux for Android

Mimux's Android app runs on the home phone beside the PWA, which stays the terminal client.
It opens on a home screen of the computers it wakes, in the look and themes of Mimux's web app.

![The home screen with tower asleep in the Paper and Mimux themes, and the theme setting](android/home.png)

## Screens

- **Home** shows a card for each computer in [the phone's computer list](#the-computer-list), with its state as a tag: **Awake**, **Asleep or off**, **Unknown**, **Waking**, or **Didn't wake**.
  A computer asleep, off or unknown has a **Wake** button in its card, and [waking](#waking) shows its progress in the card.
  The cards scroll when they outgrow the screen.
  A phone with no computer list, or an empty one, says how to add computers.
  The gear button at its top opens **Settings**.
- **Settings** holds the theme setting and a link to **About**.
- **About** shows what the app is and Slint's credit, which the toolkit's royalty-free licence asks for.

**Back** at the top of a screen, or the phone's Back key, goes up a level, from About to Settings and from Settings home; the phone's Back key on the home screen closes the app.

## The computer list

The computers the app shows and wakes come from `computers.toml` in the app's external files directory, `/sdcard/Android/data/com.mimux.android/files/`, which adb writes without root on Android 8.1 and on current Android:

```toml
[[computers]]
name = "desk"
kind = "desktop"
mac = "00:11:22:33:44:55"
home_gateway_mac = "66:77:88:99:aa:bb"
addresses = ["192.168.1.10", "desk"]
```

`mac` and `home_gateway_mac` mean what they mean in [a computer's `wake` configuration](connections.md#waking-a-host): the card that listens for the wake packet, and the home router's card.
`kind`, `desktop` or `laptop`, picks the card's icon and defaults to `desktop`.
`addresses` are IP addresses or host names, such as a tailnet name, where the app looks for the computer.
The app reads the list each time it comes to the front, so a new list shows without a reinstall; keys it does not know are ignored, and a list it cannot parse leaves the home screen without computers and logs why under the `mimux` tag.
Push a list with `adb push computers.toml /sdcard/Android/data/com.mimux.android/files/`; the directory exists once the app has run.

## Waking

The app looks for each computer when it comes to the front and every quarter minute while it shows the home screen: it opens a TCP connection to the SSH port at each of the computer's addresses at once, for a few seconds.
A computer that accepts or refuses is awake; one that never answers, or whose local address does not answer, is asleep or off; when the phone could try none of its addresses, as offline, it is unknown.

Wake sends the computer's wake packet from the phone's own address on the Wi-Fi network to that network's broadcast address, as `mimux wake` does, so Tailscale's VPN on the phone does not carry it.
The card then fills a bar towards the half minute a wake usually takes while the app looks for the computer every few seconds, and shows how long the wake took once it answers.
After three minutes without an answer, it says what to check and offers **Try again**.
Only Wake and Try again send a packet; [the tracker](../crates/mimux-android/src/tracker.rs) owns the timings.

The phone sends a packet only from the computer's home network, which it recognises as Mimux's server does, by the home router's card address: on the home network, the kernel's table of the phone's neighbours on the network holds the router's card.
Off it, or with Wi-Fi off, a notice says the phone is not on the home Wi-Fi and the Wake buttons are disabled.
Android 10 and later keep that table from apps, and give an app the Wi-Fi network's name only with location access, so there the app says it cannot tell which network it is on and sends nothing.

## Themes

The app carries the web app's five themes: Mimux, Clay, Paper, Nocturne, and Fjord.
Its theme setting starts on **Follow the phone**, which shows Paper while the phone is set to light and Mimux while it is set to dark.
Android 8.1, which the home phone runs, has no dark setting, so following the phone shows Paper there.
Choosing a theme in Settings shows it at once, and the app keeps the choice across restarts until it is uninstalled.

## Language

The app speaks Brazilian Portuguese on a phone set to Portuguese and English on any other.
It reads the phone's language each time it starts.

## Devices

The app runs on Android 8.1 and newer.
It builds for the home phone's 32-bit ARM and for the x86 and x86_64 of the tower's emulators.

## Installing

A box with Harbor's Android toolchain, which the tower has, builds and installs the app over adb:

```sh
just android install <adb serial>
```

`adb devices -l` lists the serials of the attached phone and running emulators.
The build signs the app with the release key in `~/.config/mimux/android-signing/`, so a later install replaces the app in place; a build signed with another key installs only after the app is uninstalled.
[The agent guide](agents/android.md) covers building, checking, and the key.
