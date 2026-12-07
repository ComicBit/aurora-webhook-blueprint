# Recording payload and API

Aurora uses one recording format for personal and company integrations.
Personal delivery uses private signing credentials; company delivery uses signed
upload proofs from **Aurora Business Hub**, the Aurora-hosted company account and
authorization service. Use this customer-facing name instead of “Business backend.”
Internal configuration still calls this mode `operations`; you do not install the
Hub beside the receiver. Neither mode falls back to the other.

Use the **[JSON Schema](../schema/webhook.schema.json)** for request and receipt
shapes, and the **[OpenAPI specification](../schema/openapi.json)** for routes,
headers and responses. The receiver also enforces exact raw-byte, authorization
and stateful revision rules that JSON Schema cannot express.

Start from [current source](getting-started.md). Receiver setup, a compatible app
installation, authenticated company qualification and activation are separate;
publishing this source does not complete any live rollout.

## Company meeting content does not go to the Hub

**The Aurora app sends recording JSON and approved audio directly to the
customer's configured webhook. Aurora Business Hub does not receive or store
those meetings, transcripts, speaker labels, titles, summaries, action items or
audio files through this integration.** The Hub authorizes the transfer; it does
not relay the content to the receiver.

The Hub receives account/company information and authorization metadata such as
session/event IDs, destination, operation, permissions and request hashes.
Separately enabled business activity reporting is distinct metadata, not meeting
content. This notice does not claim that authentication or activity metadata
stays off Aurora's systems.


## See the payload first

Open the **[full conversation with notes](../examples/webhook-v4/conversation.json)**:
multiple speakers, overlapping rows, a multiline transcript, title, summary and
action items. The [small initial request](../examples/webhook-v4/session.json)
also includes an unknown speaker and preserved whitespace.
Dialogue, names, IDs, capture times and values are synthetic, not a reconstruction
of a private recording. The [compact conformance fixture](../fixtures/webhook-v4/session.json)
matches the small request's values. Formatting changes bytes: sign/hash the exact
file you send, never a later pretty-print.

An initial recording does not wait for generated notes. If notes arrive later,
send the [notes update](../examples/webhook-v4/notes-update.json) as revision 2.
The small request and following examples form an ordered continuation:

| Revision | Method and path suffix after `/v4/sessions/{session_id}` | Example |
| --- | --- | --- |
| 1 | `POST /v4/sessions` (initial, not a suffix) | [Recording](../examples/webhook-v4/session.json) |
| 2 | `PATCH /notes` | [Generated title and summary](../examples/webhook-v4/notes-update.json) |
| 3 | `PATCH /speakers/2` | [Rename](../examples/webhook-v4/speaker-rename.json) |
| 4 | `POST /notes/action-items` | [Add stable item1](../examples/webhook-v4/action-add.json) |
| 5 | `PATCH /notes/action-items/1` | [Mark item1 complete](../examples/webhook-v4/action-toggle.json) |
| 6 | `DELETE /notes/action-items/1` | [Remove item1](../examples/webhook-v4/action-remove.json) |
| 7 | `PATCH /extensions/business.sales` | [Explicit sale, Business only](../examples/webhook-v4/sales-update.json) |
| 8 | `PATCH /extensions/business.sales` | [Clear an answer changed to Unknown/Skip](../examples/webhook-v4/sales-clear.json) |
| 9 | `PUT /transcript` | [Replace all rows and labels atomically](../examples/webhook-v4/transcript-replacement.json) |

These are example requests, not a statement that these operations were executed
against a live receiver. The sale requires its own permission; it is not part of
Consumer delivery.

## Initial recording and exact text

`POST /v4/sessions` requires `version:4`, canonical lowercase non-nil UUID
`event_id` and `session_id`, `revision:1` and `duration_seconds`. The duration is
from the closed recording extent, not the last transcript row. `recorded_at` is
optional RFC3339 with an explicit timezone; omit it if the actual recording start
is unavailable. Never substitute save/import time or send null.

Optional `transcript`, `speakers`, `speaker_count`, `languages`, `notes` and
`extensions` are absent when unavailable or disabled. A recording with only its
identity/duration shell is valid: notes may be pending, transcription disabled,
or audio the only selected content. Silence needs no invented transcript.
An explicit empty transcript array means known empty, not missing.

Each transcript row has required `start`, `end`, `speaker` and `text`:

- Offsets are **seconds on the millisecond grid**, relative to this recording.
  They are not sample coordinates or wall-clock timestamps.
