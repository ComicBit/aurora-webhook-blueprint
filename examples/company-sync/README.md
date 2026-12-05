# A real Company Sync V2 delivery, sanitized for publication

This example was derived from a clean **104.741-second recording actually delivered
by the app to a qualified staging receiver**. The original manifest's raw SHA-256
was verified privately before creating this derivative. This is not a fabricated
field layout, and it is **not the original signed payload**.

**Compatibility capture:** this is V2, not the structured V3 format. See the
[V3 speaker/timing contract](README-v3.md). Lost source metadata is not inferred
from this capture or added to it after delivery.


## What was changed

- Transcript and summary wording were rewritten; people, places and company names
  were replaced. The transcript retains the original 11 newline-delimited blocks;
  the summary retains its six-line shape.
- Session, event and audio artifact UUIDs and the recording-start timestamp were
  replaced. Organization, receiver, uploader and storage timestamps in the
  companion files are demonstration values, not the real account's identity.
- The audio digest was replaced with 64 zeros. No audio or credential is included.
  This descriptor is for understanding the shape, **not replaying an upload**.
- The original field presence, JSON types, recording duration, audio length/media
  type, revision and `won` outcome were preserved. `title`, `action_items` and
  `sale_amount` were absent; they have not been invented for this example.

## The JSON body

Open [the formatted manifest](manifest-v2.json). It includes `text.transcript`
and `text.summary`. The transcript is **one JSON string**, not an array of turns.
JSON represents its line breaks as `\n`; below, each text block wraps for reading.
These paragraph breaks do not introduce speaker metadata:

> Hello.
>
> Alex, how are you?
>
> Doing well, thanks, Sam.
>
> I'm glad we could visit today. I want to understand the working culture here: how people make decisions, how the teams collaborate, and what keeps the work interesting. Shall we take a look?
>
> Yes, let's head inside.
>
> Great, let's go.
>
> The benches on the left are where we assemble and inspect small components before they reach the main production area. Farther down the building, the team is preparing the next batch for testing. Reliable results come from careful work at every step, not from one final inspection. We are hiring across engineering, operations and support, with teams in several locations. Someone joining us could spend the morning solving a manufacturing problem and the afternoon helping another team improve a test procedure. That variety matters: people can understand the whole product instead of seeing only their own task.
>
> How do you keep that sense of ownership as the company grows?
>
> We try to keep decisions close to the people doing the work. If a process adds paperwork but doesn't help quality or safety, we ask whether it needs to exist. Growth requires coordination, but it doesn't have to make every useful decision slow.
>
> Is this the entrance the team uses each morning?
>
> Yes. We put earlier prototypes and test hardware along this corridor. Some of them worked, and some taught us what to change. Walking past them is a reminder that progress comes from trying things, checking the result and sharing what we learned. It gives new colleagues a starting point for asking questions, too.

The V2 sender used for this capture joined finalized text blocks with newlines
and did not export structured speaker references or segment time coordinates.
One line is not guaranteed to equal one speaker turn. V3 fixes that at the native
source/contract level; this retained V2 capture is not relabelled or reconstructed.
Names appearing in text are not authenticated identities.

`summary` is also one string, here with a paragraph, a blank line and bullet lines.
The current Business sender has no title field. It includes a finalized summary
and finalized action items when available; absence does not mean an empty value.

`outcome: "won"` with no `sale_amount` is valid. It means **won, amount not supplied**,
not a zero-value sale and not a default currency. For an explicitly illustrative
won-with-amount case, see the separate [synthetic parser fixture](../../fixtures/enterprise-local/manifest-v2.json).
That fixture is not a second real capture.

## The authenticated uploader is separate

[verified-context.json](verified-context.json) is a **decoded, de-identified
context example**, not a JWT or an authentication credential:

```json
{
  "org_id": "example-company",
  "receiver_id": "example-sales",
  "user_id": "20000000-0000-4000-8000-000000000001",
  "session_id": "30000000-0000-4000-8000-000000000001",
  "event_id": "40000000-0000-4000-8000-000000000001",
  "manifest_sha256": "7d7ab3c6cd12192c1948afc80b152133ffefea9823a926ecb5592bfc0ee8bbe6"
}
```

The app signs in to Operations and requests short-lived authorization for the
chosen receiver and exact manifest digest. Operations signs its resolved
organization and employee UUID into the upload proof. The phone sends that proof
in `Authorization: Bearer …` directly to the private receiver alongside the body.
The receiver verifies its pinned issuer key, environment, audience, tenant,
receiver, expiry, scopes and exact raw-body digest **before storing attribution**.
The WorkOS access token is not sent to this receiver, and issuer private keys
never belong on it.

The body does not contain `user_id`. Adding it would not authenticate a sender;
this strict manifest rejects it. A speaker's name, app title, company requester
or workstation owner is not a substitute for the proof's employee UUID.

## How that lands in SQLite

[stored-rows.json](stored-rows.json) shows selected columns and the expected
read-only projection, using only the de-identified example values. It is not a
production database dump.

`enterprise_sessions` stores the verified uploader once per organization,
receiver and session:

```json
{
  "org_id": "example-company",
  "receiver_id": "example-sales",
  "session_id": "30000000-0000-4000-8000-000000000001",
  "user_id": "20000000-0000-4000-8000-000000000001",
  "latest_revision": 1
}
```

`enterprise_receipts` stores event/revision, the same org/receiver/session join,
`manifest_sha256`, the **original raw manifest bytes in its `manifest` BLOB**,
outcome and transfer/retention metadata. The manifest's transcript, summary and
reported timing stay inside that BLOB; they are not user or speaker records.
This example's raw formatted-file digest is `7d7ab3c6cd12192c1948afc80b152133ffefea9823a926ecb5592bfc0ee8bbe6`.
It is not the digest of the private capture, nor of a compact re-encoding.

Join the receipt to the session on **all three** keys to obtain its verified user:

```sql
SELECT s.org_id, s.receiver_id, s.user_id,
       e.session_id, e.event_id, e.revision, e.state, e.outcome,
       e.manifest_sha256,
       json_extract(CAST(e.manifest AS TEXT), '$.recorded_duration_ms') AS recorded_duration_ms,
       json_extract(CAST(e.manifest AS TEXT), '$.recording_started_at_ms') AS recording_started_at_ms
FROM enterprise_receipts AS e
JOIN enterprise_sessions AS s USING (org_id, receiver_id, session_id)
WHERE e.org_id = :org_id AND e.receiver_id = :receiver_id
  AND e.event_id = :event_id
  AND e.state = 'complete' AND e.expires_at > :as_of;
```

Use a read-only connection and bind the intended event and tenant. For a live
inbox use current Unix seconds for `:as_of`; the example's fixed projection clock
is only for reproducing its demonstration rows.

For per-session current state, [enterprise-projection.sql](../../scripts/enterprise-projection.sql)
selects the latest completed text/audio independently from the latest explicit
outcome/amount. An outcome-only revision does not erase the transcript; a later
explicit outcome without an amount does not resurrect an earlier amount.
Ten different signed employee UUIDs land as ten different `user_id` values.
Do not group a whole company under the original invitation requester.

## Versions and onboarding

The manifest is V2. The `/v1/enterprise` route namespace, the
`enterprise_operations_v1` trust-profile name and JWT claim `v: 1` remain unchanged:
those are separate versioned contracts, not reasons to rename the URL or config.

Follow the [Company Sync guide](../../docs/company-sync.md) for private ingress,
verified public upload pins, a separately bound inbox, receiver qualification,
retention and an approved first delivery. Consumer webhooks are a different
contract and do not provide this verified employee attribution.
