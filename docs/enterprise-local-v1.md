# Enterprise Company Sync receiver contracts

The `enterprise_local_v1` profile is **synthetic integration only**. Do not
enroll customers or forward real recordings under its public fixture keys.
Unreleased source also supports explicitly configured Operations staging and
production profiles. Production source capability is not destination, media
consent or activation approval. Source conformance does not prove native
interoperability. Consumer `POST /webhooks/aurora` is unchanged.

## Upload proof

Each request sends one `Authorization: Bearer <JWT>` header. The credential is
compact JWS (RFC 7515/7519), using unpadded base64url and Ed25519 (`alg: EdDSA`,
RFC 8037). Sign the ASCII `encoded_header.encoded_payload`; the final
component encodes the 64-byte signature. The protected header contains
exactly `alg`, `typ: aurora-upload-local+jwt`, and `kid`. Select the raw 32-byte
Ed25519 public key by case-sensitive `kid` from the operator's configured map.
No inline keys, URLs, or negotiated algorithms. This is not a WorkOS token.

Claims are exactly `v` (integer `1`), `iss` (`https://issuer.example.test/aurora`),
`aud` (`aurora-company-sync-local`), `org_id`, `receiver_id`, `user_id`,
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

The legacy manifest requires `version: 1`, `session_id`, `event_id` and `revision`
(positive signed 32-bit). Both versions include at least one of:

- `text`: an object with optional string `title`, `transcript`, `summary`,
  or `action_items` array of `{text, completed}`.
- `audio`: `artifact_id`, positive byte `length`, `sha256`, and `media_type`
  (`audio/mp4`, `audio/m4a`, `audio/aac`, `audio/mpeg`, `audio/wav`,
  `audio/x-wav`, `audio/ogg`, `audio/flac`, `audio/webm`).
- `outcome`: `won`, `not_won`, `unknown` or `skipped`. Only `won` is a sale.

Unrecognized fields are rejected. A `null` optional field counts as absent
but still contributes raw bytes to the digest. A new revision has a new event
UUID and strictly greater revision for the same employee/session. Finalize or
let the preceding incomplete event expire before admitting a newer revision.
Omission means no update; an outcome-only revision does not erase prior text
or audio. Verified attribution identifies the uploader, not the truth of the
meeting, sale, or participant consent.

### Qualified manifest v2: sender, timing and optional sale amount

The [synthetic v2 manifest](../fixtures/enterprise-local/manifest-v2.json) follows
the phone's supported text shape (`transcript`, `summary`, `action_items`; no
`title`), with sorted keys, compact UTF-8 bytes and no terminal newline. These
are synthetic fixed values, not bytes captured from a real phone, a token or a
customer record. Hash the exact file bytes for this example; never re-encode
an already frozen native event. Uploader identity is still the verified proof's
`org_id` and `user_id`, never a field in this manifest.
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

**Compatibility is opt-in, not discovery.** Old strict receivers reject v2.
Operations' receiver-specific policy/grant `receiver.manifestVersion` is `1`
when absent, or exactly `1|2`; only an explicitly qualified environment/org/
receiver may advertise `2`. Freeze format and bytes after fresh receiver-specific
disclosure, recheck v2 eligibility at every dispatch, and never silently downgrade,
upgrade or rewrite a queued event. V1 retries remain v1. JWT claim `v: 1`, its
300-second trust/replay limits, existing scopes, routes and receipt shape do not
change. No timing, amount or manifest body is sent to Business activity/grant APIs.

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

Use a separate disposable private data directory and loopback or private
HTTPS. Set `enterprise_local_v1` explicitly. Public keys are configured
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

## Operations profile admission (unreleased)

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
