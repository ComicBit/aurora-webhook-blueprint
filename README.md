<p align="center">
  <a href="https://auroraisyours.com/">
    <img src="https://auroraisyours.com/assets/brand/og-aurora-2026-10.jpg" alt="Aurora — on-device AI meeting notes" width="760">
  </a>
</p>

<h1 align="center">Aurora Webhook Blueprint</h1>

<p align="center">
  <strong>Your meeting notes. Your next step.</strong><br>
  Connect Aurora to a private inbox and the agent workflow you choose.
</p>

<p align="center">
  <a href="prompts/connect-aurora.md"><img src="https://img.shields.io/badge/Copy_agent_setup_prompt-386650?style=for-the-badge" alt="Copy agent setup prompt"></a>
  <a href="docs/getting-started.md"><img src="https://img.shields.io/badge/Set_it_up_yourself-252525?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Set it up yourself"></a>
  <a href="https://auroraisyours.com/"><img src="https://img.shields.io/badge/Discover_Aurora-EEEAE2?style=for-the-badge&amp;logoColor=252525" alt="Discover Aurora"></a>
</p>

<p align="center">
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/built_with-Rust-386650?logo=rust" alt="Built with Rust"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-386650" alt="MIT license"></a>
</p>

## Take your Aurora notes further

[Aurora](https://auroraisyours.com/) transcribes and summarizes meetings,
interviews and lectures on your iPhone. No meeting bot. Consumer use needs no
Aurora account; on-device processing works offline after model setup.

This open-source blueprint is the next part of that workflow: a small,
self-hosted receiver for the transcripts, summaries and action items you choose
to export. Start with a private inbox. Add agent processing only when you know
what you want it to do and where the data may go. **The consumer webhook sends
no audio.**

**Integrating recordings?** Start with [unified Webhook V4](#unified-webhook-v4): timestamped transcript rows, optional speaker labels, delayed notes and ordered edits. Consumer and Business share the payload; authentication and approved features differ. Legacy contracts remain below for drain.


> **Looking for the app?** Aurora's iPhone beta is available by personal
> TestFlight invitation. [Join the waitlist](https://auroraisyours.com/#waitlist)
> or read [how invitations work](https://auroraisyours.com/beta/).
> The Mac app is in development; there is no public TestFlight install link yet.

## What you can build

- **A private meeting inbox.** Keep selected exports on your own host, inspect
  the original JSON and decide what to retain. No model account required.
- **A folder of portable notes.** Save exact JSON and literal Markdown with
  verifiable receipts—without asking a model to rewrite your meeting.
- **Digests and task proposals.** Opt into Claude Code, Codex or Hermes, or
  hand off to an approved Hermes Runs endpoint or existing Grok Bot routine.
  Choose a fresh task or an explicitly supported existing target; review its
  access before sharing content.

The default is **inbox-only**. You do not need a model account to get started.

## Unified Webhook V4

Open the **[formatted recording payload](examples/webhook-v4/session.json)** and
**[complete V4 integration guide](docs/webhook-v4.md)** before onboarding.
V4 receiver intake is explicitly opt-in. Source support is not native installation,
Operations activation or a live V4 capture; old pending requests keep their old routes/bytes.

<details>
<summary>Show a V4 transcript with speakers, timing, overlap and unknown attribution</summary>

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
    {"start": 0, "end": 1, "speaker": 1, "text": "Morning.\nCan we begin?"},
    {"start": 0.75, "end": 2, "speaker": 2, "text": "Yes — let's go."},
    {"start": 2, "end": 2.001, "speaker": null, "text": "  "}
  ]
}
```

</details>

This example is synthetic, not a reconstruction of private meeting content.
Offsets are recording-relative **seconds at millisecond precision**. Text and
overlaps are preserved; unknown speakers are `null`, not guessed names.
`recorded_at` is omitted here because unavailable capture-start time must not be invented.

The initial recording need not wait for a model. A later
[notes update](examples/webhook-v4/notes-update.json) supplies title/summary;
[action creation](examples/webhook-v4/action-add.json),
[completion](examples/webhook-v4/action-toggle.json) and
[removal](examples/webhook-v4/action-remove.json) use stable recording-local IDs.
Whole-transcript replacement and supplied speaker assignments are atomic.
Metadata revisions never restart or block independent resumable Business audio.

**Who owns the database row?** Business identity comes from the verified Operations
proof's organization and employee UUID—not the speaker registry, manifest, invitation
requester or workstation owner. Consumer credentials prove credential possession,
not an employee identity. The receiver checks the exact operation, target, raw bytes
and each approved field without authentication fallback.

Completed V4 content is **permanent by default**; only explicit receiver-owner
retention or local erasure changes that. Phone deletion never deletes the receiver copy.
Legacy retention does not change retroactively: preservation before cutover needs
a separately approved capture including media and an explicit hold/archive decision.

## Company onboarding: structured transcripts (V3)

**Legacy compatibility/drain only.** New unified V4 integrations use the guide above.
Do not re-encode retained or pending V1/V2/V3 requests as V4.

**Need speaker-labelled, timestamped conversation rows?** Manifest V3 retains the
canonical segment UUID, exact text, recording-relative sample start/end and an
available stable speaker reference. Open the
[formatted V3 manifest](examples/company-sync/manifest-v3.json),
[timing/speaker walkthrough](examples/company-sync/README-v3.md), and
[company setup and wire guide](docs/company-sync.md).

V3 is source/contract support requiring explicit receiver-specific qualification
and fresh disclosure, **not an automatic upgrade or a claim of installed/live V3
delivery**. Existing V1/V2 events keep their original bytes. The example below is
synthetic conformance data, not invented metadata attached to a real recording.

<details>
<summary>Show the structured V3 manifest with exact time coordinates and speaker references</summary>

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

</details>

The segments start at 0, 0.75 and 2.0000625 seconds on a 16,000 Hz session-relative
clock. Keeping exact sample coordinates preserves overlap and positive spans
shorter than one millisecond. Unknown/provisional speakers are omitted, not
invented; the reference is recording-local, not an authenticated person's name.
There is no duplicated flat transcript in V3.

### Captured V2 compatibility example

The [actual captured-and-sanitized V2 manifest](examples/company-sync/manifest-v2.json)
and [the same conversation rendered as lines](examples/company-sync/README.md)
remain available. This older shape contains flattened text; its lost speaker and
segment timing metadata cannot be recovered or relabelled as V3. Consumer webhook
setup is separate, below.

This example comes from an **actual 104.741-second app delivery**, sanitized for
publication: transcript/summary wording, identifiers, capture-start time and
account values were replaced. The audio digest is redacted and no audio is
included. Field presence and types, newline structure, duration and `won` outcome
are preserved. It is a readable derivative, **not the original signed bytes or a
replayable recording**. It has a summary, but no title, action items or sale amount.

<details>
<summary>Show the full, formatted captured-and-sanitized V2 manifest</summary>

```json
{
  "audio": {
    "artifact_id": "60000000-0000-4000-8000-000000000001",
    "length": 1377061,
    "media_type": "audio/mp4",
    "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
  },
  "event_id": "40000000-0000-4000-8000-000000000001",
  "outcome": "won",
  "recorded_duration_ms": 104741,
  "recording_started_at_ms": 1760000000000,
  "revision": 1,
  "session_id": "30000000-0000-4000-8000-000000000001",
  "text": {
    "summary": "TL;DR: The team describes a hands-on culture built around careful production, shared ownership and practical decision-making.\n\n• Small components are assembled and inspected before reaching the main production area.\n• Recruitment spans engineering, operations and support across several locations.\n• People can contribute to manufacturing and testing work across team boundaries.\n• Earlier prototypes are displayed to help colleagues discuss lessons from past work.",
    "transcript": "Hello.\nAlex, how are you?\nDoing well, thanks, Sam.\nI'm glad we could visit today. I want to understand the working culture here: how people make decisions, how the teams collaborate, and what keeps the work interesting. Shall we take a look?\nYes, let's head inside.\nGreat, let's go.\nThe benches on the left are where we assemble and inspect small components before they reach the main production area. Farther down the building, the team is preparing the next batch for testing. Reliable results come from careful work at every step, not from one final inspection. We are hiring across engineering, operations and support, with teams in several locations. Someone joining us could spend the morning solving a manufacturing problem and the afternoon helping another team improve a test procedure. That variety matters: people can understand the whole product instead of seeing only their own task.\nHow do you keep that sense of ownership as the company grows?\nWe try to keep decisions close to the people doing the work. If a process adds paperwork but doesn't help quality or safety, we ask whether it needs to exist. Growth requires coordination, but it doesn't have to make every useful decision slow.\nIs this the entrance the team uses each morning?\nYes. We put earlier prototypes and test hardware along this corridor. Some of them worked, and some taught us what to change. Walking past them is a reminder that progress comes from trying things, checking the result and sharing what we learned. It gives new colleagues a starting point for asking questions, too."
  },
  "version": 2
}
```

</details>

<details>
<summary>Read the transcript string as multiple lines</summary>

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

</details>

### Title, summary and speakers

- **Title:** the legacy V1–V3 Business sender does not include one. V4 can send
  optional `notes.title`; do not copy the Consumer V1 title field into a legacy Business body.
- **Summary:** sent as `text.summary` when finalized and available. Action items
  can also be sent as `text.action_items`: objects with `text` and `completed`.
  Neither is fabricated when absent; this capture has a summary and no action items.
- **Conversation:** V3 preserves structured canonical segments and stable speaker
  references with exact time coordinates. V1/V2 remain flattened strings; their
  old events are not upgraded. Unknown speakers remain unknown, and speaker
  references are not authenticated uploader identities.
- **Sale:** `won` without `sale_amount` means won with an unspecified amount,
  not zero. Optional amount/currency fields are explained in the guide; this
  real-capture example does not invent them.

### Which authenticated user lands in your database?

The manifest is the meeting body; user authentication is separate:

1. The signed-in app obtains an Operations-issued, short-lived upload proof for
   the exact organization, receiver, session, event and raw manifest digest.
2. The phone sends that proof in the HTTP `Authorization` header directly to
   your private receiver. It does **not** send its WorkOS access token there.
3. The receiver verifies the signature against your offline-pinned public upload
   key, plus environment, audience, tenant, receiver, expiry, scopes and digest.
4. Only then does it store the proof's `org_id` and `user_id` in
   `enterprise_sessions`. `enterprise_receipts` holds each event and its exact
   manifest BLOB, joined on `(org_id, receiver_id, session_id)`.

See the [decoded identity example](examples/company-sync/verified-context.json)
and [concrete SQLite rows](examples/company-sync/stored-rows.json), with the
[step-by-step body-to-user join](examples/company-sync/README.md#how-that-lands-in-sqlite).
These use replaced demonstration IDs, not real account data. Ten employees with
ten signed UUIDs remain ten uploaders; the company invitation requester, a name
in the transcript or the workstation owner is not automatically the uploader.
`user_id` is not a manifest field and cannot be supplied by meeting text.

### Connect a company, not a local fixture

Use the [Company Sync onboarding checklist](docs/company-sync.md#company-onboarding-checklist)
with your Operations administrator: approve the private destination, obtain the
exact org/receiver and authenticated public upload pins, configure a separately
bound inbox, then explicitly qualify the intended manifest version and disclose
it before a new delivery. V3 qualification must be separate from V2; deploying
source does not activate a live receiver or install a new app. Use current source,
not an old tagged preview, for new version support.

Manifests `version: 2` and `version: 3` do **not** rename `/v1/enterprise`,
`enterprise_operations_v1` or upload-proof claim `v: 1`. Public local fixture keys
remain a disposable synthetic lab, not company credentials. Existing V1/V2 events
retain their bytes and cannot be auto-upgraded, downgraded or replayed as V3.
Production destination/media approval and verification remain separate.

## Consumer webhook setup

### Let your coding agent help

Tell your agent what you want to happen after a meeting: save notes to a folder,
prepare a digest, or bring the context into a workflow you already use.

<p>
  <a href="prompts/connect-aurora.md"><img src="https://img.shields.io/badge/Open_%26_copy_the_setup_prompt-386650?style=for-the-badge" alt="Open and copy the setup prompt"></a>
  <a href="skills/connect-aurora/SKILL.md"><img src="https://img.shields.io/badge/Read_the_agent_skill-EEEAE2?style=for-the-badge" alt="Read the agent skill"></a>
</p>

Open the prompt, use the copy button on its text block, and paste it into your
coding agent. It will help you choose the destination, set up the receiver and
check a fictional meeting before you share anything real.

### Keep the connection private

Already have a trusted VPN? Keep it. Otherwise, **Tailscale Serve** gives your
receiver a private HTTPS address without opening it to the public internet.
Your receiving host needs to stay awake and connected.

<p>
  <a href="https://tailscale.com/"><img src="https://img.shields.io/badge/Meet_Tailscale-242424?style=for-the-badge&amp;logo=tailscale&amp;logoColor=white" alt="Meet Tailscale"></a>
  <a href="docs/networking.md"><img src="https://img.shields.io/badge/Private_connection_guide-EEEAE2?style=for-the-badge" alt="Private connection guide"></a>
</p>

Use Serve, not Funnel: this setup is for private access. The
[networking guide](docs/networking.md) walks through the choices.

### Set it up yourself

Use the **[getting-started guide](docs/getting-started.md)** for the complete
signed, database-only setup, a synthetic delivery check and an optional folder
destination.

Build from source with Rust 1.98 and a native C toolchain (SQLite is bundled):

```sh
git clone https://github.com/ComicBit/aurora-webhook-blueprint.git
cd aurora-webhook-blueprint
cargo build --release
cp config.example.json config.local.json
target/release/aurora-webhook --config config.local.json plan
target/release/aurora-webhook --config config.local.json apply --approve
```

Then copy Aurora's signing secret into a protected local `.env`, generate a
separate bearer token, and start `serve` as described in the guide.
`plan` only reviews configuration; `apply` initializes or activates it with the
receiver stopped. Neither sends historical meetings.

**Prefer a binary?** The [Rust 0.3.0 preview](https://github.com/ComicBit/aurora-webhook-blueprint/releases/tag/v0.3.0)
includes the native-tested macOS arm64 CLI and setup resources. Existing Rust
inboxes need an [offline backup and schema upgrade](docs/getting-started.md#upgrade-a-rust-schema-v1-inbox).
The older [0.2.0 macOS arm64 preview](https://github.com/ComicBit/aurora-webhook-blueprint/releases/tag/v0.2.0)
does **not** load `.env` or provide `token-gen`. See the
[prebuilt setup](docs/getting-started.md#prebuilt-macos-arm64-preview).
Existing [v0.1.0 downloads](https://github.com/ComicBit/aurora-webhook-blueprint/releases/tag/v0.1.0)
are the earlier Go receiver. Do not mix their configuration or commands;
[migrate retained history explicitly](docs/getting-started.md#migrate-from-the-go-010-inbox).


## How it works

1. **Choose the content in Aurora:** transcript, summary and action items, or
   both. Use an Aurora build that exposes webhook settings.
2. **Send over private HTTPS:** through your existing VPN or an approved
   Tailscale Serve endpoint, to the receiver on your own host.
3. **Save before acknowledging:** signature verification precedes JSON parsing;
   the receiver atomically commits the exact event and selected destination
   intents in SQLite before returning success. Same-id/same-byte deliveries
   create no new work or retention deadline; changed bytes with that id conflict.
4. **Deliver independently:** each enabled destination has its own durable
   state. Folder exports and bounded agent results are reviewable; a remote
   handoff reports admission, not a finished task.

A connectivity-test event never writes a folder, starts an agent or creates
backfill work. Ambiguous process/network failures are held for review, not
blindly retried. Adding a destination affects new events only; historical
delivery needs a separate, frozen preview and explicit backfill approval.

## Private by default. Processing by choice.

Aurora's on-device notes and this receiver's downstream processing are separate
privacy decisions. **Running an agent on your computer does not make its
inference local.** Approve the provider, content and retention before enabling it.

The receiver binds only to loopback. Its legacy inbox has configurable logical
storage limits and seven-day payload/result retention by default; finite
deduplication metadata remains for another 30 days. V4 completed content instead
defaults to permanent retention, with explicit receiver-owner finite retention available.
Folder copies, CLI profiles, provider histories and backups have separate policies.

Your host must stay awake and connected. Hermes task wake-up starts work on a
running host; it does not wake a sleeping computer. Private ingress is not an
offline transport, and prompt instructions are not a security boundary. Read
[security and operations](docs/security.md) before using real meeting content.

## Documentation

| I want to… | Read |
| --- | --- |
| Run the inbox or export to a folder | [Getting started](docs/getting-started.md) |
| Set up private HTTPS with my VPN or Tailscale | [Private networking](docs/networking.md) |
| Choose an agent operation and review its authority | [Agent guide](docs/agents.md) |
| Integrate shared V4 recordings, independent edits/audio and per-field authorization | [Webhook V4](docs/webhook-v4.md) |
| Understand the event fields and their limits | [Payload contract](docs/payload.md) |
| Onboard a company and understand structured transcripts, authenticated users and storage | [Company Sync](docs/company-sync.md) |
| Plan storage, consent, deletion and recovery | [Security and operations](docs/security.md) |
| Check what has actually been exercised | [Verification evidence](docs/verification.md) |

## License

The blueprint is [MIT licensed](LICENSE). See the [changelog](CHANGELOG.md) for
release history. Aurora's linked brand artwork is not included in the code's
MIT license grant.
