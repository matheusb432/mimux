# Fix connection problems

Start on the computer with `mimux doctor`. It checks the setup and says how to fix each problem it finds.

## The page doesn't open

1. Check that Tailscale is connected on both the phone and the computer.
2. On the computer, run `mimux status` and `mimux tailscale status`. If Mimux is stopped, run `mimux up`. If Tailscale access is off, run `mimux tailscale enable`.
3. Make sure the computer is awake.

With [your own HTTPS address](connections.md#your-own-https-address), check that the phone resolves the name and trusts the certificate.

## The app opens but terminals stay empty

Terminals use a second, direct connection to the computer over UDP, on the same port number as Mimux, normally 7681. Tailscale Serve and HTTPS proxies don't carry it, so a firewall can block it while the page still works. After a few tries, the terminal then says that the computer answers but its terminals can't be reached.

- **Linux with ufw:** `sudo ufw allow in on tailscale0 to any port 7681 proto udp`. Tailscale's own rules normally allow it already, unless you turned them off or another firewall comes first.
- **Windows:** in an administrator PowerShell, run the rule that `mimux doctor` prints. It has your program path, port and network profile filled in. If your network is marked public, mark it private instead of opening the port on public networks.
- **macOS:** allow `mimux-server` when the firewall asks. It asks again after you rebuild Mimux.

`ss -lunp` on Linux shows whether Mimux is listening on that port at the computer's Tailscale address.

The browser also has to support WebTransport, the web feature that carries terminals. There is no fallback: in a browser without it, the rest of the app works and the terminal says what is missing.

## An iPhone loses Tailscale for minutes at a time

Update Tailscale on the iPhone to 1.106.3 or later. In older versions, checking on a sleeping computer can block [all Tailscale connections on the phone](https://github.com/tailscale/tailscale/issues/21773) until you turn Tailscale off and on.

## The pairing code doesn't work

- Codes expire after 15 minutes, work once and stop working when a newer code is made. Run `mimux pair` for a fresh one.
- A code belongs to one address. If the app says the code is for another address, open that address or run `mimux pair` for this one.
- After several failed attempts, wait a minute before trying again.

## Another computer shows as unavailable

Open **Settings → Connections → Remote SSH hosts** on the phone, or **Hosts** in mimux-gui's palette. Each entry says what is wrong and when the computer last answered, with the SSH error under **Diagnostics**.

| Message | What to do |
| --- | --- |
| "is asleep or off" | [Wake it](waking-computers.md#wake-a-computer) or turn it on. Its tabs come back by themselves. |
| "is on, but its Mimux isn't answering" | Run `mimux up` on that computer. |
| "can't be reached over the network" | Check its network and Tailscale. |
| "isn't answering" | Run `ssh <host> mimux status` from this computer and fix what it reports. |

Mimux keeps checking, less often the longer a computer is away. **Check again** checks now.

## The app and the computer run different versions

The status mark says which one is older. [Update the app](several-computers.md#update-the-app) or run `mimux update` on the computer.

## Logs

- On the phone, **Settings → Connections → Connection log** lists when connections opened, failed and dropped over the last day.
- On the computer, the [server log](platform-installation.md#files-and-logs) records `WebTransport UDP listener ready` for each address it listens on for terminals.
