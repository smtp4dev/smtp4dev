#!/usr/bin/env python3
"""Download and extract a Wasmtime C API native library for a .NET RID.

The upstream Wasmtime NuGet package does not ship native libraries for
linux-musl-x64 or linux-arm, but the matching Wasmtime GitHub release does.
"""
import argparse
import os
import sys
import tarfile
import time
import urllib.request
from pathlib import Path

RID_TARGETS = {
    "linux-musl-x64": ("x86_64", "musl"),
    "linux-arm": ("armv7", "linux"),
}


def download(url: str, destination: Path, attempts: int = 5) -> None:
    destination.parent.mkdir(parents=True, exist_ok=True)
    temp_path = destination.with_name(destination.name + ".tmp")
    last_error = None
    for attempt in range(1, attempts + 1):
        try:
            request = urllib.request.Request(url, headers={"User-Agent": "smtp4dev-build"})
            with urllib.request.urlopen(request, timeout=120) as response, open(temp_path, "wb") as output:
                while True:
                    chunk = response.read(1024 * 1024)
                    if not chunk:
                        break
                    output.write(chunk)
            os.replace(temp_path, destination)
            return
        except Exception as ex:  # noqa: BLE001 - retry any network error
            last_error = ex
            try:
                temp_path.unlink()
            except FileNotFoundError:
                pass
            if attempt < attempts:
                print(f"Download attempt {attempt} failed for {url}: {ex}; retrying...", file=sys.stderr)
                time.sleep(2)
    raise RuntimeError(f"Failed to download {url}: {last_error}") from last_error


def extract_library(archive: Path, archive_base: str, output: Path) -> None:
    expected_member = f"{archive_base}/lib/libwasmtime.so"
    with tarfile.open(archive, mode="r:xz") as tar:
        try:
            member = tar.getmember(expected_member)
        except KeyError:
            member = None
            for candidate in tar.getmembers():
                if candidate.isfile() and candidate.name.endswith("/lib/libwasmtime.so"):
                    member = candidate
                    break
            if member is None:
                raise RuntimeError(f"{archive} does not contain lib/libwasmtime.so")
        source = tar.extractfile(member)
        if source is None:
            raise RuntimeError(f"Unable to read {member.name} from {archive}")
        output.parent.mkdir(parents=True, exist_ok=True)
        temp_output = output.with_name(output.name + ".tmp")
        with source, open(temp_output, "wb") as destination:
            while True:
                chunk = source.read(1024 * 1024)
                if not chunk:
                    break
                destination.write(chunk)
        os.replace(temp_output, output)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True, help="Wasmtime version (matching the Wasmtime NuGet package)")
    parser.add_argument("--rid", required=True, choices=sorted(RID_TARGETS), help=".NET runtime identifier")
    parser.add_argument("--output", required=True, help="Path to write the extracted native library")
    args = parser.parse_args()

    arch, os_name = RID_TARGETS[args.rid]
    archive_base = f"wasmtime-v{args.version}-{arch}-{os_name}-c-api"
    url = (
        f"https://github.com/bytecodealliance/wasmtime/releases/download/"
        f"v{args.version}/{archive_base}.tar.xz"
    )
    output = Path(args.output)
    archive = output.parent / f"{archive_base}.tar.xz"
    if not archive.exists() or archive.stat().st_size == 0:
        print(f"Downloading {url}")
        download(url, archive)
    extract_library(archive, archive_base, output)
    print(f"Extracted {args.rid} libwasmtime.so to {output}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
