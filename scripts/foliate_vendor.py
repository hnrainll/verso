#!/usr/bin/env python3
"""Reconstruct vendored foliate-js from a pinned upstream and ordered patches."""

import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import tempfile


class VendorError(Exception):
    pass


def run(args, cwd=None, capture=False, env=None):
    result = subprocess.run(args, cwd=cwd, env=env, stdout=subprocess.PIPE if capture else None,
                            stderr=subprocess.PIPE if capture else None)
    if result.returncode:
        detail = result.stderr.decode(errors="replace").strip() if capture else ""
        raise VendorError("Command failed: {}{}".format(" ".join(map(str, args)),
                                                       "\n" + detail if detail else ""))
    return result.stdout if capture else None


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def entries(path):
    return [line.strip() for line in path.read_text().splitlines()
            if line.strip() and not line.lstrip().startswith("#")]


def source_files(root):
    files = entries(root / "scripts/foliate-js-files.txt")
    if not files or len(set(files)) != len(files):
        raise VendorError("Source file list is empty or contains duplicates")
    for name in files:
        p = PurePosixPath(name)
        if not p.parts or p.is_absolute() or any(part in ("..", ".git") for part in p.parts) \
                or str(p) != name or "\\" in name:
            raise VendorError("Unsafe source path: " + name)
    return files


def patch_files(root):
    directory = root / "patches/foliate-js"
    names = entries(directory / "series")
    if len(set(names)) != len(names):
        raise VendorError("Duplicate patch in series")
    for name in names:
        if not re.fullmatch(r"[0-9]{4}-[A-Za-z0-9_.-]+\.patch", name):
            raise VendorError("Unsafe patch name: " + name)
        if not (directory / name).is_file() or (directory / name).is_symlink():
            raise VendorError("Missing patch or symlink: " + name)
    unlisted = set(p.name for p in directory.glob("*.patch")) - set(names)
    if unlisted:
        raise VendorError("Patches missing from series: " + ", ".join(sorted(unlisted)))
    return [directory / name for name in names]


def tree_hashes(directory):
    hashes = {}
    for p in sorted(directory.rglob("*")):
        if p.is_symlink():
            raise VendorError("Symlink in vendor tree: " + str(p))
        if p.is_file():
            hashes[p.relative_to(directory).as_posix()] = digest(p)
    return hashes


def metadata_text(upstream, patches):
    return "".join("{}={}\n".format(key, upstream[key])
                   for key in ("repo", "commit", "date", "subject")) + \
        "local_patches=" + ",".join(p["file"] for p in patches) + "\n"


def manifest(root, stage, upstream):
    return {
        "version": 1,
        "upstream": upstream,
        "patches": [{"file": p.name, "sha256": digest(p)} for p in patch_files(root)],
        "series_sha256": digest(root / "patches/foliate-js/series"),
        "source_files_sha256": digest(root / "scripts/foliate-js-files.txt"),
        "files": tree_hashes(stage),
    }


def read_lock(root):
    lock = json.loads((root / "scripts/foliate-js-lock.json").read_text())
    if lock.get("version") != 1 or not re.fullmatch(r"[0-9a-f]{40}", lock["upstream"]["commit"]):
        raise VendorError("Invalid foliate-js lock format or commit")
    return lock


def check_local(root, lock, check_patch_hashes=True):
    actual = tree_hashes(root / "foliate-js")
    changed = [name for name in sorted(set(actual) | set(lock["files"]))
               if actual.get(name) != lock["files"].get(name)]
    if changed:
        raise VendorError("Unrecorded vendor changes (move edits into patches first): " + ", ".join(changed))
    if check_patch_hashes:
        current = manifest(root, root / "foliate-js", lock["upstream"])
        if current != lock:
            raise VendorError("Patch/series/source-list checksum mismatch; run update after reviewing changes")
    expected = metadata_text(lock["upstream"], lock["patches"])
    if (root / "scripts/foliate-js-upstream.txt").read_text() != expected:
        raise VendorError("Upstream metadata differs from lock")


def prepare(root, workspace, repo, ref):
    if not ref or ref.startswith("-") or any(c in ref for c in "\n\r"):
        raise VendorError("Invalid upstream ref")
    clone = workspace / "upstream"
    clone.mkdir()
    run(["git", "init", "-q", str(clone)])
    # Transport override allows offline reconstruction from a local mirror.
    transport = os.environ.get("FOLIATE_JS_REPO", repo)
    run(["git", "remote", "add", "origin", transport], cwd=clone)
    run(["git", "-c", "http.version=HTTP/1.1", "fetch", "--quiet", "--depth", "1", "origin", ref], cwd=clone)
    def git_text(*args):
        return run(["git", *args], cwd=clone, capture=True).decode().strip()
    commit = git_text("rev-parse", "FETCH_HEAD^{commit}")
    upstream = {"repo": repo, "commit": commit,
                "date": git_text("show", "-s", "--format=%cs", commit),
                "subject": git_text("show", "-s", "--format=%s", commit)}
    stage = workspace / "foliate-js"
    stage.mkdir()
    allowed = source_files(root)
    for name in allowed:
        data = run(["git", "show", "{}:{}".format(commit, name)], cwd=clone, capture=True)
        target = stage / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    # Isolate git apply from the user's checkout and index.
    run(["git", "init", "-q", str(stage)])
    for patch in patch_files(root):
        print("Applying " + patch.name, flush=True)
        try:
            stats = run(["git", "apply", "--numstat", str(patch)], cwd=stage, capture=True).decode()
            touched = [line.split("\t", 2)[2] for line in stats.splitlines()]
            if not touched or any(name not in allowed for name in touched):
                raise VendorError("Patch touches paths outside the source file list")
            run(["git", "apply", "--check", "--whitespace=error", str(patch)], cwd=stage, capture=True)
            run(["git", "apply", "--whitespace=error", str(patch)], cwd=stage, capture=True)
        except VendorError as error:
            raise VendorError("Patch failed: {}\n{}\nExisting vendor files were not replaced. "
                              "If upstream already fixed this issue, review the fix and remove the patch explicitly."
                              .format(patch.name, error)) from error
    shutil.rmtree(stage / ".git")
    if set(tree_hashes(stage)) != set(allowed):
        raise VendorError("Patched output does not match source file list")
    return stage, upstream


