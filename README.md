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

## Meeting content goes to your webhook, not Aurora Business Hub

For company webhook delivery, the Aurora app sends recording JSON—including
transcripts, speaker labels, titles, summaries and action items—and any approved
audio **directly to the customer's configured webhook**. **Aurora Business Hub
does not receive or store that meeting content.** It authorizes the transfer;
it is not a meeting-content relay or storage destination.

The Hub does handle account/company information and authorization metadata such
as request IDs, permissions and hashes. Separately enabled company activity
reporting is metadata too, not the transcript or audio. “No meeting content”
does not mean “no account or activity data.”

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
   company use verifies signed upload proofs from Aurora Business Hub.
3. **Check with fictional data.** Verify an authenticated, no-write connection
   check, then one synthetic recording before allowing real content.
4. **Connect through private HTTPS.** Use your trusted VPN or approved Tailscale
   Serve endpoint. Keep the receiver host awake and reachable.

The **[getting-started guide](docs/getting-started.md)** walks through the commands.
Prefer a coding agent? Copy the [setup prompt](prompts/connect-aurora.md); the
[onboarding skill](skills/connect-aurora/SKILL.md) keeps the same safe defaults.

For a company, agree on the exact organization, receiver, URL, public verification
keys and field permissions with your Aurora company-integration administrator.
Receiver setup, authenticated qualification and activation are separate steps.
Publishing this source does not install an app or enable a live connection.

## How company authentication identifies the sender

**Aurora Business Hub** is the Aurora-hosted service that checks employee
accounts, company membership and upload permissions. This is the customer-facing
name for the authorization backend. Its internal configuration name remains
**Operations**: `auth_mode:"operations"` means your receiver trusts proofs signed
by the Hub. It is **not another service you need to install**.

The employee signs into the Aurora app, **not your receiver**. For each upload:

1. **The app asks Aurora Business Hub for permission.** It sends the
   recording/event IDs, destination, operation and SHA-256 of the exact request
   bytes—not the transcript, notes or audio.
2. **Aurora checks the signed-in account and company membership.** If the
   account, enrolled device and company connection are authorized, it returns a
   short-lived signed upload proof containing the verified company ID, stable
   user ID and work email. These are not identity fields supplied by the app.
3. **The app sends the recording directly to your receiver.** The same HTTPS
   request carries the recording JSON in its body and the proof in its
   `Authorization: Bearer …` header.
4. **Your receiver verifies, then stores.** It checks Aurora's signature using
   the configured public keys, expiry, destination, permissions and exact request
   hash. Only an authorized request can create the recording/event entry. The
   verified company, user ID and email are stored alongside that event, separately
   from its original JSON.

**There is no second “add this user” request and no employee account to create in
the receiver.** The receiver stores the uploader's authenticated identity on the
recording/event; it does not create an employee directory. Group a user's
recordings by `(org_id, user_id)`, not by a speaker label or email-derived ID.
Each event retains the email verified when first accepted; an address change does
not create a different user or rewrite earlier events.

Personal signing credentials prove possession of that credential, not an employee
account. See the [complete company authentication flow](docs/webhook-v4.md#company-delivery-step-by-step)
and [database example](docs/webhook-v4.md#read-only-database-attribution-example).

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
