#!/usr/bin/env python3
"""Private, coalescing post-commit code index refresh; never commits or uses an LLM."""
import argparse
import contextlib
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import re
import subprocess
import sys
import tempfile
import time

SCRIPT = Path(__file__).resolve()
ROOT = SCRIPT.parent.parent
TOOL = Path.home() / ".local/bin/graphify"
HOST_LOCK = Path.home() / ".cache/graphify/commit-update.lock"
RESERVE = 20_000_000_000
TIMEOUT = 600


def environment():
    # Git's selective commit helper supplies a temporary private index. Neither
    # it nor repository redirection/config overrides may escape into workers.
    env = {k: v for k, v in os.environ.items()
           if not k.startswith("GIT_") and not k.startswith("GRAPHIFY_")}
    env.update(PYTHONHASHSEED="0", GRAPHIFY_MAX_WORKERS="1",
               GRAPHIFY_BACKEND="none", GRAPHIFY_NO_VIZ="1")
    return env


ENV = environment()


def git(*args):
    return subprocess.check_output(["git", "-C", str(ROOT), *args], env=ENV,
                                   timeout=15).decode().strip()


def atomic(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, temporary = tempfile.mkstemp(prefix=".state-", dir=path.parent)
    try:
        with os.fdopen(fd, "w") as stream:
            json.dump(value, stream, sort_keys=True)
            stream.write("\n")
        os.replace(temporary, path)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def load(path):
    return json.loads(path.read_text()) if path.exists() else {}


@contextlib.contextmanager
def lock(path, blocking=True):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a+") as stream:
        try:
            fcntl.flock(stream, fcntl.LOCK_EX | (0 if blocking else fcntl.LOCK_NB))
        except BlockingIOError:
            yield None
            return
        try:
            yield stream
        finally:
            fcntl.flock(stream, fcntl.LOCK_UN)


def snapshot():
    raw = subprocess.check_output(
        ["git", "-C", str(ROOT), "status", "--porcelain=v1", "-z", "--untracked-files=normal"],
        env=ENV, timeout=15)
    diff = subprocess.check_output(["git", "-C", str(ROOT), "diff", "--binary", "HEAD"],
                                   env=ENV, timeout=15)
    return {"head": git("rev-parse", "HEAD"), "dirty": bool(raw),
            "status_sha256": hashlib.sha256(raw).hexdigest(),
            "tracked_diff_sha256": hashlib.sha256(diff).hexdigest(),
            "untracked_content_captured": False, "observed_at": time.time()}


def capacity(paths, growth=0):
    for path in paths:
        free = shutil.disk_usage(path).free
        if free < RESERVE + growth:
            raise RuntimeError(f"capacity pending: {path}: {free} bytes free; "
                               f"need {RESERVE} reserve + {growth} growth")


def execute(command, state, lock_fds):
    # The guardian inherits writer/resource locks. If this worker is killed,
    # it drains/kills its own process group before those locks can be released.
    guardian = subprocess.Popen(
        [sys.executable, str(SCRIPT), "--execute", json.dumps(command), str(os.getpid()),
         str(state)], env=ENV, cwd=ROOT, pass_fds=tuple(lock_fds), start_new_session=True)
    result = guardian.wait()
    if result:
        raise RuntimeError(f"command failed ({result}): {' '.join(command)}; see worker.log")


def guarded_command(command, parent, state):
    child = None
    interrupted = False

    def stop(_signum, _frame):
        nonlocal interrupted
        interrupted = True

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    try:
        child = subprocess.Popen(command, env=ENV, cwd=ROOT, start_new_session=True)
        atomic(state / "command.json", {"worker_pid": parent, "guardian_pid": os.getpid(),
               "child_pid": child.pid, "process_group": child.pid,
               "command": command, "started_at": time.time()})
        deadline = time.monotonic() + TIMEOUT
        while child.poll() is None:
            if interrupted or os.getppid() != parent:
                raise RuntimeError("command owner exited; draining owned process group")
            if time.monotonic() > deadline:
                raise RuntimeError("command exceeded 600 seconds")
            capacity([ROOT, Path.home()])
            time.sleep(0.5)
        return child.returncode
    except Exception as error:
        print(f"[graphify] {error}", file=sys.stderr, flush=True)
        return 1
    finally:
        if child is not None:
            # Also remove extractor grandchildren after an unsuccessful parent.
            try:
                os.killpg(child.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                child.wait(timeout=3)
            except subprocess.TimeoutExpired:
                pass
            try:
                os.killpg(child.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            child.wait()


def restore_relations(raw_path, clustered_path, previous_path):
    # 0.9.126 cluster-only constructs a simple Graph, ignoring multigraph.
    # Import only its community assignments; raw AST relations stay authoritative.
    clustered = load(clustered_path)
    communities = {node["id"]: node["community"] for node in clustered["nodes"]
                   if "community" in node}
    del clustered
    direction = False
    if previous_path.exists():
        with previous_path.open() as stream:
            header = stream.read(4096)
        # Native and ecosystem JSON put direction first. Legacy layouts use
        # the full decoder rather than guessing from a nested node attribute.
        match = re.match(r'\s*\{\s*"directed"\s*:\s*(true|false)', header)
        direction = match.group(1) == "true" if match else bool(load(previous_path).get("directed", False))
    raw = load(raw_path)
    for node in raw["nodes"]:
        if node["id"] in communities:
            node["community"] = communities[node["id"]]
    links = raw.pop("edges", raw.get("links", []))
    for index, edge in enumerate(links):
        edge["key"] = index
    raw.update(links=links, directed=raw.get("directed", direction), multigraph=True)
    atomic(clustered_path, raw)


def aggregate_plan():
    aurora = ROOT if ROOT.name == "Aurora" else ROOT.parent / "Aurora"
    manifest = aurora / "graphify-out/ecosystem/sources.json"
    if not manifest.exists():
        return None
    records = load(manifest)["sources"]
    roots = [Path(record["root"]).resolve() for record in records]
    if ROOT not in roots:
        return None
    for root, record in zip(roots, records):
        if (root.name != "Aurora" and not root.name.startswith("aurora-")) or "bench" in root.name.lower():
            raise RuntimeError(f"disallowed aggregate repository: {root}")
        if record["repo"] != root.name or Path(record["graph"]).resolve() != root / "graphify-out/graph.json":
            raise RuntimeError(f"aggregate root/graph mismatch: {root}")
        if not re.fullmatch(r"[0-9a-f]{64}", record.get("sha256", "")):
            raise RuntimeError(f"missing aggregate source hash: {root}")
        if root != ROOT:
            with (root / "graphify-out/graph.json").open("rb") as stream:
                digest = hashlib.sha256()
                for block in iter(lambda: stream.read(1024 * 1024), b""):
                    digest.update(block)
            if digest.hexdigest() != record["sha256"]:
                raise RuntimeError(f"aggregate source hash changed outside managed update: {root}")
    if len(set(roots)) != len(roots):
        raise RuntimeError("duplicate aggregate roots")
    return aurora, roots


def refresh(state, fds):
    if not TOOL.is_file() or not os.access(TOOL, os.X_OK):
        raise RuntimeError(f"missing explicit Graphify tool: {TOOL}")
    output = ROOT / "graphify-out"
    output.mkdir(exist_ok=True)
    plan = aggregate_plan()
    size = (output / "graph.json").stat().st_size if (output / "graph.json").exists() else 0
    aggregate_size = 0
    if plan:
        aggregate_graph = plan[0] / "graphify-out/ecosystem/graph.json"
        aggregate_size = aggregate_graph.stat().st_size if aggregate_graph.exists() else 0
    # Read-only source graphs consume no new disk. Component normalization can
    # overlap raw + clustered + replacement JSON; aggregation stages one graph.
    capacity([output, Path.home()], max(3 * size, aggregate_size) + 64 * 1024 * 1024)
    before = snapshot()
    # Never point native update/watch at the live graph: native helpers mutate
    # it before clustering completes and cannot roll back a failed cluster.
    with tempfile.TemporaryDirectory(prefix=".commit-stage-", dir=output) as directory:
        stage = Path(directory)
        durable_cache = output / "cache"
        durable_cache.mkdir(exist_ok=True)
        staged_output = stage / "graphify-out"
        staged_output.mkdir()
        # Native cache.py keys AST entries by content/path plus extractor,
        # schema and grammar versions. Reuse that cache (and its stat index)
        # without sharing the staged manifest or any published graph files.
        (staged_output / "cache").symlink_to(durable_cache.resolve(), target_is_directory=True)
        execute([str(TOOL), "extract", str(ROOT), "--code-only", "--no-cluster",
                 "--max-workers", "1", "--out", str(stage)], state, fds)
        candidate = stage / "graphify-out/graph.json"
        raw = candidate.with_name("raw.json")
        candidate.rename(raw)
        execute([str(TOOL), "cluster-only", str(stage), "--graph", str(raw),
                 "--no-label", "--no-viz"], state, fds)
        execute([sys.executable, str(SCRIPT), "--restore-relations", str(raw),
                 str(candidate), str(output / "graph.json")], state, fds)
        after = snapshot()
        os.replace(candidate, output / "graph.json")
        # Private metadata is secondary to graph.json; only publish completed
        # extraction files, never transplant staging-root markers or caches.
        for name in ("manifest.json", ".graphify_build.json", ".graphify_analysis.json",
                     ".graphify_labels.json", "GRAPH_REPORT.md"):
            source = candidate.parent / name
            if source.is_file():
                os.replace(source, output / name)
    component = {"indexed_head": before["head"], "snapshot_before": before,
                 "snapshot_after": after, "exact_commit_coverage": False,
                 "snapshot_changed_during_index": before["head"] != after["head"] or
                 before["status_sha256"] != after["status_sha256"] or
                 before["tracked_diff_sha256"] != after["tracked_diff_sha256"],
                 "completed_at": time.time()}
    # Record component success even if the dependent aggregate subsequently fails.
    with lock(state / "state.lock"):
        status = load(state / "status.json")
        status["component"] = component
        atomic(state / "status.json", status)
    if plan:
        aurora, roots = plan
        ecosystem = aurora / "graphify-out/ecosystem"
        with tempfile.TemporaryDirectory(prefix=".commit-stage-", dir=ecosystem.parent) as directory:
            stage = Path(directory)
            command = [sys.executable, str(aurora / "tools/graphify-ecosystem.py")]
            for root in roots:
                command.extend(["--repo", str(root)])
            command.extend(["--out", str(stage)])
            execute(command, state, fds)
            capacity([ecosystem], 0)
            os.replace(stage / "graph.json", ecosystem / "graph.json")
            os.replace(stage / "sources.json", ecosystem / "sources.json")
    return component


def spawn(state):
    with (state / "worker.log").open("a") as log:
        subprocess.Popen([sys.executable, str(SCRIPT), "--worker"], cwd=ROOT, env=ENV,
                         stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                         start_new_session=True, close_fds=True)


def worker(state):
    with lock(state / "writer.lock", False) as writer:
        if writer is None:
            return 0
        deadline = time.monotonic() + TIMEOUT
        # A host-wide lock also covers the aggregate rebuild. Manual heavyweight
        # Graphify jobs must use this same permanent inode (never unlink it).
        with HOST_LOCK.open("a+") as host:
            while True:
                try:
                    fcntl.flock(host, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    if time.monotonic() >= deadline:
                        with lock(state / "state.lock"):
                            status = load(state / "status.json")
                            status.update(pending=True, phase="failed", worker_pid=None,
                                          finished_at=time.time(),
                                          error="host resource lock wait exceeded 600 seconds")
                            atomic(state / "status.json", status)
                        return 1
                    time.sleep(0.5)
            for _ in range(3):
                with lock(state / "state.lock"):
                    status = load(state / "status.json")
                    if not status.get("pending"):
                        return 0
                    generation = status["generation"]
                    status.update(worker_pid=os.getpid(), started_at=time.time(), phase="indexing")
                    atomic(state / "status.json", status)
                try:
                    component = refresh(state, [writer.fileno(), host.fileno()])
                    error = None
                except Exception as failure:
                    component = None
                    error = str(failure)
                    print(f"[graphify] pending: {error}", file=sys.stderr, flush=True)
                with lock(state / "state.lock"):
                    status = load(state / "status.json")
                    status.update(worker_pid=None, error=error, finished_at=time.time())
                    if component:
                        status["component"] = component
                        status["completed_generation"] = generation
                    status["pending"] = bool(error) or status["generation"] != generation
                    status["phase"] = "failed" if error else ("pending" if status["pending"] else "complete")
                    atomic(state / "status.json", status)
                    if error or not status["pending"]:
                        # Request publication and final unlock share state.lock:
                        # a late request either gets drained or launches a new owner.
                        fcntl.flock(writer, fcntl.LOCK_UN)
                        return int(bool(error))
            with lock(state / "state.lock"):
                fcntl.flock(host, fcntl.LOCK_UN)
                fcntl.flock(writer, fcntl.LOCK_UN)
                spawn(state)
    return 0


def main():
    if len(sys.argv) > 1 and sys.argv[1] == "--restore-relations":
        restore_relations(Path(sys.argv[2]), Path(sys.argv[3]), Path(sys.argv[4]))
        return 0
    if len(sys.argv) > 1 and sys.argv[1] == "--execute":
        return guarded_command(json.loads(sys.argv[2]), int(sys.argv[3]), Path(sys.argv[4]))
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--status", action="store_true", help="JSON status; exit 1 if pending or failed")
    mode.add_argument("--wait", action="store_true", help="request and wait up to 30 minutes")
    mode.add_argument("--foreground", action="store_true", help="request and run without detaching")
    mode.add_argument("--worker", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    state = Path(git("rev-parse", "--absolute-git-dir")) / "graphify-commit"
    state.mkdir(parents=True, exist_ok=True)
    HOST_LOCK.parent.mkdir(parents=True, exist_ok=True)
    if args.status:
        status = load(state / "status.json")
        # Never leave a killed worker looking live/current.
        with lock(state / "writer.lock", False) as idle:
            status["writer_active"] = idle is None
        print(json.dumps(status, sort_keys=True, indent=2))
        return int(not status or status.get("pending", True) or bool(status.get("error")))
    if args.worker:
        return worker(state)
    with lock(state / "state.lock"):
        status = load(state / "status.json")
        generation = status.get("generation", 0) + 1
        status.update(generation=generation, requested_head=git("rev-parse", "HEAD"),
                      requested_at=time.time(), pending=True)
        atomic(state / "status.json", status)
        if not args.foreground:
            spawn(state)
    print(f"[graphify] refresh pending; status: {SCRIPT} --status; log: {state / 'worker.log'}", file=sys.stderr)
    if args.foreground:
        result = worker(state)
        if result:
            return result
    if args.wait or args.foreground:
        deadline = time.monotonic() + 1800
        while time.monotonic() < deadline:
            with lock(state / "state.lock"):
                status = load(state / "status.json")
            if status.get("completed_generation", 0) >= generation and not status.get("pending"):
                return 0
            if status.get("error") and status.get("finished_at", 0) >= status["requested_at"]:
                print(status["error"], file=sys.stderr)
                return 1
            time.sleep(0.25)
        print("[graphify] refresh still pending after wait deadline", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as error:
        print(f"[graphify] request failed: {error}", file=sys.stderr)
        sys.exit(1)
