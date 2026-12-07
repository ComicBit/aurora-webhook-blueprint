# Start a private Aurora inbox

Use the **current Rust source** and [Webhook V4](webhook-v4.md). The receiver
stores recordings locally; the default makes no model call and creates no
destination jobs. Source support is not installation, device compatibility,
Business qualification or activation.

## 1. Build and review the configuration

Requirements: an awake, trusted macOS/Linux host, Rust 1.98/Cargo and a native
C compiler/linker for bundled SQLite. Python 3.9+ is needed only for the
synthetic sender. Windows is not supported by this Unix implementation.

```sh
git clone https://github.com/ComicBit/aurora-webhook-blueprint.git
cd aurora-webhook-blueprint
cargo build --release --locked
cp config.example.json config.local.json
target/release/aurora-webhook --config config.local.json plan
```

The example binds to `127.0.0.1:8787`; `./data` is relative to the config file.
It disables the old intake with `consumer_enabled:false`, selects V4 Consumer
authentication, and explicitly permits transcript, title, summary and action
items. Audio and sales are disabled. Keep `destinations: []` for storage only.
Each field needs its own permission; disable anything you do not need.

Keep config, data and exports outside shared/synced folders. Managed paths
must be private and non-symlinked, with trusted ancestors; use real paths
(for example `/private/tmp`, not macOS `/tmp`).

For an existing installation, stop the receiver and other administration
first. Preserve a consistent private backup **including media and approved
config**, and settle old pending deliveries before cutover. V4 permanence
does not protect older retained history from its existing expiry scheduler.
Do not re-encode or replay old requests. See [recovery safeguards](security.md).

After reviewing the plan, initialize or activate it with the receiver stopped:

```sh
target/release/aurora-webhook --config config.local.json apply --approve
```

The database-approved snapshot is authoritative. Editing a file is not
activation; `serve` refuses unapplied changes. `--config` is global and defaults
to `config.json` when omitted.

## 2. Configure Consumer credentials privately

V4 selects **one authentication mode per inbox**, with no fallback. Consumer
requires the app's HMAC signing key; configure a separate bearer too for shared
authorization. Signing binds method, canonical route and exact raw-body digest
with five-minute freshness. Neither credential establishes participant consent.

Aurora owns its signing key: use **Signing secret → Generate** only if absent,
then **Copy**. Never replace it with receiver `keygen`. Accepted keys are
`whsec_` plus base64-encoded 32 bytes, or bare base64. `token-gen` generates a
distinct CSPRNG 32-byte URL-safe unpadded base64 bearer; its output is sensitive.
Paste **only the bearer** into Aurora **Authentication → Bearer**.

With explicit storage approval, use a protected local credential catalog,
masked input or trusted editor to set `AURORA_WEBHOOK_SECRET` and
`AURORA_BEARER_TOKEN` in an ignored private `.env` beside `config.local.json`.
Never put values into chat, argv, Git, screenshots or shared logs. Protect
clipboard history, editor swap/backups, encrypted OS storage and backups.
Private permissions do not protect against same-user processes.

The file must be owned, regular, single-link and exactly 0600, with trusted
non-symlink ancestors; maximum size is 64 KiB. `serve` and `doctor` parse the
whole file before changing the environment; they never execute it. A missing
implicit file is optional; global `--env-file PATH` selects a required file.
Inherited process variables win. Restart after changes. Other commands do not
load `.env`; never shell-source it.

```sh
target/release/aurora-webhook --config config.local.json doctor
target/release/aurora-webhook --config config.local.json serve
```

`doctor` checks local config/files/environment only. It may create a configured
folder root, but makes no network, authentication or inference probe.

Business uses pinned Operations proofs instead of Consumer credentials. Verified
signed organization/user IDs establish stable ownership; the issuer-verified work
email is separate first-admission attribution, never an app/body field or a
speaker label. Updated app disclosure and attribution capability are required
before Operations grants authority. Onboarding, qualification and activation
require separate approval; see the [integration guide](webhook-v4.md).
Never use public synthetic pins for real company data.

## 3. Check with fictional content

The Python sender reads **process environment only**, not the receiver's `.env`.
Supply the same credentials through approved protected input/environment
handling; do not shell-source the file or place values in command arguments.
With the receiver running on its default loopback address:

```sh
python3 scripts/send-synthetic.py --test
python3 scripts/send-synthetic.py
```

`--test` sends an authenticated **empty POST `/v4/check`**. Its 200 ready response
creates no session, replay record, media or outward work. The normal invocation
sends a fictional initial recording to `POST /v4/sessions`; a new metadata
receipt is 201. This is not a phone delivery or provider test.

Exact retries preserve event ID, body bytes, method and path; they return 200
with the original receipt and create no new work. Changed bytes under the
same ID or an out-of-order recording revision conflict with 409. Do not invent
a fresh ID after an ambiguous acknowledgement. See the [packet and ordered
examples](webhook-v4.md), [JSON Schema](../schema/webhook.schema.json) and
[OpenAPI](../schema/openapi.json).

## 4. Connect private HTTPS

Follow [networking](networking.md). Reuse suitable trusted VPN/DNS/TLS; obtain
permission before installing, signing in or changing ingress/grants.
Use Tailscale **Serve**, never Funnel or a public tunnel. Inspect existing
routes and choose a free port without overwriting another service.

Set Aurora's endpoint to the **reported receiver base URL**, for example
`https://<machine>.<tailnet>.ts.net:8443`. V4 appends `/v4/check`,
`/v4/sessions` and each operation's path. Do not set a delivery-specific path
as the base. `GET /healthz` is only a health probe.

An accepted URL or local check is not device/VPN proof. Only when authorized,
run Send test from each intended actual device/network, then one deliberate
fictional meeting before considering automatic export. Aurora's beta is
invitation-only; the [waitlist](https://auroraisyours.com/#waitlist) is not a
public installation link. Serve does not start the receiver or keep it awake.

## 5. Optional Consumer destinations

For files or an approved agent operation, read [destinations](agents.md).
V4 routing needs explicit `webhook_v4.consumer_destinations:true` plus approved
`destinations` entries. Default false means no latent jobs. Only new accepted
Consumer metadata events route; exact retries do not. Each output is the
individual original request, **not an accumulated recording snapshot**.
Business/Operations content never routes to Consumer destinations.

Review disclosure and target authority separately before enabling a model
destination. A local CLI can use cloud inference. Local preflight and CHECK
never authorize provider calls or processing retained history.

## 6. Retain, export and delete

Completed V4 content is **permanent by default** (`webhook_v4.retention_seconds:null`).
Explicit finite V4 retention freezes a deadline; retries/edits do not renew it.
Partial audio has a separate upload TTL. Full storage rejects admission rather
than silently evicting permanent recordings.

These are receiver-owner **offline** operations; stop `serve` first and replace
the placeholders with the actual session UUID and a new private output path:

```sh
target/release/aurora-webhook --config config.local.json v4-export SESSION_UUID \
  --output /absolute/private/recording-export
target/release/aurora-webhook --config config.local.json v4-delete SESSION_UUID --approve
target/release/aurora-webhook --config config.local.json backup \
  --output /absolute/private/inbox-backup.sqlite3
```

Export separates the current snapshot, exact request history/digests, verified
identity and completed media. `backup` copies SQLite, **not audio media**.
There is no client recording DELETE route: phone deletion does not delete the
receiver copy. Local deletion cannot recall folder/provider copies or backups
and is not forensic erasure. Read [security](security.md) and
[evidence limits](verification.md) before real content.
