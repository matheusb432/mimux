# Phone card

The optional phone card appears on the iPhone Lock Screen as an iOS Live Activity, a card that updates in place. It counts agent threads across your computers that need review, are waiting for you, or have failed.
Mimux sends the card through [PushWard](https://pushward.app), a third-party service with its own iPhone app and account.
Without a PushWard API key, Mimux hides the switch and sends no card requests.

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

Paths starting with `~/` resolve from your home directory. Relative paths resolve from the directory containing `config.toml`.
[The configuration reader](../crates/mimux-infra/src/pushward/key_file.rs) rejects unknown keys and a `key_file` that is not a path, and then the server publishes no card and logs why.
At startup the server logs the path to the key file it uses.
A new key needs no restart, since [the server reads the key again for each request](agents/backend.md#phone-card).

## What PushWard receives

Each request carries the key and Mimux's version.

- When you turn the card on, the server checks how many card updates your account has used and how many remain this month. It then creates the card with the slug `mimux-agents`, the name `Agents`, and retention times for when updates stop and when the card ends.
- While the card shows, the server sends changes to that slug within the limits in the [send policy](../crates/mimux-application/src/phone_card/send_policy.rs). Updates include the three counts under fixed labels and whether any threads need your attention. That flag sets the card's colour.
- The server ends the card by sending a request to the same slug.

The requests omit thread names, agent text, paths, and computer names.
[The adapter](../crates/mimux-infra/src/pushward.rs) owns the requests.

## Turning it on and off

Use the switch in Home's app bar or run `mimux phone-card on` or `mimux phone-card off`. Run `mimux phone-card status` to check the card. See the [CLI reference](cli-api.md#phone-card) for command details and the [backend guide](agents/backend.md#phone-card) for when the card ends automatically.
