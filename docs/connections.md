# Pair a phone

Pairing lets a phone or another browser use Mimux on your computer. A paired device can do anything you can do in a terminal there, so read the [security model](security-model.md) before pairing one you share or don't control.

## Pair your phone

1. Give Mimux a private HTTPS address, through [Tailscale](tailscale-access.md) or [your own proxy](#your-own-https-address). Phone terminals need HTTPS.
2. On the computer, run:

   ```sh
   mimux connect
   ```

   This starts Mimux if it is stopped, prints a six-digit code, a link and a QR code, and opens Connections in your browser. On a computer without a browser, add `--no-open`.
3. Scan the QR code with your phone. The page shows how to add Mimux to your Home Screen. Tap **Copy code** first, then follow it. On an iPhone, see [Apple's steps](https://support.apple.com/guide/iphone/open-as-web-app-iphea86e5236/ios).
4. Open Mimux from its new icon and tap **Paste code**.

The phone now appears under **Paired devices** in Connections on the computer. If something goes wrong, see [connection troubleshooting](connection-troubleshooting.md).

The browser and the Home Screen app pair separately. **Continue in browser** uses up the code, so the app then needs another one.

## Get another code

Run `mimux pair`, or choose **Settings → Connections → Pair a device** on a device that is already paired. A code works once and expires after 15 minutes. A new code replaces the previous one for the same address.

## Remove a device

Choose **Revoke** beside the device in **Settings → Connections**. Its terminals, [app pages](apps.md) and file previews close. If you lost a phone, look for two entries, one for its browser and one for the Home Screen app. Computers that [share a workspace](several-computers.md#share-one-workspace) all drop the device.

From a terminal:

```sh
mimux devices list
mimux devices revoke <device-id>
```

## Devices with a passcode

For a phone other people also use, set a passcode of digits. Mimux then asks for it before showing anything. You can only set one from the computer.

```sh
mimux pair --passcode-stdin
mimux devices passcode set <device-id>
mimux devices passcode clear <device-id>
```

Type the passcode when asked. It stays out of your shell history. Setting or clearing a passcode closes what the device has open.

- The app locks again after [a while](../crates/mimux-infra/src/connections.rs), and when you return to it after [a few minutes away](../crates/mimux-browser/src/views/connections/device_lock/kept_unlock.rs). Each browser tab and the Home Screen app unlock separately.
- After a few wrong passcodes, the app says how long to wait.
- While locked, the device shows the computer's name and can [wake computers through a phone at home](waking-computers.md#wake-through-a-phone-at-home). Pairing it again with a fresh code also works.
- A device with a passcode cannot pair other devices or receive push notifications, whose text would show on its locked screen.
- On a shared workspace the passcode follows the device to each computer. Until it reaches one, that computer lets the device in without it.

## Your own HTTPS address

You can use your own HTTPS proxy instead of Tailscale for one computer on a private network you trust. [Using several computers in the app](several-computers.md#use-the-app-with-several-computers) and [waking through a phone at home](waking-computers.md#wake-through-a-phone-at-home) still need Tailscale. These steps use Caddy.

1. Give the computer a fixed private address and a DNS name the phone can resolve, and get a certificate for that name that the phone trusts. Replace `192.0.2.10` and `desk.example.test` below with yours.
2. Add these keys to the `[server]` table in [Mimux's config.toml](platform-installation.md#files-and-logs). The origin has no path. Include the port if it isn't 443.

   ```toml
   [server]
   proxy_origin = "https://desk.example.test"
   proxy_stream_ip = "192.0.2.10"
   ```

3. Add this site to your Caddyfile with your certificate and key, then reload Caddy. If you changed [Mimux's port](platform-installation.md#change-the-port), change it here too.

   ```caddyfile
   https://desk.example.test {
       bind 192.0.2.10
       tls /etc/caddy/fullchain.pem /etc/caddy/key.pem
       reverse_proxy 127.0.0.1:7681
   }
   ```

   Another proxy has to keep the original `Host` and `Origin` headers and send the client's address in `X-Forwarded-For`, as [Caddy does by default](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#defaults).
4. Let the phone reach TCP port 443 for Caddy and UDP port 7681 for Mimux. Terminals connect straight to Mimux over UDP, outside the proxy.
5. Restart Mimux and print a pairing link for the address.

   ```sh
   mimux down
   mimux up
   mimux pair --origin https://desk.example.test
   ```

6. Open the link on the phone. For another code, repeat the last command. Without `--origin`, `mimux pair` uses Tailscale.

If you use the Android wake app, refresh [its computer list](android.md#the-computer-list) so it trusts the new address.

## Addresses and trust

Mimux's web server listens only on the computer itself. It answers requests for `localhost`, your proxy's name and, while Tailscale access is on, the computer's Tailscale name. A website that points its own domain at your computer gets no answer.

Mimux stores pairing codes and device credentials as hashes, and limits how often anyone can try a code. A pairing lasts through restarts until you revoke it or the phone clears the browser's storage.
