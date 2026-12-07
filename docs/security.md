# Security and operations

For V4, also read the [shared protocol and retention guide](webhook-v4.md).
V4 selects one configured authentication mode with no fallback, binds method,
canonical target and raw-body hash, and checks every supplied/cleared field.
Business DATA requires the currently activated receiver binding; the authenticated
CHECK is a distinct no-write proof and qualification is not activation.
Completed V4 content is permanent by default. Legacy expiry continues until an
explicit owner decision; a SQLite-only backup does not preserve audio media.

## Trust model

The endpoint receives confidential, **untrusted** meeting text. A valid HMAC
proves possession of a signing key, not truth, participant consent or authority
to act. Signature freshness is ±5 minutes. Event ids limit duplicate work only
inside a finite metadata horizon. A manual resend with a new id may contain
old text and be routed under a new configuration.

Use private HTTPS through an authenticated VPN proxy; the listener must stay
on a literal loopback address. See [private networking](networking.md). Never
use Funnel, a public bind/tunnel or a secret URL as the security boundary.
Keep signing enabled. Optional bearer authentication is defense in depth, not
a replacement for raw-body signatures. Preserve exact bytes and signature
headers through the proxy. A source-accepted `https://…ts.net` URL is not actual
Aurora device/VPN delivery proof.

[Company Sync](company-sync.md) uses a separate Operations upload proof: pinned
Ed25519 verification, exact environment/tenant/receiver and manifest digest,
immutable verified employee UUIDs and short-lived replay binding. The persisted
identity authenticates the *uploader*, not meeting statements, speaker names,
a claimed sale or participant consent. The invitation requester is not
automatically every employee's uploader identity. The separate public local
fixture profile must never be trusted with customer data. A receiver verifies
Operations proof, not WorkOS tokens, and needs neither issuer private keys nor
an online license-seat lookup. Revocation cannot erase already published content.

A prompt cannot guarantee prevention of prompt injection. Keep the default
`destinations: []` unless a destination is wanted. For processing, prefer
read-only proposals and human approval before effects. Enforce action identity
and idempotency **at the destination**. Legacy payloads do not establish stable
action IDs. V4 IDs are recording-local, not task ownership, deadlines or verified assignments.

## Configuration, disclosure and authority

`plan` reviews a proposed file; `apply --approve` activates it offline. The
SQLite-approved configuration is canonical. `serve` refuses an edited file
that has not been applied. Configuration changes never automatically grant
historical work. An accepted real event commits its exact bytes and the
selected destination intents together; a 204 means durable receipt, **not
completed automation**. If any selected intent cannot fit, the whole new
receipt is rejected rather than partially routed.

Each agent/remote destination needs separate `disclosure_approved` and
`authority_approved` decisions. Review both **where content goes** and **what
the selected target can do**. New tasks, saved local session continuations,
Claude cloud follow-ups, Hermes API-owned sessions and Grok Bot routines have
different authority. An existing target may have tools, history, credentials,
other participants and broader permissions than a fresh tool-disabled task.
The connector's request controls do not rewrite that target's policy.

Enabling a local CLI does not establish local inference. Review the actual
provider, routing/fallback behavior, telemetry and persistence before sharing
meeting content. For fully local requirements, reject a hosted fallback.
`doctor` checks local files/configuration/environment only—no network,
authentication, model, app or VPN probe. A passed check is not a sandbox audit.

Backfill needs **new historical disclosure/action consent**, a private preview
and explicit approval of the exact selection. Selection uses retained receipt
time, not the meeting date. The frozen plan binds receipt incarnation, event
id/hash/expiry, receiver and config/destination fingerprints. It expires after
at most 15 minutes; no more than 1,000 new intents per plan. Approval cannot
revive expired/deleted bodies, substitute changed targets or renew retention.
Test events are excluded from every outward path, including folders/backfill.

## Host, secrets and storage

Run under a dedicated nonadministrator account on an encrypted, patched,
awake host. Protect the service's installation and configuration from other
writers. Use a private data directory outside synced folders. Existing managed
directories must be 0700 and files 0600; symlinks in managed paths are rejected.
Use real paths and trusted ancestors, such as `/private/tmp` rather than the
macOS `/tmp` symlink. Private permissions are not encryption. FileVault/LUKS
and protected backups are separate deployment requirements.

Root, same-user processes, debuggers and a compromised agent binary can still
read that account's files. Read-only CLI flags are not a filesystem read
sandbox. Do not expose personal homes, email/browser profiles, SSH keys,
production credentials or personal agent sessions to the workflow. Provision
separate private workspaces and runtime profiles. The receiver is not a
multiuser service and does not offer tenant isolation.

