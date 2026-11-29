# Mimux for Android

Mimux's Android app runs on the home phone beside the PWA, which stays the terminal client.
It opens on a home screen of the computers it wakes, in the look and themes of Mimux's web app.

![The home screen with tower asleep in the Paper and Mimux themes, and the theme setting](android/home.png)

## Screens

- **Home** shows a card for each computer on the phone, with its state as a tag: **Awake**, **Asleep or off** with the time it was last seen awake, **Waking**, or **Didn't wake**.
  A computer asleep or off has a **Wake** button in its card; while it wakes, the card fills a bar towards the half minute a wake usually takes, then shows how long the wake took, or what to check and **Try again** when it got no answer.
  Off the home Wi-Fi a notice says that a computer wakes only from its own network, and the Wake buttons are disabled.
  A phone with no computers on it says how to add them, which is what the app shows until it reads the phone's computers.
  The gear button at its top opens **Settings**.
- **Settings** holds the theme setting and a link to **About**.
- **About** shows what the app is and Slint's credit, which the toolkit's royalty-free licence asks for.

**Back** at the top of a screen, or the phone's Back key, goes up a level, from About to Settings and from Settings home; the phone's Back key on the home screen closes the app.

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