- `0 <= start < end <= duration_seconds`. Starts are nondecreasing. Tied starts
  and overlapping tracks are valid; text is never merged to remove overlap.
- `speaker` is a stable recording-local positive integer or explicit `null`
  for unknown. It is not a user account, persistent diarization ID or verified person.
- `text` is preserved, including whitespace, empty strings, Unicode and newlines.
  No internal segment UUID, sample rate or duplicate flattened transcript is sent.
- Native converts its 16kHz clock outward: start milliseconds=floor(start sample/16),
  end milliseconds=ceil(end sample/16), duration milliseconds=ceil(closed samples/16).
  Divide by1000 for the wire. This preserves positive sub-millisecond spans but
  **does not preserve sub-millisecond precision**. The receiver parses decimals
  without an f64 round trip, up to 9,007,199,254,740,991 milliseconds.

`speakers` maps canonical positive-decimal keys to supplied nonblank labels.
Labels are optional; numeric transcript references can exist without names.
Never guess a name from the authenticated uploader. `speaker_count`, when supplied,
is at least the distinct union of assigned references and registry entries, not
necessarily the largest ID. Missing count means unknown, not zero.

`notes` may contain `title`, `summary` and `action_items:[{id,text,completed}]`.
Stable positive integer action IDs belong only to this recording. Removed IDs
must never be reused. Missing notes are not an empty or failed generated summary.
No title, summary, outcome or zero amount is fabricated when absent.

## Edits, clearing and conflict handling

Every metadata mutation has a fresh `event_id` and the **next sequential recording
revision**. Metadata progresses independently of audio. The receiver commits the
current snapshot, original request, digest, verified owner, receipt and action-ID
high-water mark atomically before success.

| Method | Exact path | Body fields in addition to `event_id`, `revision` |
| --- | --- | --- |
| `PUT` | `/v4/sessions/{id}/transcript` | `transcript`, optional `speakers`, `speaker_count`, `languages` |
| `PATCH` | `/v4/sessions/{id}/speakers/{speaker_id}` | `name` |
| `PATCH` | `/v4/sessions/{id}/notes` | supplied `title` and/or `summary` |
| `POST` | `/v4/sessions/{id}/notes/action-items` | `id`, `text`, `completed` |
| `PATCH` | `/v4/sessions/{id}/notes/action-items/{item_id}` | supplied `text` and/or `completed` |
| `DELETE` | `/v4/sessions/{id}/notes/action-items/{item_id}` | no additional fields; signed JSON body still required |
| `PATCH` | `/v4/sessions/{id}/extensions/business.sales` | supplied `completed`, `amount`, `currency` |

Transcript PUT replaces the **whole** transcript. Supplied speaker registry,
languages and count change with assignments in the same transaction; omission
leaves those fields unchanged. `transcript:[]` clears rows, not the recording.
No null transcript/registry/array is accepted.

PATCH omission means unchanged. Ordinary field clearing is limited to notes
`title`/`summary` and paired sale `amount`/`currency` nulls; the one full-sale removal form is below. Empty text is real text, not
an implicit clear. Action text/completed never accept null. Notes PATCH cannot
bulk-replace action items; use their stable-ID endpoints.
Speaker rename may create a supplied label for an already assigned recording-local
ID with no prior label; an ID absent from both registry and assignments is404.

`business.sales` requires an explicitly supplied boolean answer when first created.
Optional amount and currency occur together and only when `completed:true`.
Amount is an unsigned exact decimal string, up to19 integral and9 fractional
digits, no exponent/leading zeros; currency is three uppercase letters. Native
can preserve its nonnegative Int64 minor units and0–4 scale without floating-point
conversion. Changing a priced sale to false requires explicit `amount:null` and
`currency:null`; omitted scalars are never silently erased. Unknown feature IDs
are rejected, not stored as unreviewed content.

If a previously answered sale changes to Unknown/Skip, send all three explicit
nulls: `completed:null,amount:null,currency:null`. This one removal form atomically
removes `business.sales`; it does not retain a null, negative or zero answer.
Other `completed:null` forms are invalid. Initial unanswered sales stay omitted.
Removing the extension still needs sales permission and manifest/outcome scopes,
and never authorizes deleting a recording.