Keep signing/bearer keys out of Git, argv, issues, prompts and shared logs.
Aurora generates the app signing key; copy it, never replace it with receiver
`keygen`. Signing proves authenticity/integrity and freshness; a distinct bearer
adds shared authorization. Recommend both; signing remains required here.
`token-gen` emits a sensitive CSPRNG 32-byte URL-safe unpadded base64 bearer.
Paste only that bearer into Aurora Authentication → Bearer.

With explicit user approval, 0.2.1 can store both in an ignored private `.env`;
the tracked `.env.example` contains placeholders only. `serve` and `doctor` load
the file beside the selected config, or global `--env-file PATH` (explicit
missing fails; implicit missing is optional). The file must be owned, regular,
single-link, exactly 0600, with trusted non-symlink ancestors; maximum 64 KiB.
The entire dotenv file is parsed before environment changes and before runtime
threads start, never executed. Inherited process variables take precedence.
Restart after changes; there is no per-request reload. Other commands and key
generators do not load it; 0.2.0 binaries do not implement this feature.

Use protected masked input/catalog or a trusted local editor. Account for
clipboard history, editor swap/backups, OS storage encryption and backup access;
0600 does not protect against same-user processes or synced-folder disclosure.
Do not shell-source `.env`, including for the process-env-only Python sender.
This implementation has one active signing key: coordinate Aurora/receiver
rotation and interrupted sends. Adapter variables work via the loaded process
environment, but adapters still clear it: only fixed locale/path/private-home
values and explicitly selected runtime credentials are provided. Runtime
profiles and provider-side authentication remain sensitive disk/remote state.
See [agent boundaries](agents.md) for exactly what is and is not inherited.

SQLite uses bundled `rusqlite`, WAL and FULL synchronization, with one daemon
writer behind a bounded command channel. Durability still depends on the
filesystem, OS and storage device honoring synchronization. Do not place the
live database on a shared/synced filesystem. Do not edit the database or
receiver-owned export artifacts directly.

The default **logical** budget is 256 MiB, with 1,000 pending/in-flight
deliveries, 100,000 receipts, eight intake slots, four active deliveries,
64 connections and 256 MiB free-disk headroom. There are at most 16 destinations.
Bodies are capped at 8 MiB. Delivery result capacity is reserved per destination;
logical accounting does not cap database/WAL high-water allocation, folder
copies, profile state, backups or migration files. Capacity/storage admission
failures return 503. Monitor real free space and availability. An offline host
is not a durable cloud relay; Aurora has a finite retry budget.

Enterprise uses its own logical recording, manifest, record and replay budget;
the consumer caps are unchanged. An audio receipt reserves its declared
length. Media files live under the private `enterprise-media` directory;
never serve that directory publicly or allow other processes to write there.
Expiry fences incomplete uploads before removing their files and releases
capacity only after cleanup. Dedicated Enterprise work bounds memory by chunk
size and intake slots. A normal process restart reconciles interrupted writes;
physical power-loss guarantees still depend on storage and OS behavior.

## Independent delivery and ambiguous failures

Each destination owns its own durable delivery state; a stalled destination
does not serialize every other destination. Scheduling permits at most one
in-flight delivery per destination and a bounded global total. The intent
records a destination revision. Changed or disabled destinations do not
silently redirect already-created intents; inspect `blocked_revision` status.

Automatic retry with bounded backoff is reserved for **positive non-admission**.
A timeout, process exit, malformed/overflowed result, transport failure or
crash after claim may have occurred after external work started. Such cases
become `needs_review`; in-flight work found on restart also needs review.
A `handed_off` state establishes admission only, not completion. Even
`completed` does not establish correctness of a model's answer.

After reconciling the selected target, an offline
`retry DELIVERY_ID --acknowledge-duplicate-risk` can authorize a repeat of an
eligible terminal delivery under the same enabled revision. This creates a
new repeat identity and can duplicate effects; it does not extend expiry.
Do not blindly retry to make a status green. Local process-group cancellation
does not retract admitted cloud work, a detached Hermes gateway task, an
existing routine's effects or a provider charge.

Graceful shutdown and fatal listener errors drain local task guards. A receiver
SIGKILL, kernel crash or power failure cannot execute those guards: a separate
local child may survive. Use an approved service supervisor that owns the
process tree; reconcile interrupted work before retrying. No service or power
configuration is installed automatically.

## Retention, logical deletion and export copies

Default payload/result retention is **604800 seconds (7 days)** from original
receipt. Deduplication metadata/tombstones expire
**2592000 seconds (30 days) after that original payload deadline**. Duplicates,
explicit retry, backfill and import never extend those immutable deadlines.
After the finite metadata horizon, an old id may be accepted as new work.

