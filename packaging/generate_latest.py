#!/usr/bin/env python3
import hashlib
import json
import os
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path


def version_from_cargo() -> str:
    result = subprocess.run(
        ["bash", "packaging/version.sh"], capture_output=True, text=True
    )
    version = result.stdout.strip()
    if result.returncode != 0 or not version:
        raise SystemExit("Could not read version from Cargo.toml")
    return version


def release_notes() -> str:
    previous = subprocess.run(
        ["git", "describe", "--tags", "--abbrev=0", "--match", "v*", "HEAD^"],
        capture_output=True,
        text=True,
    )
    if previous.returncode == 0 and previous.stdout.strip():
        rev_range = f"{previous.stdout.strip()}..HEAD"
    else:
        rev_range = "HEAD"
    log = subprocess.run(
        ["git", "log", "--no-merges", "--pretty=format:- %s", rev_range],
        capture_output=True,
        text=True,
    )
    if log.returncode != 0:
        return ""
    lines = [line for line in log.stdout.splitlines() if line.strip()]
    if not lines:
        return ""
    notes = "\n".join(lines[:60])
    return notes[:4000]


def artifact_for(artifacts_dir: Path, pattern: str):
    matches = sorted(artifacts_dir.glob(pattern))
    return matches[0] if matches else None


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main() -> None:
    repo = os.environ.get("GITHUB_REPOSITORY")
    tag = os.environ.get("GITHUB_REF_NAME")
    if not repo or not tag:
        raise SystemExit("GITHUB_REPOSITORY and GITHUB_REF_NAME are required")
    artifacts_dir = Path(os.environ.get("ARTIFACTS_DIR", "artifacts"))
    version = version_from_cargo()

    platform_suffixes = {
        "linux-x86_64": "_amd64.tar.gz",
        "linux-aarch64": "_aarch64.tar.gz",
        "windows-x86_64": "_x64-setup.exe",
        "windows-aarch64": "_arm64-setup.exe",
        "darwin-aarch64": "_aarch64.app.tar.gz",
    }

    platforms = {}
    artifacts = []
    for platform, suffix in platform_suffixes.items():
        pattern = f"{platform}/*{suffix}"
        artifact = artifact_for(artifacts_dir, pattern)
        if artifact is None:
            print(f"warning: no artifact for {platform} ({pattern})", file=sys.stderr)
            continue
        url = f"https://github.com/{repo}/releases/download/{tag}/{artifact.name}"
        platforms[platform] = {"sha256": sha256_file(artifact), "url": url}
        artifacts.append(artifact)
        print(f"{platform}: {artifact.name}")

    if not platforms:
        raise SystemExit("No release artifacts were found")

    latest = {
        "version": version,
        "pub_date": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "notes": release_notes(),
        "platforms": platforms,
    }
    Path("latest.json").write_text(json.dumps(latest, indent=2) + "\n")

    sums = []
    for artifact in sorted(artifacts):
        sums.append(f"{sha256_file(artifact)}  {artifact.name}")
    sums.append(f"{hashlib.sha256(Path('latest.json').read_bytes()).hexdigest()}  latest.json")
    Path("SHA256SUMS").write_text("\n".join(sorted(sums)) + "\n")
    print(json.dumps(latest, indent=2))


if __name__ == "__main__":
    main()
