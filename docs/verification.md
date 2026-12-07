# Verification and evidence limits

Current onboarding targets the Rust source and [Webhook V4](webhook-v4.md).
The [schema](../schema/webhook.schema.json) and [OpenAPI](../schema/openapi.json)
describe that interface; examples are synthetic, not captured phone traffic.
Source support, publication, local qualification and activation are different
claims. None alone establishes a deployed or working native path.

## Check the public contract locally

From the repository root, in a development Python environment:

```sh
python -m pip install -r scripts/requirements-contract.txt
python scripts/check-contract.py
```

This validates the JSON Schema, OpenAPI references, current examples and negative
contract cases without starting a receiver or contacting a provider. Exact-byte
and stateful behavior still belongs to the Rust parser and focused receiver tests.

## What each check can establish

| Evidence | What it establishes | What it does not establish |
| --- | --- | --- |
| `plan` | Proposed configuration review | Activation or delivery |
| `doctor` | Local config/files/environment prerequisites | Network, authentication, provider or effective-policy success |
| Authenticated empty `POST /v4/check` | Current receiver/authentication readiness without content writes or destination work | Device delivery, Business activation or model behavior |
| Synthetic metadata request and exact retry | The exercised receipt/revision/idempotency path | Real recording capture or downstream correctness |
| Focused source tests/process doubles | Their exercised deterministic behavior | Live provider authentication, inference or server policy |
| Actual authorized device Send test | That device/network/check path | Other platforms, real content flow or automatic export |
| Actual authorized fictional meeting | That exercised end-to-end content path | Unexercised fields, targets, recovery or production certification |

Report the exact revision, commands, platform and observed outcomes for any new
verification. Do not reuse historical counts, tagged binary behavior, configured
CI or a user report as proof that the current source passed. Deployment,
Business activation, provider behavior and phone delivery require independently
recorded checks of those actual paths.

## Before real or automatic export

When separately authorized, use fictional content to check authentication
rejection, per-field permission rejection, durable receipt, exact retries,
changed-byte/revision conflicts, restart behavior, no-work CHECK, configured
Consumer output, retention/deletion and review of ambiguous delivery. Verify
Business signed organization/user attribution separately from speaker labels;
Operations content must never enter Consumer destinations.

Actual device/private VPN/TLS paths, effective grants, host wake/reboot behavior,
provider credentials/tools/retention, audio resume, capacity, backup restoration
and physical power-loss behavior each need their own evidence. SQLite backup
alone does not preserve media. Do not invoke a provider just to test connectivity.

Linux/other architectures, hosted CI success, fully offline inference,
downstream exactly-once effects, prompt-injection immunity, multiuser isolation
and compliance certification are not implied by source support. A model's
`completed` result is not proof of correctness; remote `handed_off` means
admission only. Read [security and recovery](security.md).