Minimal delivery metadata separately records `submission_state` and bounded
external identifiers until metadata expiry. Thus `expired` or `deleted` local
content does not falsely imply that an already-admitted remote task stopped
or was erased. Late observed receipts may update that metadata without
restoring raw notes or result content.

`delete EVENT_ID` logically removes local raw content and delivery results;
`expire` removes overdue content and eventually finite metadata. Neither
operation is forensic erasure. SQLite/WAL/free pages, filesystem snapshots,
SSDs, backups, runtime profiles, provider histories and folder copies can
retain data. Even SQLite's configured secure-delete behavior cannot guarantee
physical erasure. Define encryption, key management and retention separately.

Folder exports are **separate retained copies**, not a database view. The
bundle uses an event-id SHA-256 directory, no-replace private files and a
hash receipt published last. It can reconcile matching partial files but
refuses edited/conflicting/symlink artifacts. The bundle is not atomically
published as a whole. Do not claim that database deletion removes a folder,
or that editing a generated Markdown file updates the source inbox.

`show EVENT_ID`, `result DELIVERY_ID` and imported-history
`legacy-result EVENT_ID` deliberately print sensitive bytes.
`status` and `list` expose operational ids/hashes/times, not transcripts; those
metadata can still be identifying. `export --output NEW_FILE` creates sensitive
**normalized JSONL**, not an exact signed-raw backup or a transactional
whole-inbox snapshot while the receiver is changing. All exports have their
own access/deletion policy. Never attach real exports to public bug reports.

`enterprise-export` is an offline, explicit handoff of a **completed, retained**
bundle. It writes verified attribution separately from untrusted manifest
content. Give downstream processors read-only access to the bundle, not write
access to the inbox or its service account. The receiver does not enqueue a
consumer folder or agent job, run an agent, or backfill. Grant independent
consumers access only after reviewing disclosure, tools, provider and
retention. Copied data has separate deletion obligations.

## Offline maintenance, backup and migration

Read-only `status/list/show/result/legacy-result/export` can coexist with `serve`.
`apply/delete/retry/expire/backup/import-go/backfill preview/backfill apply`
require the exclusive owner lock: stop the receiver first. `plan` and `doctor`
do not activate configuration. A command failure is not authorization to
remove a live lock or weaken private-file checks.

Use `backup --output NEW_PRIVATE_FILE` for a consistent SQLite backup, not a
casual copy of only the database while WAL is active. The backup command is
offline and verifies SQLite integrity, not external effects. Test restoration
in isolation with all destinations disabled. An old backup can forget newer
deduplication/approval decisions; reconcile downstream state before enabling
workers. Restore itself has no dedicated CLI command: deployment-specific
file replacement, private permissions and absolute config paths must be
reviewed offline. Never run two receivers against a restored clone with
active destinations.

Back up before applying a schema upgrade; see the
[offline upgrade steps](getting-started.md#upgrade-a-rust-schema-v1-inbox).
For an inbox with Enterprise media, `backup` verifies the SQLite snapshot
but does **not** copy audio. With the receiver and other admin commands
stopped, include the entire private `enterprise-media` tree (if present) and
the approved config in the same backup set. Preserve permissions and names,
encrypt the backup, and restore the matching SQLite/media pair offline.
Restoring old SQLite alone can lose newer upload/deduplication state and cannot
restore missing audio. Test recovery with disposable data before trusting it.
Schema v3 backups preserve their bound trust profile, organization and
receiver. Restore only within that identity, and apply the latest authorized
pin revision offline before serving; a backup can carry previously retired pins.

For Go 0.1.0 migration, keep an untouched stopped bbolt backup. Use the
read-only exporter and explicit `import-go --approve` procedure in
[getting started](getting-started.md#migrate-from-the-go-010-inbox). Import
preserves original ids, hashes, deadlines, available bounded results and prior
delivery state as held history and creates zero jobs. Original state is
reconciliation metadata, not a runnable status; `legacy-result EVENT_ID`
retrieves an unexpired historical result separately from new delivery results.
Export/import can stop partway. Inspect errors/counts and correct the source
issue rather than assuming completion. Preserve old evidence until external
work is reconciled; only an approved frozen backfill may create new intents.

## Deployment checklist and evidence

Before automatic export, establish participant authorization, private HTTPS
from the actual device, VPN grants, signing rejection, test-event zero-outward
behavior, durable receipt, duplicate suppression, restart recovery, capacity,
delete/expiry behavior and intended target permissions. Run an approved
supervised service on an awake host. This kit does not install a service,
change power policy, sign in, configure a VPN or provision accounts for you.

Read the [verification record](verification.md). Source controls, process
doubles and historical Go tests are not evidence of current real-model,
Aurora device or Linux runtime behavior. Report vulnerabilities privately
through the repository owner's GitHub contact; never publish credentials or
meeting content in an issue.
