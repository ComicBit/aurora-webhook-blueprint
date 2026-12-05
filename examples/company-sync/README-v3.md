# Structured transcript manifest V3

V3 preserves the canonical finalized transcript blocks instead of flattening them
into one string. This is **source/contract support**, not a claim that a deployed
receiver or installed app has been activated for V3. Qualify the exact receiver
and disclose V3 before creating a new event; old V1/V2 events retain their bytes.

[The formatted V3 manifest](manifest-v3.json) is a **synthetic conformance example**,
with two attributed segments, overlapping tracks and one unattributed positive
sub-millisecond span. Its canonical compact bytes live in
[the shared parity fixture](../../fixtures/enterprise-local/manifest-v3.json).
It is not a real capture. The [sanitized real V2 delivery](README.md) remains
separate: its discarded speaker/timing structure cannot be reconstructed from text.

## Exact body

```json
{
  "event_id": "40000000-0000-4000-8000-000000000001",
  "outcome": "not_won",
  "recorded_duration_ms": 6000,
  "recording_started_at_ms": 1760000000000,
  "revision": 1,
  "session_id": "30000000-0000-4000-8000-000000000001",
  "text": {
    "summary": "Synthetic structured transcript conformance example, not a captured meeting.",
    "transcript": {
      "recording_samples": 96000,
      "sample_rate_hz": 16000,
      "segments": [
        {
          "end_sample": 16000,
          "id": "70000000-0000-4000-8000-000000000001",
          "speaker_id": "offline:microphone:speaker_0",
          "start_sample": 0,
          "text": "First speaker."
        },
        {
          "end_sample": 32000,
          "id": "70000000-0000-4000-8000-000000000002",
          "speaker_id": "offline:microphone:speaker_1",
          "start_sample": 12000,
          "text": "Second speaker, overlapping."
        },
        {
          "end_sample": 32015,
          "id": "70000000-0000-4000-8000-000000000003",
          "start_sample": 32001,
          "text": "Unknown speaker, sub-millisecond span."
        }
      ]
    }
  },
  "version": 3
}
```

## Timing and speakers

`text.transcript` is an object containing `sample_rate_hz: 16000`, the canonical
closed `recording_samples` extent, and a nonempty `segments` array. Every segment
preserves its canonical UUID, exact text, and session-relative start/end sample.
These are exact time coordinates, not upload or wall-clock timestamps:

| Segment | Start offset (seconds) | End offset (seconds) | Speaker reference |
| --- | --- | --- | --- |
| First | 0 | 1 | `offline:microphone:speaker_0` |
| Second | 0.75 | 2 | `offline:microphone:speaker_1` |
| Third | 2.0000625 | 2.0009375 | absent: unknown |

Divide a sample by 16,000 for seconds, or by 16 for milliseconds. Keep the integer
sample coordinates as the source of truth: rounding the third segment to integer
milliseconds would lose its positive duration. `recorded_duration_ms` remains
`recording_samples / 16` with integer floor. The optional recording-start UTC plus
a segment's relative offset gives a reported timeline, not authenticated clock truth.

Segments are ordered by `(start_sample, UUID)` and have unique canonical non-nil
UUIDs. Each range satisfies `0 <= start_sample < end_sample <= recording_samples`.
Independent tracks can overlap; do not enforce global non-overlap or merge
segments with matching speakers. Blank text and embedded newlines are retained.

`speaker_id` is an **opaque recording-local reference** from a stable assignment
whose ID matches the block's primary speaker. Provisional, unknown or missing
attribution is omitted, never borrowed from a neighboring block or invented.
The reference is 1–256 UTF-8 bytes, with no control characters or edge whitespace;
namespace colons are intentional. It is not a person's authenticated identity,
not the signed uploader UUID and not a display name inferred from the conversation.

No duplicate flat transcript or guessed human-name registry is sent. A consumer
can render these segments as speaker-labelled timestamped rows, or join their
text for a plain view without discarding the structured source.

## Other fields and compatibility

Summary and action items remain optional siblings of `text.transcript`. No title
field was added to the native sender. Audio, sales outcomes and exact optional
won-only amount/currency retain their V2 shape. Audio-only, outcome-only and
summary-only V3 events do not need a transcript object; silent captures do not
invent one. When present, a V3 transcript must be structured: null and string
values are rejected. V1/V2 retain their existing string/null semantics.

Version3 requires a separate explicit qualification for the exact Operations
environment/org/receiver. Default absent capability remains1; a receiver qualified
for2 is not automatically upgraded to3. Frozen old events are never re-encoded,
relabelled or silently downgraded during retry/resume. Routes `/v1/enterprise`,
JWT claim `v: 1`, trust profiles and existing scopes remain unchanged.

Operations policy/grant requests declare their decoder ceiling with
`X-Aurora-Manifest-Max-Version` (1,2,3). A missing header retains a ceiling of2;
only declared decoder3 plus explicit V3 tuple qualification can advertise3.
This is not a new receiver-upload header, body field, JWT claim or scope.

The receiver validates the structured schema, digest and authenticated uploader,
stores the original bytes in `enterprise_receipts.manifest`, and exports those
exact bytes. It does not create speaker/user copies or extend retention. The
existing [user/storage join](README.md#how-that-lands-in-sqlite) and
[read-only projection](../../scripts/enterprise-projection.sql) apply; the projection
recognizes V3 transcript objects and timing while keeping content/outcome revisions
independent. Speaker references never replace `enterprise_sessions.user_id`.

A successful source check is not a phone delivery, staged issuer policy activation,
new installed image or Production acceptance. Do not replay old meetings to claim
this feature has been exercised.
