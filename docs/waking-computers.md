# Wake computers and keep them awake

## Keep a Linux computer awake

Mimux can stop a Linux computer from going to sleep while an agent works or while you type into it from another device. Choose when in **Settings → System**, separately for plugged in and on battery, or from a terminal:

```sh
mimux settings get
mimux settings keep-awake off
mimux settings keep-awake-on-battery off
```

| Mode | What keeps the computer awake | Default |
| --- | --- | --- |
| `agents_and_terminals` | Agents working in Mimux sessions, and typing from another device | Plugged in |
| `terminals` | Typing from another device | On battery |
| `off` | Nothing | |

With the battery default, a laptop left alone can sleep while an agent works. The agent pauses until the laptop wakes, and the request it was making may fail.

Leaving a terminal open, connecting over plain SSH and running an agent outside Mimux do not count. The screen can still blank and lock. The app's status mark and `mimux status` show what is keeping a computer awake. A computer without a battery uses the plugged-in setting.

After the last typing, the desktop's own idle delay decides when the computer sleeps. GNOME starts counting again within a minute. With hypridle, Mimux holds sleep off for the idle delay after your last input. At the login screen, Mimux holds it off for a few minutes.

## Wake a computer

A computer can wake another on the same home network with Wake-on-LAN. The computer that sends the wake packet must run Linux and be at home. The one that wakes needs a network cable and Wake-on-LAN turned on in its network card, and in its firmware if you want to wake it from power-off.

1. [List the computer](several-computers.md#open-terminals-on-other-computers) under `[remote] hosts` on the computer that will wake it.
2. Find two MAC addresses: the network card of the computer to wake, and your home router. `ip neigh` on a computer at home lists the router's.
3. Add them to the same `[remote]` table and restart Mimux.

   ```toml
   [remote]
   name = "laptop"
   hosts = ["desktop"]
   wake = { desktop = { mac = "00:11:22:33:44:55", home_gateway_mac = "66:77:88:99:aa:bb" } }
   ```

Then wake it in any of these ways.

- In a terminal, run `mimux wake desktop`. Add `--wait` to wait up to three minutes for its Mimux to answer.
- On the phone, choose **Wake** on one of its tabs or on its card in **Computers**.
- In mimux-gui, choose **Wake** on one of its tabs or on the palette's Hosts page.

Waking usually takes about half a minute, and its tabs reconnect once it answers. Opening a tab does not wake a computer by itself. If the computer you are using is away from home, the app names another that can send the packet, when there is one.

If it doesn't wake, check its cable and its Wake-on-LAN settings.

## Wake through a phone at home

When every computer is asleep, none can send the packet. An old Android phone that stays at home can, with [Mimux for Android](android.md).

1. Set up the [wake app](android.md) on that phone and add your computers to it. To have a computer include itself in the list it gives the phone, add an entry for its own name under `wake`.
2. In each computer's `config.toml`, name the phone's address and restart Mimux.

   ```toml
   [remote]
   name = "laptop"
   wake_relay = "http://home-phone:7979/"
   ```

3. Open the app once while a computer is on, so it learns the address.

To wake a computer, tap the status mark or open **Settings → Connections → Computers**, then choose **Wake** on its card. On a phone locked with a [passcode](connections.md#devices-with-a-passcode), choose **Wake a computer** on the lock screen.

If the app can't reach the phone directly, it offers a link to the phone's own page. If its certificates are out of date, open Mimux while a computer answers.
