# Repository navigation

See [README.md](README.md) for the application and [GRAPHIFY.md](GRAPHIFY.md) for private local code navigation and safe index refresh. From this root after extraction, run `graphify query "receiver startup" --seed src_server_serve --graph graphify-out/graph.json`. Read the referenced source before editing.

## Scoped publication

By default, commit and push completed, verified owned changes to the authorized development
branch unless the owner explicitly says otherwise. Preserve other owners' staged and working
changes. Never publish secrets, restricted provider files, generated graphs or recordings.
Never push directly to production or archive refs. A production, detached or backup checkout
requires an explicit safe development publication target; report ambiguity rather than inventing one.
This default does not authorize new issues, branches, worktrees or PRs outside the assigned scope.
Publication is not deployment or proof of acceptance; production authority and gates stay unchanged.
