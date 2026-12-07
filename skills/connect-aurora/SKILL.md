---
name: connect-aurora
description: Set up the current Aurora V4 private recording inbox, optional Consumer files or explicitly approved agent destinations, with per-field consent, private HTTPS and staged verification. Not for general Aurora UI changes or unrelated webhook providers.
---

# Connect Aurora to the user's workflow

Implement the intended result through authorized work, not just a plan.
Loading this skill grants no permission to install, sign in, deploy, activate
Business delivery, change network/power policy, disclose data, invoke providers
or process history. Do not edit Aurora, create another repository, publish data
or file issues without separate authorization.

## Read the current resources

Repository root is `../../` from this skill directory:

- `README.md`, `docs/getting-started.md`: current source/configuration.
- `docs/webhook-v4.md`, `schema/webhook.schema.json`, `schema/openapi.json`: current
  packet, paths, permissions, receipts and retention; parser source is
  `src/webhook_v4/wire.rs`.
- `docs/networking.md`: private ingress.
- `docs/agents.md`: Consumer routing, operations and credential boundaries.
- `docs/security.md`: authority, storage, retention and recovery.
- `docs/verification.md`: what evidence can and cannot establish.

If the repository is absent, obtain
https://github.com/ComicBit/aurora-webhook-blueprint and read it. Use current
Rust source, not historical release binaries; never invent flags or fields.
Source publication is not deployment, qualification, activation or phone proof.

## Ask only user-owned decisions

Reuse known facts; ask small groups of meaningful missing decisions:

1. Desired output/location: private inbox, literal folder files, digest or
   proposals? Fresh task, exact saved history or exact existing remote target?
2. Participant/data authorization, minimum permitted fields, local-only versus
   approved provider disclosure, effective target authority and retention/copies?
3. Receiving host/private HTTPS, awake availability and approved network/service
   changes? Reuse suitable trusted VPN/DNS/TLS.

Derive implementation choices from the kit. Never invent accounts, owners,
deadlines, credentials, integrations or target identity. Prefer no outward
work; a local CLI does not imply local inference. Reject cloud fallback when
local-only is required. Hermes also needs endpoint/tools/telemetry/egress review.

## Safe local setup

Use Rust 1.98/Cargo and the actual `config.example.json`. It disables old intake,
selects V4 Consumer with transcript/title/summary/action items permitted and
audio/sales disabled, and defaults to `destinations: []`.
Every supplied or cleared field needs its own permission; select only needed
fields. One authentication mode per inbox, never personal/company fallback.

Consumer requires the app's signing key; recommend a distinct bearer too.
V4 signing binds method, canonical route, raw-body hash and timestamp freshness,
not consent or employee identity. Aurora owns the signing key: Generate only
if missing, then Copy privately; never replace it with receiver `keygen`.
`token-gen` emits a sensitive CSPRNG bearer, not safe chat output. Paste only
the bearer into the app's Bearer setting.

With explicit storage approval, use protected masked input/catalog or trusted
local editor for ignored `.env` values `AURORA_WEBHOOK_SECRET` and
`AURORA_BEARER_TOKEN`. Never expose them in chat, argv, Git, screenshots or logs.
Protect clipboard/editor backups, OS encryption and backup custody; 0600
does not protect against same-user processes or synced-folder disclosure.
No invented capture tool, shell-sourcing or automatic credential replacement.

`serve`/`doctor` load `.env` beside the selected config; global `--env-file PATH`
is explicit/required, implicit absence optional. Files must be owned, regular,
single-link, exactly 0600, bounded to 64 KiB, with trusted non-symlink ancestors.
The whole file is parsed before environment changes/runtime threads, never
executed. Inherited process variables win; restart to reload. Other commands
and the process-env-only Python sender do not load it.

Review `plan`, stop the receiver, then explicitly `apply --approve`.
The database-approved snapshot is canonical; editing the file is not activation.
`doctor` is local-only config/files/environment preflight, may create a folder
root, and performs no network/authentication/model probe. No approval to repair
provider setup, use personal profiles or weaken safety follows from failure.