def validate(root, stage, workspace):
    run([sys.executable, "-m", "unittest", "discover", "-s", str(root / "tests/security"),
         "-p", "test_*.py"])
    run(["node", "--test", "--test-timeout=15000", str(root / "tests/security/foliate.test.mjs")],
        env={**os.environ, "FOLIATE_JS_DIR": str(stage)})
    # Compile/test the candidate resources without modifying the actual vendor tree.
    crate = workspace / "verso"
    crate.mkdir()
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copy2(root / name, crate / name)
    shutil.copytree(root / "src", crate / "src")
    shutil.copytree(stage, crate / "foliate-js")
    run(["cargo", "test", "--locked", "--manifest-path", str(crate / "Cargo.toml")],
        env={**os.environ, "CARGO_TARGET_DIR": str(root / "target")})


def install(root, stage, lock):
    # Stage on the destination filesystem; roll back all installed files on error.
    with tempfile.TemporaryDirectory(prefix=".foliate-install-", dir=root) as temp:
        transaction = Path(temp)
        candidate = transaction / "candidate"
        shutil.copytree(stage, candidate)
        dest = root / "foliate-js"
        lock_path = root / "scripts/foliate-js-lock.json"
        text_path = root / "scripts/foliate-js-upstream.txt"
        new_lock = transaction / "new-lock.json"
        new_text = transaction / "new-upstream.txt"
        new_lock.write_text(json.dumps(lock, indent=2, ensure_ascii=False, sort_keys=True) + "\n")
        new_text.write_text(metadata_text(lock["upstream"], lock["patches"]))
        backups = []
        try:
            for index, (path, incoming) in enumerate(((dest, candidate), (lock_path, new_lock),
                                                      (text_path, new_text))):
                backup = transaction / ("previous-" + str(index))
                path.rename(backup)
                backups.append((path, backup))
                incoming.rename(path)
        except BaseException:
            for path, backup in reversed(backups):
                if path.is_dir():
                    shutil.rmtree(path)
                elif path.exists():
                    path.unlink()
                backup.rename(path)
            raise


def execute(root, mode, ref=None):
    lock = read_lock(root)
    # Updates may change patches, but may not discard direct vendor edits.
    check_local(root, lock, check_patch_hashes=(mode == "verify"))
    with tempfile.TemporaryDirectory(prefix="verso-foliate-") as temp:
        workspace = Path(temp)
        stage, upstream = prepare(root, workspace, lock["upstream"]["repo"],
                                  ref or lock["upstream"]["commit"])
        candidate = manifest(root, stage, upstream)
        if mode == "verify" and candidate != lock:
            raise VendorError("Reconstructed upstream + patches differs from lock/vendor tree")
        validate(root, stage, workspace)
        if read_lock(root) != lock:
            raise VendorError("Lock changed during validation; retry the operation")
        if mode == "verify":
            check_local(root, lock)
        if mode == "update":
            # Detect editor changes made during validation.
            check_local(root, lock, check_patch_hashes=False)
            if candidate != manifest(root, stage, upstream):
                raise VendorError("Patches changed during validation; retry the update")
            install(root, stage, candidate)
        print("{} foliate-js {} ({} patches); reconstruction and tests passed".format(
            "Verified" if mode == "verify" else "Updated", upstream["commit"], len(candidate["patches"])))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("update", "verify"))
    parser.add_argument("ref", nargs="?", help="update only; defaults to the locked commit")
    args = parser.parse_args()
    if args.mode == "verify" and args.ref:
        parser.error("verify always reconstructs the locked commit")
    root = Path(__file__).resolve().parent.parent
    lock_directory = root / "target"
    lock_directory.mkdir(exist_ok=True)
    try:
        with (lock_directory / "foliate-js-update.lock").open("a") as guard:
            fcntl.flock(guard, fcntl.LOCK_EX | fcntl.LOCK_NB)
            execute(root, args.mode, args.ref)
    except BlockingIOError:
        print("error: another foliate-js update/verification is running", file=sys.stderr)
        return 1
    except (VendorError, OSError, ValueError, KeyError) as error:
        print("error: " + str(error), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
