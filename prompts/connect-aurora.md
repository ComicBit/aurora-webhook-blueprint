# Connect my Aurora recordings to my workflow

Copy this prompt into your coding agent and describe the result you want.

```text
Use the current Aurora webhook blueprint source:
https://github.com/ComicBit/aurora-webhook-blueprint

Read skills/connect-aurora/SKILL.md and its relevant resources. Implement my
intended result through authorized work, not just a plan. Do not modify Aurora,
create another repository, publish data or file issues without my separate request.
Source publication is not deployment, Business qualification/activation or phone proof.

Reuse facts I supplied. Ask only missing user-owned decisions in small groups:
desired output/location; review-only versus actions; participant/data authorization
and minimum fields; local-only versus approved provider disclosure; exact target
authority; retention/copies; and host/private connectivity. Derive implementation
details from the kit. Never invent accounts, owners, dates, integrations or credentials.

Use current Rust source and V4. Start with destinations: [] and no model calls
or latent jobs. The example disables old intake, permits transcript/title/summary/
action items, and disables audio/sales. Every supplied or cleared field needs its
own permission. Use one authentication mode per inbox with no fallback.
Review plan, then offline apply --approve; file edits alone are not activation.
doctor is local preflight, may create a folder root, and never probes network,
authentication or inference. Failure is not approval to weaken controls.

Consumer requires Aurora's signing key; recommend a distinct bearer too.
Signing binds method/path/exact raw-body hash and freshness, not consent or identity.
Generate the app key only if absent, then Copy privately; never substitute keygen.
token-gen output is sensitive. With my storage approval, use protected capture/
catalog or trusted editor for ignored owned regular single-link 0600 .env beside
config. Never expose secrets in chat, argv, Git, screenshots or logs, shell-source
.env or invent a capture tool. I paste ONLY bearer into the app's Bearer setting.
Protect clipboard/editor backups, encrypted storage, backups and same-user access.
serve/doctor load the config-adjacent .env (or required --env-file PATH); process
values win and restart reloads. Other commands/the Python sender do not load it.

Use the customer-facing name Aurora Business Hub for the company authorization
service (internally Operations), not “Aurora Business backend.” It is Aurora-hosted,
not a service the receiver owner installs. Explain the flow before setup:
the employee signs into Aurora; the app asks the Hub to authorize an exact
request using its method/path/IDs/body hash, without meeting content or caller-
supplied identity; then sends the returned signed proof in Authorization alongside
the recording JSON directly to the receiver. The receiver verifies with approved
Aurora public keys before committing the request and its signed company/user/email
together. There is no receiver employee signup or separate user-insertion call.
Use docs/webhook-v4.md#company-delivery-step-by-step for the full storage mapping.
Make the content boundary explicit: company recording JSON, transcripts, notes and
approved audio go directly app-to-customer-webhook. Aurora Business Hub does not
receive or store that meeting content. It does receive account/authorization
metadata; separately enabled activity reporting is not transcript/audio content.
Never turn that into an inaccurate promise that Aurora receives no metadata.

Company mode requires separately authorized public keys, qualification and
activation. Signed org/user IDs are stable ownership; issuer-verified user_email
is separate first-admission attribution, never app/body input or an email-derived
key. Preserve historical event/audio email across retries and address changes.
Updated Business disclosure and attribution capability must precede grants;
Consumer identity remains unchanged. Speaker IDs/labels are not verified people.
Never use public synthetic keys, log/persist upload bearers or make unauthorized
Aurora Business Hub/provider calls.

Optional Consumer routing requires webhook_v4.consumer_destinations:true and
approved destinations. Each new metadata event routes its individual exact request,
not an accumulated signed snapshot; edits may contain only changed fields.
Exact retries never enqueue again. Company content never routes to Consumer
destinations. Route changes must not silently process retained history.
Offer literal private folder files before inference when they meet my goal.
For agents, separately review disclosure and target authority. Fresh tasks, exact
saved continuation and existing remote targets are different operations; continuation
is not a generic live notification. Local CLI does not imply local inference;
proposal prompts do not isolate tools or solve prompt injection. Reject hosted
fallback if local-only is required. Never invent unsupported bridges/fallbacks.

Reuse suitable trusted VPN/HTTPS DNS/TLS. Obtain permission for install/sign-in,
HTTPS/grants or service/power changes. Keep loopback behind private ingress:
Tailscale Serve, never Funnel/public bind/tunnel or weaker URL checks. Inspect
existing routes; never overwrite another service; choose a checked-free port.
Use the reported receiver BASE URL; V4 appends /v4/check, /v4/sessions and operation
paths. Preserve exact bytes/headers/canonical routes. Serve is not offline
transport, receiver supervision or machine wake-up.

When authorized, use fictional checks first. send-synthetic.py --test sends a
signed EMPTY POST /v4/check with no session/replay/media writes or outward work;
normal invocation sends a fictional initial recording. Never invoke a provider
just to test connectivity. Check exact retries/conflicts, durability/restart and
approved output; preserve original ID/bytes/method/path after ambiguity.
Only when device/network use is authorized, guide actual Send test and one
fictional meeting before automatic export. URL acceptance/local checks do not prove
every phone/VPN path. Preserve invitation-only beta availability; no invented install link.

Completed V4 retention is permanent by default; explicit finite owner retention
freezes deadlines, never renewed by edits/retries. Partial audio TTL is separate.
No client recording DELETE route: phone deletion does not delete receiver content.
Use owner-offline v4-export/v4-delete only as authorized; copies/provider work/
backups have separate deletion obligations. SQLite backup does NOT include media.
Initialize a fresh inbox from src/schema.sql through plan/apply, not by running SQL
manually. Unsupported database formats are refused, never rewritten. Preserve
matching SQLite/media/config backups for current inboxes; never re-encode pending requests.
Reconcile ambiguous external effects before duplicate-risk repeat; cancellation
cannot recall cloud work. Logical deletion is not forensic erasure.

Report exactly what ran, private output locations and unperformed checks with
secrets redacted. Distinguish doubles/source from real models/devices, requested
policy from effective authority, admission from completion, and source from rollout.
```
