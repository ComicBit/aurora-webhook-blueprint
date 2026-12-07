# Security and operations

The [V4 packet guide](webhook-v4.md), [JSON Schema](../schema/webhook.schema.json)
and [OpenAPI](../schema/openapi.json) describe the current interface. Source publication
does not deploy, qualify or activate it.

## Company content bypasses Aurora Business Hub

For company webhook delivery, the app sends recording JSON, transcripts, speaker
labels, notes and approved audio directly to the customer's configured webhook.
**Aurora Business Hub neither receives nor stores that meeting content.**
It checks accounts, company permissions and exact-request authorization.
Account/authorization metadata and separately enabled company activity reporting
still use the Hub; do not describe this as “Aurora receives no data.”

## Authentication is not consent or speaker identity

Choose **one configured V4 authentication mode per inbox**, never fallback:

- **Consumer:** required HMAC signing key and independently configured optional
  bearer; recommend both. The V4 signature binds method, canonical application
  route, exact raw-body hash, webhook ID and timestamp with 300-second freshness.
  Credential possession does not identify an employee.
- **Business:** Aurora Business Hub (the internal Operations mode) checks
  employee accounts and company membership and signs short-lived upload proofs.
  The app sends a proof in `Authorization: Bearer …` alongside the recording JSON;
  your receiver verifies it with pinned Ed25519 public keys. Proofs bind environment,
  organization, receiver, verified user, session/event, method/path/body digest,
  scopes and short-lived replay identity. DATA requires the currently activated
  approved binding. Verified signed `org_id`/`user_id` establish stable ownership;
  required canonical `user_email` records the email attested by the Hub after
  identity/company-membership checks. Each first-admitted metadata event and audio
  artifact preserves that email independently of mutable profile data and retries.
  It is never a hash-derived key, body field or verified speaker identity.
  Do not trust body identity, speaker labels, an invitation requester, WorkOS
  tokens or public synthetic pins as employee proof. No issuer private key or
  online license-seat lookup belongs in the receiver.

Speaker IDs are recording-local; neither IDs nor labels establish a verified
person. Signatures establish authenticity/integrity, not truth, participant
authorization, task ownership, deadlines or authority to act.

