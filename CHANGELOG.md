# Changelog

## Unreleased

- Unified personal and company delivery on one recording format: timestamped
  transcript rows, optional speaker labels and notes, ordered edits and separate
  resumable company audio.
- Added operation- and exact-body-bound authentication, per-field permissions,
  authenticated no-write qualification and separate company activation.
- Completed recordings are permanent by default, with explicit receiver-owner
  retention, local export and erasure. Source publication does not deploy or
  activate a receiver or native sender.
- Consolidated onboarding, documentation and agent instructions around the current
  contract. Removed superseded public payload examples and local-lab setup;
  compatibility coverage remains internal for pending-delivery safety.
- Added machine-readable JSON Schema and OpenAPI, formatted conversation examples
  and offline contract validation.
- Personal folder and agent destinations require an explicit current-intake opt-in;
  company intake cannot activate those destinations.
- Added signed verified work-email attribution to company delivery, with stable
  account/company IDs, immutable first-event/audio provenance and explicit
  attribution-aware app/receiver qualification. Recording JSON stays unchanged.
- Added an offline additive attribution-storage upgrade without historical email
  backfill; payload/media erasure also clears its corresponding stored email.

Earlier releases remain in the repository's [Git history](https://github.com/ComicBit/aurora-webhook-blueprint/commits/main/).
