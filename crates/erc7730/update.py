#!/usr/bin/env python3
"""Verify a local ERC-7730 registry checkout and publish its generated artifacts."""

import argparse
import ctypes
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

CRATE = Path(__file__).resolve().parent
ROOT = CRATE.parents[1]
LIVE = CRATE / "generated"
CACHE = ROOT / "target/erc7730-update"
REPORTS = ("coverage.tsv", "typed-coverage.tsv")
OUTPUTS = ("decoders.rs", "registry.msgpack", "typed.msgpack", *REPORTS)


def stage_workspace(stage):
    # Preserve workspace dependency resolution and the lockfile. Only erc7730
    # changes, and its generated directory must come entirely from the candidate.
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copy(ROOT / name, stage)
    for member in tomllib.loads((stage / "Cargo.toml").read_text())["workspace"]["members"]:
        path = stage / member
        path.parent.mkdir(parents=True, exist_ok=True)
        if ROOT / member == CRATE:
            shutil.copytree(CRATE, path, ignore=shutil.ignore_patterns("generated"))
        else:
            path.symlink_to(ROOT / member)


def run(workspace, example, registry, output):
    subprocess.run(
        ["cargo", "run", "--locked", "--offline", "--target-dir", CACHE,
         "-p", "erc7730", "--example", example, "--", registry, output],
        cwd=workspace, check=True,
    )


def fixture_digest(rows, expected="fixtures-sha256"):
    header, digest = rows.readline().rstrip().split("\t")
    if header != f"# {expected}" or len(bytes.fromhex(digest)) != 32:
        raise SystemExit(f"Missing {expected} in {rows.name}")
    return digest


def candidate(stage, registry):
    stage_workspace(stage)
    directory = stage / CRATE.relative_to(ROOT) / "generated"
    # The compiler already compares two independent compilations. Build the
    # runner *after* generating all includes, never against the live set.
    run(ROOT, "compile", registry, directory)
    report = directory / "coverage.tsv"
    run(stage, "conformance", registry, report)
    run(stage, "conformance", registry, stage / "coverage.tsv")
    for name in REPORTS:
        if (stage / name).read_bytes() != (directory / name).read_bytes():
            raise SystemExit(f"Nondeterministic coverage report {name}")

    record_digests(directory)
    return directory


def record_digests(directory):
    with (directory / "coverage.tsv").open(encoding="utf-8") as rows:
        fixtures = fixture_digest(rows)
    with (directory / "typed-coverage.tsv").open(encoding="utf-8") as rows:
        typed = fixture_digest(rows)
        local = fixture_digest(rows, "local-fixtures-sha256")
    with (directory / "SOURCES.md").open("a", encoding="utf-8") as sources:
        sources.write(f"\nCalldata fixture inputs SHA-256 `{fixtures}`\n")
        sources.write(f"\nEIP-712 fixture inputs SHA-256 `{typed}`\n")
        sources.write(f"\nLocal order vectors SHA-256 `{local}`\n\nOutput SHA-256\n\n```\n")
        for name in OUTPUTS:
            digest = hashlib.sha256((directory / name).read_bytes()).hexdigest()
            sources.write(f"{digest}  {name}\n")
        sources.write("```\n")


def snapshot(directory):
    files = {}
    for path in directory.iterdir():
        if path.is_symlink() or path.name not in (*OUTPUTS, "SOURCES.md"):
            raise SystemExit(f"Unexpected artifact {path}")
        files[path.name] = path.read_bytes()
    return files


def publish(directory):
    # Linux renameat2(RENAME_EXCHANGE) swaps non-empty directories in one
    # operation. On failure the previous generation is still in place.
    libc = ctypes.CDLL(None, use_errno=True)
    at_fdcwd, rename_exchange = -100, 2
    if libc.renameat2(at_fdcwd, os.fsencode(directory), at_fdcwd, os.fsencode(LIVE),
                      rename_exchange) != 0:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("registry", type=Path)
    parser.add_argument("--check", action="store_true", help="compare without publishing")
    args = parser.parse_args()
    original = snapshot(LIVE)
    CACHE.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=CACHE) as temporary:
        directory = candidate(Path(temporary), args.registry.resolve(strict=True))
        if original != snapshot(LIVE):
            raise SystemExit("Live artifacts changed during verification")
        if original == snapshot(directory):
            print("Verified byte-identical ERC-7730 artifacts")
        elif args.check:
            raise SystemExit("Generated ERC-7730 artifacts differ")
        else:
            publish(directory)
            print("Published verified ERC-7730 artifacts")


if __name__ == "__main__":
    main()
