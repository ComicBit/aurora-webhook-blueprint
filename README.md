<p align="center">
  <a href="https://auroraisyours.com/">
    <img src="https://auroraisyours.com/assets/brand/og-aurora-2026-10.jpg" alt="Aurora — on-device AI meeting notes" width="760">
  </a>
</p>

# Aurora Webhook Blueprint

Receive Aurora recordings on your own server: timestamped transcripts, speaker
labels, titles, summaries and action items. Keep them in a private inbox, export
them to files, or send them to a workflow you explicitly approve.

**One recording format for personal and company use.** The payload is the same;
authentication and the content you permit are different. The current protocol is
Webhook V4. Start from the current source, not an older release binary.

[Set up the receiver](docs/getting-started.md) ·
[Payload & API guide](docs/webhook-v4.md) ·
[JSON Schema](schema/webhook.schema.json) ·
[OpenAPI](schema/openapi.json) ·
[Agent setup prompt](prompts/connect-aurora.md)

## What does the payload look like?

A recording contains transcript rows with recording-relative start/end times,
a speaker reference and the original text. Notes can be included immediately or
arrive later. Here is a short example; open the
**[formatted conversation with notes](examples/webhook-v4/conversation.json)**
for a longer, multi-speaker recording.

```json
{
  "version": 4,
  "event_id": "40000000-0000-4000-8000-000000000001",
  "session_id": "30000000-0000-4000-8000-000000000001",
  "revision": 1,
  "duration_seconds": 6,
  "speaker_count": 2,
  "speakers": {
    "1": "Alex",
    "2": "Speaker 2"
  },
  "transcript": [
    {
      "start": 0,
      "end": 1,
      "speaker": 1,
      "text": "Morning.\nCan we begin?"
    },
    {
      "start": 0.75,
      "end": 2,
      "speaker": 2,
      "text": "Yes — let's go."
    },
    {
      "start": 2,
      "end": 2.001,
      "speaker": null,
      "text": "  "
    }
  ]
}
```

All public example dialogue, names, IDs and values are **synthetic**, not private
meeting data. The [formatted JSON file](examples/webhook-v4/session.json) contains
this same short recording.

- **Timing:** seconds from the recording start, at millisecond precision. Rows
  may overlap; text, whitespace and line breaks are preserved.
- **Speakers:** numbers belong to this recording. Labels are optional;
  `speaker: null` means unknown. A label is not an authenticated user.
- **Title and summary:** optional `notes.title` and `notes.summary`. They are
  omitted when unavailable or disabled, not fabricated. A
  [later notes update](examples/webhook-v4/notes-update.json) does not resend audio.
- **Action items:** optional `notes.action_items`, each with a stable local `id`,
  `text` and `completed` flag. Edits use their own requests and revisions.
- **Recording start:** optional `recorded_at` is the actual capture time. Missing
  time stays missing; it is not replaced with the upload time.
- **Audio and sales:** separate, explicitly approved company features. Personal
  delivery includes neither audio nor sales data.

See the [request sequence and field rules](docs/webhook-v4.md) for notes,
action-item changes, speaker renames, transcript replacement and resumable audio.

## Get connected

1. **Run a private receiver.** Build the source and initialize the example config.
   It starts with no folder, agent or provider destinations enabled.
2. **Choose authentication.** Personal use verifies Aurora's signing secret;
   company use verifies Operations-issued proofs against pinned public keys.
3. **Check with fictional data.** Verify an authenticated, no-write connection
   check, then one synthetic recording before allowing real content.
4. **Connect through private HTTPS.** Use your trusted VPN or approved Tailscale
   Serve endpoint. Keep the receiver host awake and reachable.

The **[getting-started guide](docs/getting-started.md)** walks through the commands.
Prefer a coding agent? Copy the [setup prompt](prompts/connect-aurora.md); the
[onboarding skill](skills/connect-aurora/SKILL.md) keeps the same safe defaults.

For a company, agree on the exact organization, receiver, URL, public verification
pins and field permissions with your Operations administrator. Receiver setup,
authenticated qualification and activation are separate steps. Publishing this
source does not install an app or enable a live connection.

## Which user is stored in the database?

The meeting JSON does **not** contain the authenticated uploader.

For company delivery, Operations verifies the signed-in employee's work email and
active company membership, then signs their stable account UUID, company ID and
verified work email into a short-lived proof for this exact upload. The receiver
stores those details **separately from the meeting body**. Each event keeps the
email attested at its first admission; an email change does not create a new user
or rewrite history. A transcript speaker, invitation requester or computer owner
is not a substitute for the verified employee.

Personal signing credentials prove possession of that credential, not an employee
account. See the [database attribution example](docs/webhook-v4.md#read-only-database-attribution-example)
for the actual tables and read-only query.

## Your data, your decisions

Completed recordings are **retained permanently by default**. The receiver owner
can explicitly configure finite retention or erase a local recording. Deleting a
meeting on a phone does not delete the receiver copy. Backups and exported files
have their own retention policies.

Folder exports and agent processing require separate, explicit configuration.
Running an agent on your own computer does not mean its inference stays local.
Approve the provider, content and target before enabling it; company intake never
runs personal folder or agent destinations.

## Documentation

- [Getting started](docs/getting-started.md) — build, configure and test the inbox.
- [Payload & API](docs/webhook-v4.md) — fields, updates, audio, authentication and storage.
- [Private networking](docs/networking.md) — private HTTPS without a public tunnel.
- [Folder & agent destinations](docs/agents.md) — approved processing and its limits.
- [Security & operations](docs/security.md) — retention, backups, erasure and recovery.
- [Verification](docs/verification.md) — source checks versus live-delivery evidence.

[Aurora](https://auroraisyours.com/) is available through personal beta invitations;
[join the waitlist](https://auroraisyours.com/#waitlist). There is no public
TestFlight install link. This receiver is [MIT licensed](LICENSE); the linked
Aurora brand artwork is not included in that license.