Use **Aurora Business Hub** as the customer-facing name for the Aurora-hosted
authorization service, not “Business backend.” Internal Operations/config names
stay unchanged; the Hub is not another service to install.
The employee signs into Aurora. The app requests authorization for the exact
operation/IDs/body hash without meeting content or caller-supplied identity,
then sends the returned signed proof in the same request's `Authorization` header
as the recording JSON directly to this receiver. The receiver verifies it using
approved public keys before atomically storing the original request and verified
identity. There is no receiver employee login/signup, separate user-insertion call
or automatic employee-directory table. Link the
[end-to-end authentication flow](../../docs/webhook-v4.md#company-delivery-step-by-step).
Never treat a decoded-but-unverified JWT as identity or log/persist its bearer.

Disclose the data path clearly: company meeting JSON, transcripts, notes and
approved audio go directly from the app to the customer's webhook. Aurora Business
Hub does not receive or store that meeting content. Account/authorization metadata
and separately enabled activity reporting still use the Hub; do not promise
“Aurora receives no data.” A fresh V4 inbox needs no historical-data import;
`apply --approve` initializes it. Do not manually run SQL migrations or the old
Go exporter for a new installation.

Business uses pinned Hub-issued proofs and separate qualification/activation,
not Consumer keys or public fixture keys. Signed organization/user IDs establish
stable ownership; required signed `user_email` is verified work-email attribution
at issuance, never app/body input or a key derived from email. Email changes must
not break same-user ownership or rewrite first-accepted event/audio attribution.
Speaker IDs/labels are recording-local, not employee identity. Updated Business
settings/pre-capture disclosure and `X-Aurora-Webhook-Attribution:1` are required
before policy/grants; company CHECK requires `attribution_version:1`.
Consumer CHECK/binding remain unchanged. DATA requires the current activated
binding and each field's effective grant. Older rows stay null; no email backfill.
Do not perform provider/Hub calls or activation without explicit authority.

## Optional Consumer routing

Keep `webhook_v4.consumer_destinations:false` unless routing is wanted.
Explicit true reuses approved top-level destinations for **new Consumer
metadata events only**. Company content is never routable there.
Exact retries create no jobs; route changes do not process retained history.
Outputs carry the exact individual request plus separate verified context,
not an accumulated signed snapshot; edits can contain only changed fields.

For files, use private absolute non-symlink roots outside the database tree.
Original JSON is exact, Markdown literal; a hash receipt publishes last.
Folders are independent retained copies, not erased by database deletion.
For agents, separately approve disclosure and target authority. Fresh tasks,
saved continuations and existing remote targets are not interchangeable.
Continuation starts inference, not a generic live-chat notification.
Existing targets may have tools, history, credentials and other participants;
proposal text cannot rewrite server-owned policy. No unsupported bridge or
provider/credential fallback. All meeting fields remain untrusted data.

## Private ingress and staged verification

Keep loopback behind private HTTPS. If Tailscale is approved, use Serve, never
Funnel/public tunnel/bind. Inspect routes first, do not overwrite services,
and choose an explicit checked-free port. Installation, sign-in, HTTPS/grants
and service/power policy need authorization. Serve is encrypted private
transport, not offline delivery or machine wake-up.

Aurora's endpoint is the **reported receiver base URL**; the sender appends
`/v4/check`, `/v4/sessions` and operation paths. Preserve exact bytes/headers
and canonical application routes; an ingress prefix is stripped once, not
inferred from forwarded headers. Healthz is not V4 readiness. Diagnose route/
method before credentials; never guess URLs, rotate blindly or disable checks.

When checks are authorized, `scripts/send-synthetic.py --test` sends a signed
empty POST `/v4/check`: no session/replay/media writes or destination work.
Normal invocation sends a fictional initial recording. Provider verification
needs separate authorization and fictional metadata, never CHECK or real data.
Exact retries keep ID/bytes/method/path and original receipt; changed input
or stale/skipped revision conflicts. Do not regenerate IDs after ambiguity.

Only when authorized, guide actual device Send test, then a deliberate fictional
meeting before automatic export. An accepted URL, local check or unspecified
user-reported platform does not qualify every iOS/macOS/VPN path. Preserve the
invitation-only beta caveat; a waitlist is not a public installation link.

## Retention and recovery

Completed V4 content is permanent by default; only explicit receiver-owner
finite retention changes it. Retries/edits do not renew frozen deadlines.
Partial audio has separate bounded TTL. No client recording DELETE route:
phone deletion never deletes the receiver copy.

Receiver-owner offline `v4-export` separates snapshot, exact event history,
verified identity and completed media; `v4-delete --approve` erases managed
content/cancels pending work, not external copies or admitted effects. Minimal
verified receipt metadata remains for deduplication.
SQLite `backup` does **not** copy media. Existing installs need protected
matching SQLite/media/config backups, explicit old-pending settlement and any
separately approved history hold before cutover. Do not teach/re-encode old
payloads, reset identities/deadlines or assume permanence is retroactive.

Only positive non-admission is automatically retryable. Reconcile ambiguous
work before explicit offline duplicate-risk repeat; cancellation cannot retract
cloud/gateway work. Logical deletion is not forensic erasure. Keep restoration
isolated with routes disabled and reconcile downstream state before enabling.

Report exactly what ran and where private outputs live, with secrets redacted.
Distinguish source/process doubles from real provider/device evidence,
requested policy from effective authority, and admission from completion.
Name unperformed checks; do not claim a rollout or passing CI from source.
