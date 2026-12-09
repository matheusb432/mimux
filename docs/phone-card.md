# Phone card

The phone card is an optional integration that shows, on an iPhone's Lock Screen, a card that updates in place, an iOS Live Activity, with how many agent threads on every computer wait for your review, wait for you, or failed.
Mimux sends the card through [PushWard](https://pushward.app), a third-party service with its own iPhone app and account.
Without a PushWard API key, Mimux contacts no one about the card and hides its switch.

## Setting it up

Save a PushWard API key, alone, in `pushward-api-key` beside Mimux's `config.toml` (`MIMUX_CONFIG`, or `~/.config/mimux/config.toml` on Linux), readable by you alone, since [the key reader](../crates/mimux-infra/src/pushward/key.rs) refuses a file other users can read:

```sh
install -m 600 /dev/null ~/.config/mimux/pushward-api-key
$EDITOR ~/.config/mimux/pushward-api-key
```

To keep the key elsewhere, name its file in `config.toml`, then restart the server:

```toml
[phone_card]
key_file = "~/keys/pushward-api-key"
```

A path that starts with `~/` lies under your home, and a relative one beside `config.toml`.
[The configuration reader](../crates/mimux-infra/src/pushward/key_file.rs) rejects unknown keys and a `key_file` that is not a path, and then the server publishes no card and logs why.
Otherwise the server logs, when it starts, which key file it reads.
A new key needs no restart, since [the server reads the key again for each request](agents/backend.md#phone-card).

## What PushWard receives

Each request carries the key and Mimux's version, and the server sends PushWard:

- when you turn the card on, a read of your PushWard account's card updates used and left this month, then a request that creates the card under its fixed slug, `mimux-agents`, and fixed name, `Agents`, with how long PushWard keeps it once updates stop and once it ends;
- while the card shows, updates addressed to that slug with the three counts under their fixed labels and whether any of them needs you, which sets the card's colour, each time they change, within [the send policy's](../crates/mimux-application/src/phone_card/send_policy.rs) limits;
- when the card ends, a request to that slug that ends it.

The card holds counts alone: no thread names, agent text, paths, or computer names reach PushWard.
[The adapter](../crates/mimux-infra/src/pushward.rs) owns the requests.

## Turning it on and off

Home's app bar holds the card's switch, and `mimux phone-card on`, `off`, and `status` do the same from a shell; [the CLI reference](cli-api.md#phone-card) describes them, and [the backend guide](agents/backend.md#phone-card) describes when the card ends on its own.
