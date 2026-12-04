#!/usr/bin/env python3
"""Install only the managed post-commit Graphify section; preserve hooksPath."""
import fcntl
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
START = "# graphify-commit-start"
END = "# graphify-commit-end"


def git(*args):
    env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    return subprocess.check_output(["git", "-C", str(ROOT), *args], env=env,
                                   timeout=15).decode().strip()


def replace(path, text, mode):
    fd, temporary = tempfile.mkstemp(prefix=".graphify-install-", dir=path.parent)
    try:
        with os.fdopen(fd, "w") as stream:
            stream.write(text)
            stream.flush()
            os.fchmod(stream.fileno(), mode)
        os.replace(temporary, path)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def main():
    if len(sys.argv) != 1:
        raise ValueError("usage: python3 .githooks/install-graphify.py")
    runner = ROOT / ".githooks/graphify-update.py"
    if not runner.is_file():
        raise ValueError(f"missing canonical runner: {runner}")
    hook = Path(git("rev-parse", "--path-format=absolute", "--git-path", "hooks")) / "post-commit"
    hook.parent.mkdir(parents=True, exist_ok=True)
    state = Path(git("rev-parse", "--absolute-git-dir")) / "graphify-commit"
    state.mkdir(parents=True, exist_ok=True)
    # Resolve symlinks to preserve existing hook dispatchers, not replace links.
    hook = hook.resolve()
    with (state / "install.lock").open("a+") as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        original = hook.read_text() if hook.exists() else "#!/bin/sh\n"
        mode = stat.S_IMODE(hook.stat().st_mode) if hook.exists() else 0o755
        first, separator, body = original.partition("\n")
        if not first.startswith("#!"):
            first, body = "#!/bin/sh", original
        elif not re.search(r"(?:^|[/ ])(?:sh|bash|dash|zsh|ksh)(?:\s|$)", first[2:]):
            raise ValueError(f"refusing non-shell hook; preserve its dispatcher manually: {hook}")
        slot = "# graphify-install-managed-slot\n"
        if slot in body:
            raise ValueError(f"reserved installer marker in {hook}")
        for start, end in ((START, END), ("# graphify-hook-start", "# graphify-hook-end")):
            if body.count(start) != body.count(end) or body.count(start) > 1:
                raise ValueError(f"unbalanced or duplicate managed markers in {hook}")
            if start in body:
                body = re.sub(r"(?m)^" + re.escape(start) + r"\r?\n.*?^" +
                              re.escape(end) + r"(?:\r?\n|$)",
                              "" if slot in body else slot, body, flags=re.DOTALL)
                if start in body or end in body:
                    raise ValueError(f"unrecognized managed section in {hook}")
        # Replace an existing section in place; otherwise prepend before any
        # terminal exec/exit. Every unrelated handler byte remains in order.
        block = (f"{START}\n"
                 "# Async local AST refresh; errors remain visible in private status/logs.\n"
                 "(\n"
                 "    _graphify_root=$(git rev-parse --show-toplevel) || exit 0\n"
                 "    if ! python3 \"$_graphify_root/.githooks/graphify-update.py\"; then\n"
                 "        printf '%s\\n' '[graphify] refresh request failed; inspect graphify-commit/worker.log in the Git directory' >&2\n"
                 "    fi\n"
                 ")\n"
                 f"{END}\n")
        updated = first + "\n" + (body.replace(slot, block) if slot in body else block + body)
        if updated != original or not mode & stat.S_IXUSR:
            backup = state / "post-commit.before-graphify"
            if hook.exists() and not backup.exists():
                backup.write_bytes(hook.read_bytes())
                backup.chmod(0o600)
            replace(hook, updated, mode | stat.S_IXUSR)
        # Graph outputs are private even in repos without a versioned ignore.
        exclude = Path(git("rev-parse", "--path-format=absolute", "--git-path", "info/exclude"))
        exclude.parent.mkdir(parents=True, exist_ok=True)
        ignored = exclude.read_text() if exclude.exists() else ""
        if "/graphify-out/" not in ignored.splitlines():
            replace(exclude, ignored + ("\n" if ignored and not ignored.endswith("\n") else "") +
                    "/graphify-out/\n", stat.S_IMODE(exclude.stat().st_mode) if exclude.exists() else 0o644)
    print(f"Installed Graphify post-commit section: {hook}")
    print(f"Status: python3 {runner} --status")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as error:
        print(f"Graphify hook install failed: {error}", file=sys.stderr)
        sys.exit(1)