A successful new metadata request returns201 with
`{version:4,event_id,session_id,revision,body_sha256,state:"complete"}`.
An exact retry returns200 and the original receipt/revision, even after later edits.
Retries do not repeat effects or renew retention. Changed bytes, method, path,
session or owner under an existing event ID conflict409. Skipped/stale revisions
also conflict409 without changing the snapshot. Persist the original request and
retry it unchanged; do not generate a new event after an ambiguous acknowledgement.

## Audio has no metadata revision

Consumer audio is disabled. Business audio needs its commercial entitlement,
explicit receiver opt-in and `recording.audio` disclosure. There is one immutable
artifact per recording. Audio may start before metadata; only an authenticated
revision0 session shell is created. The later initial recording binds the same owner.

| Method | Exact path | Body |
| --- | --- | --- |
| `POST` | `/v4/sessions/{id}/audio` | `{artifact_id,length,sha256,media_type}` |
| `GET` | `/v4/sessions/{id}/audio` | empty |
| `PUT` | `/v4/sessions/{id}/audio/chunks/{index}` | raw chunk |
| `POST` | `/v4/sessions/{id}/audio/complete` | empty |

Artifact UUID and lowercase SHA256 are canonical; media type is `audio/mp4` or
`audio/wav`. Chunk index is zero-based, canonical decimal. Chunks are fixed1MiB,
except the exact last remainder. Send `Content-Type: application/octet-stream`,
`X-Aurora-Chunk-SHA256` and exact `Content-Range: bytes START-END/TOTAL` (inclusive end).
Only the next contiguous chunk is admitted. An exact committed retry is compared
with stored bytes and succeeds; changed bytes or an ahead-of-offset chunk conflict.

Every audio proof's `event_id` must equal the **stored artifact UUID**, including
status/chunk/complete before any receipt or write. Auth binds method, route/index
and raw chunk hash. The receiver validates range against immutable length/index.
Full length, full SHA256 and durable no-replace media publication precede completion.
Metadata edits never consume an audio revision, change the descriptor or block resume.

Audio receipt200/201 contains `version`, `session_id`, `artifact_id`, `state`,
`received_bytes`, `length`, `sha256`, `chunk_size:1048576` and nullable `expires_at`
(unix seconds). Init creation is201; exact retry/status/chunk/complete are200.
Partial expiry is terminal410, even for the same descriptor; no automatic reset,
replacement artifact or replay is authorized. Receipts never contain audio bytes.
Expired audio-only session/artifact identities remain charged tombstones until an
explicit owner erasure decision; partial expiry is not authority to recycle them.

## Authentication and the database user

Configure **one** authentication mode per inbox. The receiver never tries a
personal HMAC after a failed company proof or infers authority from a bearer
shape, transcript speaker or company invitation requester.

### Company delivery, step by step

Three systems are involved: **the employee's Aurora app**, **Aurora Business Hub**
and **your receiver with its local SQLite database**. The employee signs into
Aurora; your receiver does not have its own employee sign-in or signup.

1. **The app requests upload authorization from Aurora.** It calls
   `POST /api/business/v1/native/uploads` on Aurora Business Hub with the
   destination, session/event IDs, HTTP method/path and SHA-256 of the request
   bytes. It authenticates its signed-in account and proves its enrolled device.
   This call sends no transcript, notes or audio and supplies no employee email
   or user ID to trust.
2. **Aurora authorizes that exact request.** The Hub checks the authenticated
   account, active company membership/seat, device, company contract, approved
   receiver and sharing permissions. It takes the stable account ID and verified
   work email from that authenticated membership—not from the recording, a
   speaker label or the company invitation requester. It returns a signed,
   short-lived upload proof, valid for at most five minutes.
3. **The app uploads directly to your receiver.** It puts that proof in the
   `Authorization` header and sends the exact recording JSON as the request body.
   The Hub authorizes this delivery; it does not receive or forward the meeting
   content. Here is the transport layout, with non-executable placeholders:

   ```http
   POST /v4/sessions
   Authorization: Bearer <signed upload proof returned by Aurora>
   Content-Type: application/json

   <exact bytes of the recording JSON>
   ```

4. **Your receiver verifies before accepting.** The configured Aurora public keys
   verify the proof's signature. The receiver checks its issuer/environment,
   expiry, company, receiver, session/event, HTTP method/path, exact body hash and
   approved permissions/binding. Reading a JWT without verifying its signature
   is not authentication. Missing or invalid authorization cannot create a
   recording/event entry.
