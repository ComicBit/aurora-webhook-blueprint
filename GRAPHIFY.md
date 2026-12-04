# Local Graphify navigation

Use an existing Graphify 0.9.126 installation (`$HOME/.local/bin/graphify`). Run commands in this repository root with a login shell that resolves that executable. Do not install dependencies or global Graphify integrations for this workflow.

## Scope and trust

Rust receiver and delivery source under `src/`, plus supported scripts and synthetic tests. `src/model.rs` is legitimate source and is not excluded.

The index is private, generated navigation data, not product truth or proof of runtime behavior. Read the actual source before editing. Code-only extraction omits prose, images and unsupported syntax; dynamic dispatch, JSX, macros, generated routes and runtime relationships can be incomplete. An absent edge is not proof of no dependency. Syntax failures can leave partial coverage. Check extraction warnings, source paths and counts before relying on results. Graphs become stale whenever source changes.

The installed SQL extra enables migration indexing. Read migration files directly to verify schema relationships. Manifest and module metadata can contribute no symbols; source indexing is not a database execution test.

Both `graphify-out/` and `.graphify-history/` are excluded by `.graphifyignore` and local Git metadata. Keep every generated graph, cache and retained baseline private. Do not upload source to a remote LLM. Only code-only extraction and clustering without labels are used here. The user-authorized repository-local post-commit hook below is the sole indexing automation; no watcher, service, global graph registration or global MCP change is authorized.

## Post-commit updates

The user-authorized repository-local hook is for onboarded repositories only, never bench.
From the exact authorized checkout:

```sh
python3 .githooks/install-graphify.py
python3 .githooks/graphify-update.py --status
```

The installer preserves existing hooks; this guide is not evidence that it ran or was pushed.
Post-commit requests an asynchronous refresh, so a successful commit is not a successful index.
Status prints JSON: exit 0 means completed/not pending; exit 1 means pending or failed.
Capacity, missing-tool and update failures must remain visible and pending, never fake indexed.
Retry and wait with `python3 .githooks/graphify-update.py --wait`.
The indexed HEAD is observational: extraction reads the checkout, possibly with dirty changes,
and records before/after dirty-tree facts; it is not proof of an exact committed snapshot.
The helper uses `$HOME/.local/bin/graphify`, code-only extraction, one AST worker and separate
clustering without labels or visualization. Heavy refreshes share the host file lock at
`~/.cache/graphify/commit-update.lock`; manual heavyweight commands must hold that same lock
and the disk admission below, preserving the mandatory 20 GB free-space reserve. Keep generated data
private and ignored. No LLM, watcher, daemon, global graph or global MCP registration.

## Extract and refresh safely

Use the managed helper for manual refreshes so disk admission, serialization and cache reuse
match post-commit updates:

```sh
python3 .githooks/graphify-update.py --foreground
```

To request a background refresh, run `python3 .githooks/graphify-update.py`.
Use `--status` to inspect results and `--wait` to request and wait for completion.
The helper preserves a mandatory 20 GB free-space reserve and admits temporary growth before
extracting. Never lower this floor or delete another owner's data to make room.
Preserve required prior baselines; do not copy the full graph history on every refresh.
A failed or interrupted refresh remains pending, not a verified current index.
No remote semantic extraction, LLM labels, watchers or automatic pushes are authorized.

## Query the local graph

~~~sh
graphify query "receiver startup" --seed src_server_serve --graph graphify-out/graph.json --budget 700 --depth 1
graphify explain "src_server_serve" --graph graphify-out/graph.json
~~~

Inspect source files named by the result. Exit 3 means ambiguous names; use a reported exact node ID or file path. Exit 4 means no matching node. Check that `graphify-out/graph.json` exists, node source paths stay inside this repository, credentials and generated data are absent, and every edge endpoint names a node. Compare represented source files with the supported, nonexcluded code file inventory; report omissions rather than claiming whole-repository coverage.