Identity and the exact recording request are committed together after verification;
there is no separate user-insertion call or receiver employee login. The receiver
does not create employee accounts, accept the app's own user/email labels, or
authenticate a user by decoding an unverified JWT. See the
[end-to-end flow and storage mapping](webhook-v4.md#company-delivery-step-by-step).

Every supplied **or cleared** field requires its own permission:
`recording.transcript`, `recording.audio`, `notes.title`, `notes.summary`,
`notes.action_items`, `business.sales`. Speaker registry/count/languages/rename
require transcript permission. Business permissions must fit both signed grants
and receiver-owner approval. Audio and sales need their separate entitlement,
disclosure and opt-in; Consumer supports neither.

An authenticated empty `POST /v4/check` writes no session, replay record or media
and creates no destination work. Business CHECK and DATA proofs are distinct
and cannot substitute for each other. Qualification is not activation; changing
the binding-relevant settings requires requalification and separate activation.
The Hub additionally requires its CHECK response's `attribution_version:1`
and an attribution-aware binding. Updated native policy/grant requests declare
`X-Aurora-Webhook-Attribution:1` only with the email disclosure; older clients are
refused before authority. Consumer CHECK, signing and binding remain unchanged.
Do not infer either from a source change, hostname or app-reported success.

Keep a literal loopback listener behind authorized private HTTPS; never Funnel,
a public tunnel/bind or a secret URL security boundary. Preserve exact request
bytes/headers and canonical paths. See [networking](networking.md).

## Configuration and destination authority

`plan` reviews; `apply --approve` activates offline under the owner lock.
The SQLite-approved configuration is canonical; editing a file alone does not
activate it, and `serve` rejects unapplied changes. A successful metadata receipt
means durable acceptance, **not completed automation**. Exact retries return
their original receipt without new work or renewed retention. Conflicting
bytes/targets/owners and stale/skipped revisions are not a reason to make up IDs.

Default `destinations: []` and `webhook_v4.consumer_destinations:false` create no
latent jobs. Explicit Consumer routing uses owner-approved destinations for new
metadata events only, carrying the exact individual request, never a silently
assembled snapshot containing previously disclosed fields. Company content
is never routable to Consumer destinations. Route changes do not authorize
retained-history processing or silently redirect existing intents.

Each agent/remote destination needs separate `disclosure_approved` and
`authority_approved` decisions. Review recipient/provider, exact operation,
target tools, credentials, history, participants and retention. A new task,
saved-session continuation and existing remote target carry different authority.
The receiver cannot rewrite server-owned policy or retract accepted effects.
Treat every recording field as untrusted data; a proposal-only prompt is not
prompt-injection protection. Enforce action identity/idempotency at the actual
destination. Recording-local action IDs are not global task identity.

Local CLI execution does not imply local inference. Audit provider routing,
fallback, telemetry and persistence; reject hosted fallback for local-only
requirements. `doctor` is local config/files/environment preflight, may create
a folder root, and makes no network/authentication/inference probe or sandbox
guarantee. See [agent boundaries](agents.md).

## Host, secrets and storage

Use a patched, encrypted, awake host and dedicated nonadministrator account.
Protect installation/config from other writers. Managed directories must be
0700 and files 0600 outside shared/synced folders, with trusted non-symlink
ancestors. Use real paths such as `/private/tmp` on macOS. Permissions are not
encryption or protection from root, same-user processes or a compromised binary.
The receiver is not multiuser isolation; dedicated workspaces/profiles are not
an OS sandbox. Do not expose personal homes, browser/email state, SSH keys,
production credentials or personal agent sessions.

Aurora owns its signing key: Generate only if absent, then Copy privately.
Never substitute receiver `keygen`; it is synthetic tooling. `token-gen` emits
a sensitive CSPRNG 32-byte URL-safe unpadded base64 bearer. Paste only the bearer
into the app's Bearer setting. Never expose credentials in Git, argv, prompts,
issues, screenshots or shared logs. Coordinate the single active signing key
and interrupted sends when rotating; do not disable verification.

With explicit approval, ignored `.env` can hold credentials beside the selected
config. `serve`/`doctor` load it, or global `--env-file PATH` selects a required
file. Implicit absence is optional. Files must be owned, regular, single-link,
exactly 0600, with trusted non-symlink ancestors; maximum 64 KiB. The whole file
is parsed before environment changes/runtime threads, never executed. Inherited
process values win; restart to reload. Other commands and the process-env-only
Python sender do not load it. Never shell-source it.

Use protected input/catalog or a trusted editor; account for clipboard history,
editor swap/backups, OS encryption and backup custody. Adapters clear the
environment and allow only fixed runtime values and selected credentials;
profile files and OS credential stores remain sensitive separate state.

SQLite uses WAL and FULL synchronization, but durability depends on storage/OS
honoring synchronization. Keep live storage off shared/synced filesystems; never
edit managed database/export files. Logical quotas do not bound database/WAL
high-water allocation, media, outputs, profile state or backups. Monitor actual
free disk. Limits refuse admission rather than evict permanent recordings.
Private media trees must never be public or writable by other processes.
An offline host is not a durable cloud relay; sender retries are finite.

## Retention, deletion and copies

Completed V4 metadata/audio are **permanent by default**:
`webhook_v4.retention_seconds:null`. Only explicit receiver-owner finite
retention changes that policy. Completion deadlines are frozen, never extended
by retries or edits. Partial audio has a separate bounded upload TTL; partial
cleanup does not erase the metadata snapshot or authorize artifact replacement.

Receiver-owner `v4-export SESSION_UUID --output NEW_DIRECTORY` and
`v4-delete SESSION_UUID --approve` are offline owner-lock operations.
Export separates current snapshot, exact original requests/digests, verified
attribution and completed media. The current snapshot is not the signed raw
request. Outputs and inspection commands expose confidential data: use trusted
terminals/private paths and never attach real exports to public issues.

There is **no client recording DELETE route**. Phone deletion does not delete
receiver content; action-item DELETE removes only that item. Local deletion/
retention cancels pending Consumer jobs and removes queued raw payloads/results.
Minimal verified receipt metadata remains for deduplication. Neither operation
recalls published folders, admitted provider work or remote histories.
Folder exports are independent retained copies, not a database view.
Verified event/audio email clears with the corresponding payload/media expiry or
owner erasure. Older rows stay null; neither a directory lookup nor restore is
authority to invent historical attribution. Retained stable-ID deduplication
metadata does not turn a past email into the current employee address.

Logical deletion is not forensic erasure: SQLite/WAL/free pages, snapshots,
SSDs, backups, runtime profiles and provider histories can retain data.
Define encryption/key management and each copy's access/deletion policy
separately. Revocation does not erase already published content.

## Ambiguous delivery and recovery

Destinations progress independently with bounded concurrency and one in-flight
delivery per destination. Changed/disabled revisions block old intents rather
than redirecting them. Only positive **non-admission** permits automatic retry.
Timeouts, uncertain transport/process outcomes, malformed/overflowed results
and interrupted in-flight work need review. `handed_off` is admission, not
completion; even `completed` does not prove a model answer correct.

Reconcile the exact downstream target before authorizing a repeat with
`retry DELIVERY_ID --acknowledge-duplicate-risk` offline. It can duplicate
effects and never renews retention. Killing a CLI/process group cannot retract
gateway/cloud work or charges. SIGKILL/power failure cannot run cleanup guards;
an approved supervisor must own the process tree. Never remove a live lock or
weaken file checks to bypass a command failure.

`backup --output NEW_PRIVATE_FILE` is an offline consistent SQLite backup,
**not a media backup**. With the receiver and other administration stopped,
preserve the matching private media trees and approved config in the same
encrypted backup set, retaining permissions/names. A casual copy of just the
live SQLite file misses WAL state. Integrity verification is not proof of
recovery or external effects.

Before upgrading an existing installation, back up including media, explicitly
settle old pending requests unchanged, and separately approve any protected
history capture/hold. V4 permanence is not retroactive: existing expiry still
applies to older content, and already expired content cannot be restored by
changing policy. Do not reinterpret old bytes, regenerate IDs or silently replay.

Test restoration offline in isolation with all destinations disabled, using
matching SQLite/media/config and the same approved receiver identity. Review
current authorized trust pins: backups can contain retired pins and forget
newer receipt/deduplication/approval decisions. Reconcile downstream state
before enabling anything; never run two restored receivers with active routes.
No automatic restore, service installation or power-policy change is implied.

Before real/automatic export, establish participant authorization, minimum
fields, actual device/private HTTPS, effective grants, rejection behavior,
durable receipt/restart, capacity, retention/deletion and target authority.
Read [evidence limits](verification.md). Report vulnerabilities privately through
the owner's GitHub contact, never with credentials or meeting content.
