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
The app reads the list again each time it comes to the front, and within seconds of the file changing while the home screen or [the relay's page](#wake-relay) shows the computers, so a new list shows without a reinstall; keys it does not know are ignored, and a list it cannot parse leaves the home screen without computers and logs why under the `mimux` tag.
A box writes the list from the wake entries of [its Mimux configuration](connections.md#waking-a-host) whenever it [installs or updates the app](#installing), so nobody types a card address; [the agent guide](agents/android.md#the-computer-list) says what it writes.
`just update` updates the phone only when the app's sources changed, so after a change to the configuration alone, write the list with `just android computers <adb serial>` on the box the phone is attached to.

## Waking

The app looks for each computer when it comes to the front and every quarter minute while it shows the home screen: it opens a TCP connection to the SSH port at each of the computer's addresses at once, for a few seconds.
A computer that accepts or refuses is awake; one that never answers, or whose local address does not answer, is asleep or off; when the phone could try none of its addresses, as offline, it is unknown.

Wake sends the computer's wake packet out of the phone's Wi-Fi interface, from its address there to that network's broadcast address, as `mimux wake` does, so Tailscale's VPN on the phone does not carry it.
The card then fills a bar towards the half minute a wake usually takes while the app looks for the computer every few seconds, and shows how long the wake took once it answers.
After three minutes without an answer, it says what to check and offers **Try again**.
Only Wake and Try again send a packet; [the tracker](../crates/mimux-android/src/tracker.rs) owns the timings.

Measured on the home phone with gus, a laptop suspended to sleep and woken through its wired card: the home screen showed it **Asleep or off** about 16 s after it suspended and **Awake** within 7 s of a press of Wake, and [the relay's page](#wake-relay) showed it asleep 14 s after it suspended and awake 10 s after a click of Wake.
SSH reached the laptop over the tailnet 19 to 29 s after the press.
A wake of a computer that was shut down has not been measured.

The phone sends a packet only from the computer's home network, which it recognises as Mimux's server does, by the home router's card address: on the home network, the kernel's table of the phone's neighbours on the network holds the router's card.
Off it, or with Wi-Fi off, a notice says the phone is not on the home Wi-Fi and the Wake buttons are disabled.
Android 10 and later keep that table from apps, and give an app the Wi-Fi network's name only with location access, so there the app says it cannot tell which network it is on and sends nothing.

## Wake relay

The app keeps a wake relay running, so another device on the tailnet, such as an iPhone away from home, can wake a computer through the phone while every computer is asleep.
The relay is a small web server in the app that listens only on the phone's Tailscale address, at port 7979: with the home phone, `http://100.64.0.12:7979/` or the phone's tailnet name at that port.
Access to it is by tailnet policy alone; the page has no login.
The web app links to the page while none of the computers answers, once their configuration names it, as [Waking through the home phone](connections.md#waking-through-the-home-phone) describes.

The page shows a card for each computer in [the phone's computer list](#the-computer-list) with the same states, **Wake** buttons, progress, and wording as the home screen, and refreshes every few seconds while it is open.
It follows the browser's language, English or Brazilian Portuguese, and its colour scheme, in Paper while the browser prefers light and Mimux while it prefers dark, and it loads nothing from beyond the phone.
A wake from the page goes out as one from the home screen does: only from the computers' home network, and only for a computer that is asleep, off, or unknown.
The phone takes a wake only from the page it served itself, and only a handful a minute, so a page from another site, or a request repeated in a loop, wakes nothing.

The relay runs in a service that Android shows as a permanent **Wake relay** notification.
The service starts when the app opens and when the phone finishes booting, keeps running with the screen off and the app closed, and keeps the phone's Wi-Fi awake.
The line at the bottom of the home screen says whether the relay runs and at which address; while Tailscale is off on the phone, the relay listens on nothing and says so, and it starts listening within a few seconds of Tailscale connecting.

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
For the relay to stay reachable with the screen off, the app is exempt from Android's battery optimisation, which [the agent guide](agents/android.md#wake-relay) sets over adb.
It builds for the home phone's 32-bit ARM and for the x86 and x86_64 of the tower's emulators.

## Installing

A box with Harbor's Android toolchain, which the tower has, builds and installs the app over adb:

```sh
just android install <adb serial>
```

`adb devices -l` lists the serials of the attached phone and running emulators.
The install also writes [the computer list](#the-computer-list).
Once the app is installed on a phone attached over USB, `just update` on that box reinstalls it whenever its sources changed, writes the computer list again, and starts the wake relay again.
The build signs the app with the release key in `~/.config/mimux/android-signing/`, so a later install replaces the app in place; a build signed with another key installs only after the app is uninstalled.
[The agent guide](agents/android.md) covers building, checking, and the key.
