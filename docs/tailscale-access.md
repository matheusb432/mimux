# Reach Mimux through Tailscale

Tailscale is a private network between your own devices. With it, your phone reaches Mimux at an HTTPS address such as `https://desk.example-tailnet.ts.net`, at home or away. The address works only inside your Tailscale network, and devices still have to [pair](connections.md) before they can open your workspace.

## Prerequisites

1. [Install Tailscale](https://tailscale.com/download) on the computer and the phone. The computer needs version 1.52 or later, and an iPhone needs 1.106.3 or later because of a [bug in older versions](connection-troubleshooting.md#an-iphone-loses-tailscale-for-minutes-at-a-time).
2. Sign in to the same Tailscale network on both. On Linux, run `sudo tailscale up` and follow the link it prints.
3. In your Tailscale network's DNS settings, turn on [MagicDNS](https://tailscale.com/docs/features/magicdns), which gives devices names, and [HTTPS certificates](https://tailscale.com/docs/how-to/set-up-https-certificates).
4. On Linux, let your user change Tailscale's settings without `sudo`:

   ```sh
   sudo tailscale set --operator=$USER
   ```

The phone needs only Tailscale and a browser.

## Turn it on

```sh
mimux tailscale enable
mimux connect
```

The first command publishes Mimux at the computer's Tailscale address and prints it. The second starts Mimux if needed and prints a [pairing code](connections.md#pair-your-phone).

If the page opens but terminals stay empty, a firewall is probably [blocking the terminal connection](connection-troubleshooting.md#the-app-opens-but-terminals-stay-empty), which goes to the computer directly over UDP.

To check either side, run `mimux tailscale status` for the address and `mimux status` for Mimux itself. If you use another port, see [changing the port](platform-installation.md#change-the-port).

## Turn it off

```sh
mimux tailscale disable
```

This removes only Mimux's own entry and leaves your other Tailscale Serve entries alone.

## If something else uses the address

Mimux uses the root path on HTTPS port 443. If another service has it, `mimux tailscale enable` stops without changing anything. The same happens when port 443 is used for TCP forwarding or for Funnel, Tailscale's public access. Move the other service to a different path or port, then try again. Mimux never turns Funnel on.

If you renamed the computer in Tailscale while Mimux was published, the old entry can stay behind under the old name. Only `tailscale serve reset` clears it, and that removes every Serve and Funnel entry on the computer, so note down the ones you need first.

## Set it up by hand

These commands do the same as Mimux's for the default port.

```sh
tailscale serve --bg --https=443 --set-path=/ http://127.0.0.1:7681
tailscale serve --https=443 --set-path=/ off
```

`tailscale serve status` shows what is published. Mimux doesn't install Tailscale, sign in, or change your network's access rules, DNS or certificates.

[Android app updates](android.md#updating-over-tailscale) are also served at this address, without pairing.
