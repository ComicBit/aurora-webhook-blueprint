# Legacy Company Sync V1–V3: identity, compatibility and drain

New shared Consumer/Business integrations use [Webhook V4](webhook-v4.md).
This page retains the legacy Company Sync contract for existing queued deliveries
and historical receipts. V4 source support does not upgrade these bytes or stop
their existing retention scheduler. Settle drain/migration and preservation before cutover.

Company Sync V3 preserves canonical transcript segments, speaker references and
exact recording-relative time coordinates. Start with the
[formatted V3 contract example](../examples/company-sync/manifest-v3.json) and
[its timing/speaker walkthrough](../examples/company-sync/README-v3.md). This is
source support requiring explicit receiver qualification, not installed/live V3
delivery proof. The separate [captured-and-sanitized V2 body](../examples/company-sync/manifest-v2.json)
and [database walkthrough](../examples/company-sync/README.md) document compatibility.

**Keep versions distinct:** V2 adds reported recording timing and optional money;
V3 changes transcript content to a structured object. Routes remain
`/v1/enterprise`, configuration is `enterprise_operations_v1`, JWT claim is `v: 1`.
Do not rename routes/profile or rewrite frozen V1/V2 events.

The `enterprise_local_v1` profile and its public keys are **synthetic lab only**,
not company identity or permission to enroll customer recordings. Operations
staging and production use separate authenticated offline pins and inboxes.
Source support and a staging delivery do not approve production use. Consumer
`POST /webhooks/aurora` is a different body/authentication contract.

## Company onboarding checklist

1. **Agree on custody and destination.** Approve who owns the inbox, which meeting
   content/audio may be sent, retention and deletion. Keep a literal loopback
   listener behind the company's approved private HTTPS/VPN destination. Agree on
   the exact base URL; do not use the Operations issuer as a media receiver.
2. **Obtain authenticated receiver authority.** Your Operations administrator must
   resolve the exact environment, organization and receiver IDs and provide the
   upload key ID, raw Ed25519 public key and independently authenticated SHA-256
   fingerprint. Public examples and discovered URLs are not a trust bootstrap.
   Never obtain issuer signing keys or WorkOS credentials for this receiver.