5. **The receiver writes identity and content together.** It commits the original
   request, digest, verified owner, first-admitted email and success receipt in
   one SQLite transaction. There is no separate user-insertion endpoint or
   employee-directory table to populate. A successful new metadata request
   returns201 only after that durable acceptance.

The identity attached to an event comes from the **verified proof**, not its JSON:

| Signed proof field | Meaning | Stored with each metadata event |
| --- | --- | --- |
| `org_id` | The authenticated employee's company | `webhook_v4_events.owner` → `org_id` |
| `user_id` | The employee's stable Aurora account UUID | `webhook_v4_events.owner` → `user_id` |
| `user_email` | Their verified work email at first acceptance | `webhook_v4_events.user_email` |
| `receiver_id` | The authorized company receiver | `webhook_v4_events.owner` → `receiver_id` |

`webhook_v4_sessions.owner` binds the recording to the same company/user/receiver;
another authenticated user cannot take over that session. The receiver does not
reconstruct identity from an email domain or call an employee directory during
upload. Its public verification keys are not secrets and cannot mint proofs;
Aurora keeps the signing private key. The employee's sign-in credentials and the
upload bearer must never be copied into recording JSON, database exports or logs.

For concrete fictional values and a read-only query, see the
[database attribution example](#read-only-database-attribution-example). No wrapper
or second recording format is required: identity travels in the HTTP header,
content in the body, and both are associated in the database after verification.

### Personal delivery: shared signing credentials

Personal delivery uses the app's signing key and optional independently configured
bearer. Headers carry a `v4,<base64-signature>` entry. HMAC-SHA256 covers this exact
UTF-8 string (LF between fields, no terminal LF):

```text
aurora-webhook-v4
UPPERCASE_METHOD
EXACT_CANONICAL_APPLICATION_ROUTE
LOWERCASE_SHA256_OF_RAW_BODY
WEBHOOK_ID
WEBHOOK_TIMESTAMP
```

Metadata `webhook-id` equals its event UUID. Timestamp is canonical nonnegative
integer seconds with 300-second freshness. Other signature preimages are not
accepted. A personal credential proves credential possession, not an employee
UUID; its receiver owner is not relabelled as a named user.

### Company proof details

Company delivery uses pinned Ed25519 DATA proofs issued by Aurora Business Hub,
with claims `v:2,contract_version:4`, environment-specific
`typ`/issuer/audience, exact org/receiver/user/session/event, method/path/body hash,
all six effective `features`, activated `binding_sha256`, scopes, jti and time
claims (maximum 300 seconds). Required `user_email` is the work email verified for
that authenticated employee and company membership when issuing the proof.
Neither the app's grant request nor the meeting
JSON supplies it. The receiver rejects missing, non-string or noncanonical email;
it never trusts a caller label, decodes a speaker name into identity or performs an
online user lookup.

The issuer trims/lowercases verified email at identity ingestion. The wire value
must already be lowercase ASCII, at most 254 bytes, and match the shared
[email definition](../schema/webhook.schema.json). The receiver does not repair it,
remove plus tags, fold aliases or infer a company from its domain.

Stable ownership remains `(org_id, user_id, receiver_id)`: the stored user UUID is
the authenticated Aurora account ID, not a hash of mutable email. A later valid
proof may carry a changed verified email for that same user. Each metadata event
and immutable audio initialization keeps its **first-admitted** signed email;
retries, status, chunks and completion never overwrite it. Raw recording bytes,
their hashes, resource ownership and metadata receipts are unchanged. Keep this
attribution separate from the current snapshot and original event bytes.

The six permission keys are `recording.transcript`, `recording.audio`, `notes.title`,
`notes.summary`, `notes.action_items`, `business.sales`. Every supplied/cleared field
requires its own permission; speaker registry/count/languages/rename require transcript.
Signed permissions must also fit receiver-owner local approval. A grant for an opaque
hash alone is not blanket meeting-content authorization. Aurora Business Hub
computes permissions from active membership/device/app/contract and explicit
disclosures, never client flags.

Native grant requests contain only
`{protocolVersion:4,receiverId,sessionId,eventId,method,path,bodySha256}`.
No transcript, notes, audio, client feature list or binding authority enters that
control plane. Metadata uses manifest scope (sales also outcome); audio uses audio
scope without a metadata revision. Device proofs still bind the exact grant bytes.

Canonical routes start at `/v4`, without query, encoding aliases, duplicate/trailing
slashes or dot components. Preserve a configured ingress base prefix in transport,
but strip it once before routing; never derive a signed path from forwarded headers.
The same target/content cannot be authorized for a different operation.

## Configure, qualify, then separately activate

V4 receiver intake is disabled unless `webhook_v4` is explicitly present in an
offline-approved configuration. Consumer example, added to the existing private
configuration (the six choices are explicit, not inferred):

```json
{
  "webhook_v4": {
    "auth_mode": "consumer",
    "features": {
      "recording.transcript": true,
      "recording.audio": false,
      "notes.title": true,
      "notes.summary": true,
      "notes.action_items": true,
      "business.sales": false
    },
    "retention_seconds": null,
    "upload_ttl_seconds": 86400,
    "max_artifact_bytes": 268435456
  }
}
```

Personal use needs its own inbox. For company use, select `auth_mode:"operations"`
and obtain the exact organization/receiver and environment-specific public
verification keys from your Aurora company-integration administrator through an authenticated
channel. Independently compare each decoded raw Ed25519 key's SHA-256 fingerprint.
Keep issuer private keys and identity-provider tokens off the receiver.

The public-pin configuration property is named `enterprise_operations_v1`; it
names the trust profile, **not an alternate payload format**. Its `environment`
must be explicit (`staging` or separately approved `production`), and `settings`
contains `org_id`, `receiver_id`, `public_keys` and bounded transfer/retention
limits. Never use public test keys or promote a personal/staging inbox to
production. Use a fresh, separately approved private inbox for each trust boundary.
Company configs require `consumer_enabled:false`, `destinations:[]` and
`webhook_v4.consumer_destinations:false`.

Review `plan`, back up, stop the receiver, then explicitly `apply --approve` for
the storage upgrade. `serve` never silently migrates or adopts an unapproved
configuration. Full storage is refused rather than silently deleting permanent
recordings. Changing a config file alone does not activate it.

An authenticated **empty POST `/v4/check`** returns
`{version:4,state:"ready",auth_mode,binding_sha256,chunk_size:1048576}`.
The Hub adds required `attribution_version:1`; personal mode keeps the original
five fields. CHECK contains no email/person and performs no session, replay, media
or destination write. Its proof is a distinct sole-check shape without
user/session/event/features/binding. It cannot authorize DATA, and DATA cannot
authorize CHECK. An unauthenticated health check is not qualification.

Hub qualification observes the exact deployment-controlled allowlisted
URL/environment/org/receiver, refuses redirects, and requires the attribution
marker before storing the returned binding with the exact settings revision.
Missing or unsupported markers fail closed. An owner-entered URL or app-reported
success is not qualification. **Qualification is not activation.** Activation
additionally requires reviewed settlement of previously queued deliveries.

Updated Business apps declare `X-Aurora-Webhook-Version:4` on policy requests and
`protocolVersion:4` in upload-grant bodies. Both requests must also carry
`X-Aurora-Webhook-Attribution:1` to Aurora Business Hub.
Missing/unsupported attribution support returns `409 client_update_required`
before granting authority or consuming an upload device proof. The hint supplies
no identity or permission. The existing settings and pre-capture disclosure must
say: “Your verified work email goes to the company server with each upload.”
Only an activated exact tuple can advertise the current protocol. Queued requests
stay frozen to their original binding; never retarget them to bypass an update.

The binding digest is domain-separated SHA256 over deterministic nonsecret approved
features/retention/limits and pinned trust/receiver identity, not credentials,
paths or timestamps. Company mode adds top-level `attribution_version:1` to its
recursively sorted binding JSON; personal mode's binding is unchanged.
The Hub resolves the digest from the activation record; every DATA proof must
match the receiver's current approved binding before any data receipt. Changing
URL, identity, features, contract or trust/settings requires requalification and
separate reactivation. Source publication alone does neither.

## Retention and export

Completed metadata and audio are **permanent by default** (`retention_seconds:null`).
A receiver owner may explicitly approve finite retention. Its completion deadline
is frozen, not renewed by retries or edits. Partial audio has its own bounded
upload TTL; partial cleanup does not erase the metadata snapshot.

Receiver-owner offline commands `v4-export SESSION --output NEW_DIRECTORY` and
`v4-delete SESSION --approve` use the existing owner lock. Export distinguishes
current snapshot, exact original requests/digests, verified identity and completed
media. Deletion erases managed content, not external copies or protected backups.
There is **no client recording DELETE route**: deleting a meeting on a phone does
not delete the receiver's copy. Action-item DELETE removes only that item.

For an existing inbox, an upgrade preserves stored tables and media references;
it does not suspend previously configured expiry. Before changing senders,
separately approve a protected capture of still-retained content **including
media**, plus an explicit hold/archive decision. `backup` copies SQLite only,
not audio. Already expired content cannot be recovered by choosing permanence.
Never rewrite or replay queued requests to make them fit a different format.

The verified-email storage upgrade is additive and offline (`plan`, backup
including media, then `apply --approve` with the receiver stopped). Existing
event/audio email columns remain null: no profile lookup or retroactive fill can
establish what an earlier proof said. Email clears with that event's payload or
audio expiry/owner erasure; minimal stable-ID deduplication metadata can remain.

## Optional personal folder and agent delivery

By default, intake creates no downstream work. Set
`webhook_v4.consumer_destinations:true` only after approving the enabled
`destinations` and their content/provider/target authority; see the
[destination guide](agents.md). Company mode refuses this option and enabled
personal destinations.

Each accepted metadata operation routes only its own original request fields,
not an accumulated snapshot that could reveal earlier content. Exact retries
do not enqueue again. An authenticated connection check never dispatches anything.
Folder output and agent results are separate copies with their own retention.

## Failure handling

Invalid schema/path400; failed authentication401; denied field/feature403;
missing target404; revision/descriptor/idempotency conflict409; expired partial or
erased content410; oversized body/artifact413; unsupported content type/encoding415;
digest mismatch422; busy429 (`Retry-After:1`); unavailable503; full storage507.
JSON bodies are limited to1MiB, chunks to1MiB; body timeout15s. Never treat a mock,
a qualification check, a published source example or a status receipt as a real
phone recording proof. Native install, runtime activation and production acceptance
remain separate checks.

## Read-only database attribution example

The original request contains no authenticated user fields. Stable organization
and employee UUIDs are stored in the separate `owner` column; the first-admitted
signed work email is `webhook_v4_events.user_email`. Select one approved event with
a read-only connection and bound parameters:

```sql
SELECT e.session_id, e.event_id, e.revision, e.method, e.path, e.body_sha256,
       json_extract(e.owner, '$.auth_mode') AS auth_mode,
       json_extract(e.owner, '$.org_id') AS verified_org_id,
       json_extract(e.owner, '$.user_id') AS verified_employee_id,
       e.user_email AS verified_employee_email
FROM webhook_v4_events AS e
WHERE e.session_id = :session_id AND e.event_id = :event_id
  AND json_extract(e.owner, '$.org_id') = :org_id
  AND json_extract(e.owner, '$.receiver_id') = :receiver_id;
```

For example, after a hypothetical authenticated company delivery of the
[formatted conversation](../examples/webhook-v4/conversation.json), the selected
columns would look like this. IDs are fictional; this is a storage illustration,
not a signed proof or a database dump:

```json
{
  "session_id": "30000000-0000-4000-8000-000000000002",
  "event_id": "40000000-0000-4000-8000-000000000002",
  "revision": 1,
  "method": "POST",
  "path": "/v4/sessions",
  "body_sha256": "33a814098488a00b6e2027cccd5a533595ba7f1d5ebb16088b7e87898e68f7ab",
  "auth_mode": "operations",
  "verified_org_id": "example-company",
  "verified_employee_id": "20000000-0000-4000-8000-000000000001",
  "verified_employee_email": "employee@example.test"
}
```

The digest hashes that exact example file, including its formatting. Its speaker
`1`/label `Alex` is unrelated to the proof's employee UUID. A different signed
employee creates a different verified uploader; neither the body nor the original
company invitation can override it.

For Business, IDs and email come only from the verified signed proof. Consumer
has no verified employee identity/email; older stored events may have null email,
which must not be reconstructed. This is attribution at first admission, not a
live employee directory. `webhook_v4_audio.user_email` similarly records the
artifact's initialization proof, including audio-only recordings.

The current materialized meeting is `webhook_v4_sessions.snapshot`; each
`webhook_v4_events.raw` is a different original request with its own digest,
method/path and revision. Never call the current snapshot the original signed
payload. Offline export writes `snapshot.json`, exact `event-REVISION.json` files,
an `events.jsonl` ledger with each event's separate `verified_owner` and
`verified_user_email`, optional completed `audio.bin` and a final `receipt.json`.
Its audio entry carries the artifact's original `verified_user_email`; it is not
silently replaced by the latest metadata email.
