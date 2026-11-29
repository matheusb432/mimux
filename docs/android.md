# Mimux for Android

Mimux's Android app runs on the home phone beside the PWA, which stays the terminal client.
It opens on a home screen with nothing on it yet; its About screen says what the app is and carries Slint's credit, which the toolkit's royalty-free licence asks for.

## Screens

- **Home** shows the app's name and an **About** button.
- **About** shows what the app is and Slint's credit. **Back** at its top, or the phone's Back key, returns home.

The phone's Back key on the home screen closes the app.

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