3. **Build current source and prepare a separate inbox.** Use the README's Rust
   toolchain, `cargo build --release --locked`, `consumer_enabled: false`,
   `destinations: []`, finite bounds and explicit
   `enterprise_operations_v1.environment: "staging"` or separately approved
   `"production"`. The profile's `settings` must contain the agreed IDs, limits
   and verified public upload pins; see [Operations admission](#operations-profile-admission).
   Review `plan`, then `apply --approve` offline with the listener stopped.
   Do not copy a consumer, fixture or staging database into production.
4. **Qualify this receiver for the intended version.** Operations must advertise
   the exact environment/org/receiver as `receiver.manifestVersion: 3` for V3,
   separately from qualification for2. Default absent version remains1. The app
   must disclose and freeze the selected destination/version for a new event.
   Recheck eligibility at dispatch; do not upgrade or downgrade an old frozen event.
   Operations policy/grant requests declare decoder support with
   `X-Aurora-Manifest-Max-Version: 1`, `2` or `3`. Omission retains a ceiling of2
   for legacy clients. V3 requires both declared decoder3 and explicit V3 tuple
   qualification. This header belongs to Operations requests, not receiver uploads.
5. **Verify one consented controlled delivery.** Confirm the app's selected
   destination and policy, obtain fresh authorization and correlate a new exact
   session/event. Inspect only the approved event; verify original raw bytes and
   digest, completed receipt and stored signed uploader. A healthy endpoint or
   anonymous 401 alone is not authenticated phone delivery proof.
6. **Use verified storage, not transcript identity.** Join receipt to session on
   all three tenant/session keys. Test audio/chunk/resume and any required
   won-with-amount path separately; a text or won-without-amount success does not
   qualify them. Production acceptance is a separate gate.

The [storage example](../examples/company-sync/stored-rows.json) shows the exact
column names. `enterprise_sessions.user_id` comes from the signed proof, not the
body, email, speaker, original company requester or device. Multiple employees
produce distinct uploader UUIDs. Your receiver needs only the public verification
pins, not access to the identity provider or an online employee lookup.

## What the app sends as text

Manifest V3 uses a structured `text.transcript` object. The
[V3 timing/speaker example](../examples/company-sync/README-v3.md) explains the
canonical 16,000 Hz session-relative timebase and shows exact source coordinates.

- `sample_rate_hz` is exactly `16000`; `recording_samples` is the canonical closed
  extent, a positive safe integer. `recorded_duration_ms` equals integer-floor
  `recording_samples / 16`.
- `segments` is nonempty when transcript is present. Each entry contains unique
  canonical UUID `id`, integer `start_sample`/`end_sample`, exact string `text`, and
  optional actual stable `speaker_id`. Preserve whitespace and embedded newlines.
- Segments are ordered `(start_sample, UUID)` with
  `0 <= start_sample < end_sample <= recording_samples`. Overlap across independent
  tracks and positive sub-millisecond spans are retained, not rounded away.
- Speaker references are opaque recording-local values, 1–256 UTF-8 bytes with
  no control characters or edge whitespace. Native export omits provisional,
  unknown, missing or mismatched assignments. Neither source text nor a guessed
  numbered person is identity evidence. No duplicate flat text/name registry is sent.
- V3 transcript null/string, empty arrays, positional objects, duplicate/unknown
  keys, malformed UUIDs, repeated IDs and inconsistent time bounds are rejected.
  The existing 1 MiB raw-manifest body bound remains.

To render offsets, divide samples by 16,000 for seconds or by 16 for milliseconds;
keep integer samples as authoritative. Recording-start UTC, when known, is a
separate reported value. V3 cannot recover lost metadata in an old flat export.

V1/V2 retain their original plain-string transcript and null semantics. Their
[real-capture derivative](../examples/company-sync/README.md#the-json-body) shows
11 newline-joined text blocks and a multiline summary, not structured diarization.
Do not treat each line as a speaker turn or attach fabricated segment timing.

The native Business encoder still has **no title field**. It includes a finalized,
available summary as `text.summary` and finalized action items as an array of
`{text, completed}`. Missing values are omitted, not invented. The capture-derived
V2 example has a summary but no actions, title or amount. Audio-only, outcome-only
and summary-only V3 events remain valid without a transcript object; no transcript
is invented for silence. Consumer speaker arrays belong to a separate contract.


## From HTTP authentication to a database user

Operations authenticates the signed-in employee and issues a short-lived proof
bound to this receiver and the exact manifest hash. The phone sends the body and
proof directly to the private receiver; it does not place WorkOS access tokens,
`user_id` or an email inside the body. The receiver verifies the signature and
claims before it creates or updates the session and receipt in one transaction.
A claimed body `user_id` is rejected, not trusted.

- [`manifest-v2.json`](../examples/company-sync/manifest-v2.json): captured and
  sanitized meeting body, formatted for reading.
- [`verified-context.json`](../examples/company-sync/verified-context.json):
  de-identified decoded claim subset, **not a JWT**. Its `manifest_sha256` hashes
  the exact formatted example-file bytes.
- [`stored-rows.json`](../examples/company-sync/stored-rows.json): selected
  `enterprise_sessions` and `enterprise_receipts` columns, plus the expected
  read-only projection. The original manifest is a BLOB, not a separate user row.
- [The worked join](../examples/company-sync/README.md#how-that-lands-in-sqlite):
  select the exact completed, retained event and its verified uploader.

A receipt stores session/event/revision, digest, raw manifest, outcome and transfer
metadata. Timing, optional money and V3 segments remain inside that manifest; the
projection recognizes V2/V3 timing and V3 transcript objects without a migration.
Later content and outcome revisions
are independent. Do not carry an old amount forward when a new explicit outcome
omits it. Offline `enterprise-export` emits original `manifest.json` plus separate
verified `receipt.json`; an HTTP upload receipt alone does not echo the user.

## Upload proof

Each request sends one `Authorization: Bearer <JWT>` header. The credential is
compact JWS (RFC 7515/7519), using unpadded base64url and Ed25519 (`alg: EdDSA`,
RFC 8037). Sign the ASCII `encoded_header.encoded_payload`; the final
component encodes the 64-byte signature. The protected header contains
exactly `alg`, `typ: aurora-upload+jwt`, and `kid` for Operations. Select the raw
32-byte Ed25519 public key by case-sensitive `kid` from the operator's configured
map. No inline keys, URLs, or negotiated algorithms. This is not a WorkOS token.

Claims are exactly `v` (integer `1`), `iss` (the configured environment's Operations
issuer), `aud` (its fixed audience), `org_id`, `receiver_id`, `user_id`,
`session_id`, `event_id`, `manifest_sha256`, `scopes`, `jti`, `iat`, `nbf`,
`exp`. Times are Unix seconds: `iat <= nbf < exp`, `exp - iat <= 300`,
`iat` and `nbf` at most 30 seconds ahead of verifier UTC, and `now < exp`
without grace. Org, receiver and key IDs are 1–128 case-sensitive ASCII
letters, digits, `_` or `-`; user, session, event, artifact and replay IDs
are canonical lowercase, non-nil hyphenated UUIDs. Hashes are exactly 64
lowercase hex digits. The configured org/receiver must exactly match;
`user_id` comes only from the proof.

Scope entries are distinct:

- `manifest`: admit a manifest, read its receipt or finalize.
- `audio`: additionally required to admit or finalize a recording or write a chunk.
- `outcome`: additionally required to admit a sales answer.
- `check`: exclusive, stateless connectivity probe. Its manifest hash is
  SHA-256 of zero bytes. It writes no replay, session or destination data.

The durable `jti` binding covers org, receiver, employee, session, event,
manifest hash, scopes and validity timestamps, independent of key ID. The
same proof may replay authorized operations until expiry; divergent reuse
conflicts. To resume after expiry, obtain proof with a **new** `jti` and the
same upload identifiers/digest after the issuer checks license and receiver
authorization. Previously issued proof remains usable until expiry unless
its pinned key is removed; the receiver does not check employee revocation
online. Do not derive tenant, employee or authority from a device ID or text.

## Requests

All paths start with `/v1/enterprise`. No content encoding, redirects, query
credentials or external downloads. JSON is UTF-8. Manifest hash is SHA-256 of
the **exact POST body**, including whitespace; send identical bytes on retry.
Bodyless operations require an empty body.

| Method/path | Body | Success |
| --- | --- | --- |
| `POST /check` | empty | `204`, no writes |
| `POST /events/{event_id}` | `application/json`, max 1 MiB | `201` admitted, `200` exact duplicate; receipt JSON |
| `GET /events/{event_id}` | empty | `200`, receipt JSON, resume offset |
| `PUT /events/{event_id}/audio/{artifact_id}/chunks/{index}` | `application/octet-stream`, exact chunk bytes; `x-aurora-chunk-sha256` required | `200`, receipt JSON after fsync and commit or matching retry |
| `POST /events/{event_id}/finalize` | empty | `200` complete (including repeat); receipt JSON after durable publication |

V2 and V3 require `version`, `session_id`, `event_id`, `revision` (positive signed
32-bit) and `recorded_duration_ms`. Legacy V1 has no V2 timing or money fields.
All versions include at least one of:

- `text`: optional `transcript` (string for V1/V2; the strict object described
  above for V3), `summary` string, or `action_items` array of `{text, completed}`.
  The receiver accepts legacy `title`; the native Business sender does not emit it.
- `audio`: `artifact_id`, positive byte `length`, `sha256`, and `media_type`
  (`audio/mp4`, `audio/m4a`, `audio/aac`, `audio/mpeg`, `audio/wav`,
  `audio/x-wav`, `audio/ogg`, `audio/flac`, `audio/webm`).
- `outcome`: `won`, `not_won`, `unknown` or `skipped`. Only `won` is a sale.

Unrecognized fields are rejected. Legacy optional null values count as absent,
but V3 transcript/segments/speaker fields cannot be null. All raw bytes still
contribute to the digest. A new revision has a new event
UUID and strictly greater revision for the same employee/session. Finalize or
let the preceding incomplete event expire before admitting a newer revision.
Omission means no update; an outcome-only revision does not erase prior text
or audio. Verified attribution identifies the uploader, not the truth of the
meeting, sale, or participant consent.

### Qualified manifest v2: sender, timing and optional sale amount

The [captured-and-sanitized V2 manifest](../examples/company-sync/manifest-v2.json)
shows an actual delivered field layout, a multiline transcript and a summary.
Its [provenance and changes](../examples/company-sync/README.md#what-was-changed)
are explicit: wording, identifiers, timestamp and audio digest were replaced,
and the original field presence/types were preserved. The separate
[synthetic parser fixture](../fixtures/enterprise-local/manifest-v2.json) also
illustrates optional won-only amount fields; it is not a captured recording.

Both public files are formatted for reading. The native encoder emits compact,
sorted UTF-8 bytes. Formatting a real frozen event changes its digest: never
re-encode it before authentication or retry. Uploader identity is still only the
verified proof's `org_id` and `user_id`, not a field in the manifest.
`user_id` is the canonical employee UUID signed by Operations after live identity
verification. It is not `sub`, an email/name, a device or proof that this employee
authored the meeting. Ten distinct employees remain ten distinct uploader IDs;
never infer identity across trust environments.

V2 retains the v1 content/audio/outcome shape and adds:

- Required `recorded_duration_ms`: JSON integer `0..9007199254740991`, reported
  from the canonical closed recording sample extent, not a UI/upload timer.
- Optional `recording_started_at_ms`: JSON integer `1..9007199254740991`, actual
  persisted capture-start UTC epoch milliseconds. Omit unknown legacy/crash
  time; never substitute created/stop/upload time or GPS/location.
- Optional `sale_amount`: exactly `{currency, amount_minor, fraction_digits}`,
  only alongside explicit `outcome: "won"`. `currency` is three uppercase ASCII
  letters; native's ISO chooser owns catalogue validity. `amount_minor` is a
  canonical nonnegative decimal **string** in `0..9223372036854775807`: no plus,
  minus, leading zero except `"0"`, decimal point, exponent or separators.
  `fraction_digits` is an integer `0..4`. For example USD `"12345"` with scale
  `2` represents 123.45; retain the string and scale without a floating-point
  round trip. Do not combine different currencies or infer conversions.

New fields cannot be null; v1 rejects them even when null. All money fields are
required within an object, with duplicate/unknown fields and positional arrays
rejected. Other outcomes or an absent outcome cannot carry `sale_amount`.
Metadata alone does not create an event: nonempty text, audio or outcome remains
required. Reported time, currency and amount are not verified clock, ISO-catalogue,
price, participant-consent or financial-ledger assertions.

Won without an amount is still won. To remove an earlier amount, submit a new
event/higher revision with an explicit outcome and omit `sale_amount`; never
recover an older amount with `COALESCE`. A content revision without an outcome
leaves the previous outcome/amount unchanged. Preserve canonical timing across
corrections. Exact event replay retains identical bytes and digest; stale or
cross-employee revisions still conflict.

**Compatibility is opt-in, not discovery.** Old strict receivers reject new
versions. Policy/grant `receiver.manifestVersion` is1 when absent or exactly
1,2,3 when explicitly supported. V3 requires its own exact environment/org/receiver
qualification, not an automatic promotion of the V2 tuple. Freeze bytes and
destination/version after fresh disclosure, and recheck eligibility at dispatch.
Never silently downgrade, upgrade or rewrite a queued event. V1/V2 retries remain
unchanged. JWT claim `v: 1`, its 300-second limits, scopes/routes/receipts are
unchanged. No body, segment, speaker, timing or amount content enters activity/grant requests.

The Operations decoder-ceiling header is validated independently of manifest
content. A missing ceiling does not mean support for3. Removing V3 qualification
must stop a frozen V3 dispatch, not rewrite it as V2. A higher-capability decoder
can still send frozen V1/V2 bytes unchanged; its capability header does not change
the event's version. Neither the proof's claims nor the
upload-request body gains transcript content or a new version field.

The receiver retains these values only in the original digest-bound manifest.
Expiry/deletion clears that payload; there is no separate retained timing/money
table or schema migration. Offline exports carry verified uploader context in
`receipt.json` and the exact reported values in `manifest.json`.

Receipts expose `event_id`, `session_id`, `revision`, `state` (`uploading` or
`complete`), nullable `artifact_id`, `received_bytes` and `expires_at` (Unix
seconds). The first incomplete deadline is fixed. Text-only or outcome-only
events complete on admission. Audio reserves its full declared length.

Chunks start at index 0, exactly 1 MiB except the final remainder, in order.
Resume at `received_bytes`. A retry compares exact committed bytes, including
after finalize. Finalize hashes the whole recording with bounded memory and
publishes only a match. Restart may discard bytes beyond the last committed
offset; retransmit from the receipt. If the durable rename succeeded but its
receipt did not commit, repeat finalize with current proof to reconcile it.
Completed content gets a separate fixed deadline; retries never extend it.

Errors are non-PII text: `400` malformed manifest, path, chunk or unexpected
body; `401 unauthorized` missing or invalid proof (including expired, wrong
org/receiver or scope); `404` absent event/artifact or disabled routes;
`408` body timeout; `409` divergent replay/event/chunk, ownership or revision
conflict, missing or reordered chunks; `410` retained expired receipt;
`413` body/artifact limit; `415` wrong content type or any content encoding;
`422` hash mismatch; `429` concurrent Enterprise intake busy; `503` unexpected
storage failure; `507` capacity/headroom, WAL pressure or filesystem full.
Retry transient capacity and timeouts with still-valid/new proof and unchanged
bytes. An Enterprise failure is not a reason to bypass the consumer route.

A total audio hash mismatch does not let the sender overwrite acknowledged
chunks. Diagnose the local recording/manifest mismatch, let the failed upload
expire, then obtain proof for a corrected manifest with a new event ID and
higher revision.

## Trust and local fixtures

Use a separate disposable private data directory and loopback or private HTTPS.

The local proof uses `typ: aurora-upload-local+jwt`, issuer
`https://issuer.example.test/aurora` and audience `aurora-company-sync-local`,
not the Operations tuple. This lab can exercise the wire contract but cannot
bootstrap a real company.

Set `enterprise_local_v1` explicitly. Public keys are configured
offline, never fetched from the request. Verify the SHA-256 fingerprints of
the decoded raw keys out of band. Each key ID must pin distinct raw key
bytes; do not retain an alias of a retired key. To rotate, apply both
distinct pins, allow at least 330 seconds after the last old-key issuance
to drain, then remove the old pin.
Remove a compromised pin immediately. Never put an issuer signing key on an
actual receiver. The fixture key is public test material, not real data trust.

Start with the [credential-free receiver example](../fixtures/enterprise-local/config.json)
and [local smoke instructions](getting-started.md#try-enterprise-company-sync-with-synthetic-data).
The [signed examples](../fixtures/enterprise-local/proof-vectors.json) are for
their declared fixture clock (`at`), not a live receiver clock. The smoke
sender mints fresh synthetic proofs. The example's SHA-256 key fingerprints
are `5d27510ba6c96ad52942a3dfe6a581ba9fa71424b4405b35549a2ad775765b09`
(`fixture-ed25519`) and `6a1d98f5cba6d66a3abed46687b6408a388823e5648dc420e2b15f19a59ee5c0`
(`fixture-rotation`).

## Operations profile admission

`enterprise_operations_v1` is mutually exclusive with `enterprise_local_v1`.
Its required `environment` is explicitly `staging` or `production`; `settings`
has the same limits, `org_id`, `receiver_id` and `public_keys` fields as the local
profile. Both use `typ: aurora-upload+jwt`, with fixed environment-specific trust:

- Staging issuer: `https://hub-stage.auroraisyours.com/api/business/v1`;
  audience: `aurora-company-sync-staging`.
- Production issuer: `https://hub.auroraisyours.com/api/business/v1`;
  audience: `aurora-company-sync-production`.

There is no environment inference, default-production selection or fallback.
The issuer is proof authority, not a media relay or receiver destination.

Each environment requires a **fresh, separately approved private inbox**,
`consumer_enabled: false`, `destinations: []`, and a literal loopback listener
behind its approved private TLS destination. Do not copy, restore, upgrade or
promote consumer/local/staging data into a production inbox. Obtain the exact
server-resolved organization/receiver identity and upload key ID/raw32 public pin
through authenticated Operations bootstrap. Independently verify the decoded
key's SHA-256 fingerprint against the authenticated out-of-band value before
configuring it. Never install issuer signing keys, lease keys, other-environment
pins or public local/review pins as receiver authority.

Production needs separate customer destination/media consent, custody ownership
and correlated native qualification; metadata infrastructure approval alone is
insufficient. Do not initialize an inbox or expose ingress until its identity,
pins, bounds, private host and TLS/base URL are agreed. Existing staging inboxes,
namespaces and runtime custody remain staging.

Review `plan`, then apply offline with `apply --approve` before `serve`.
The durable profile/tuple/org/receiver binding cannot be reassigned across
disable/re-enable, reapply or restore. An existing unbound inbox cannot be
adopted as Operations. Pin-only rotation preserves the binding: stop the
listener, apply verified old+new distinct pins, restart and confirm adoption
before switching issuance. Wait at least 330 seconds after final old issuance
before applying removal. A compromised pin is removed without that drain;
stop/apply/restart is required for removal to take effect. Startup refuses a
configuration that differs from the approved snapshot.

Keys are imported offline only: no JWKS fetch, request-provided key URL,
unknown-key fallback, local fallback or cross-environment trust. Routes,
claims, exact manifest bytes, chunks, receipts and direct device-to-receiver
transport remain the local wire contract above, with only the trust tuple
and pins changed. The [Operations trust review](https://github.com/ComicBit/aurora-diagnostic-dashboard/pull/104)
and its public synthetic vectors are conformance evidence, not runtime keys
or proof of live issuance/native interoperability.

`max_artifact_bytes` limits one recording. `max_storage_bytes` and `max_records`
limit this inbox's retained Enterprise reservations, actual payloads, and
tombstones, separately from the consumer inbox. `max_concurrent_requests`
bounds Enterprise bodies and pending work; the listener's connection limit
and minimum free disk floor still apply to both routes. `upload_ttl_seconds`
is the absolute partial-upload deadline; `retention_seconds` is the completed
payload lifetime; `metadata_retention_seconds` sets the additional finite
tombstone horizon. Expiry clears raw text, outcome and audio. Retained receipt
and employee identifiers remain until their final tombstone is removed. The
daemon cleans incrementally and logs released payload counts without IDs.
Offline `expire` performs one bounded Enterprise pass. Neither process erases
external exports or backups.

Use one inbox per organization/receiver. If an old read transaction pins a
large SQLite WAL, close it rather than increasing media budgets; the receiver
pauses Enterprise writes at the shared WAL pressure fence.

Customer-owned SQLite exposes `enterprise_sessions` (verified org, receiver,
session and employee), `enterprise_receipts` (event/revision, manifest and
artifact digest, retention and transfer state), and related internal replay
and accounting tables. Use an OS-authorized read-only connection or the
explicit offline `enterprise-export` command. Only complete, unexpired
receipts are exportable; never treat partial or expired records as sale
updates. Pick the latest completed outcome-bearing revision for a session,
independent of the latest revision containing text or audio. Keep verified
receipt context outside any text/agent-generated fields.

### Verified sender and independent current-content/outcome projections

This **synthetic decoded claim excerpt** is separate from the manifest, not an
authentication credential or a complete JWT. Actual attribution requires signature,
tuple, scope, tenant and expiry verification first:

```json
{
  "org_id": "fixture-org",
  "receiver_id": "fixture-receiver",
  "user_id": "20000000-0000-4000-8000-000000000001",
  "session_id": "30000000-0000-4000-8000-000000000001",
  "event_id": "40000000-0000-4000-8000-000000000001"
}
```

Use the [read-only retained-data projection](../scripts/enterprise-projection.sql)
against an OS-authorized private database. It joins `enterprise_sessions.user_id`
to receipts, independently selects latest completed/unexpired text, audio, timing
and outcome-bearing revisions, and takes amount **from that same outcome event**.
Its `amount_minor` column remains text. `:as_of` is an optional Unix-seconds
parameter, defaulting to current UTC; manifest times are milliseconds.

An outcome-free content update cannot hide a prior win; a later explicit won
without amount clears the amount. This finite-retention projection is not a
permanent ledger or a reason to resurrect deleted/expired content from a backup.
For a verified offline bundle use `enterprise-export`: `receipt.json` contains
verified `org_id`, `receiver_id`, `user_id` and digests, while `manifest.json`
contains reported meeting fields. Export refuses incomplete/expired events and
digest mismatches. Do not label arbitrary body identity, names or labels verified.
