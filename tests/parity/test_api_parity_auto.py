#!/usr/bin/env python3
"""Starts an isolated reference/Rust pair, seeds messages and runs test_api_parity.py."""
import os
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from parity_harness import (  # noqa: E402
    REF_CWD,
    REF_EXE,
    ROOT,
    RUST_CWD,
    RUST_EXE,
    clean_env,
    free_port,
    launch_server,
)


def launch_pair_server(exe, cwd, temp, label, extra_args):
    web = free_port()
    smtp = free_port()
    imap = free_port()
    pop3 = free_port()
    data = temp / f"data-{label}"
    data.mkdir(parents=True, exist_ok=True)
    if label == "rust":
        # Compare like with like: the reference checks grammar with Harper, while
        # Rust defaults to LanguageTool (covered by test_review_regressions.py).
        # A user settings file, unlike a CLI or environment override, is not
        # reported in /api/Server lockedSettings.
        (data / "appsettings.json").write_text('{"ServerOptions": {"GrammarChecker": "Harper"}}', encoding="utf-8")
    url = f"http://127.0.0.1:{web}"
    args = [
        str(exe), "--baseappdatapath", str(data), f"--urls={url}",
        f"--smtpport={smtp}", f"--imapport={imap}", f"--pop3port={pop3}",
        "--allowremoteconnections-",  # Pinned: the 3.x and Rust defaults differ (#2161).
    ] + list(extra_args)
    handle = launch_server(
        exe, cwd, temp, label, args,
        env=clean_env(temp / f"appdata-{label}"),
        base=url, port=web, ready_path="/api/Version", ready_timeout=240,
    )
    return handle, smtp


def main():
    if not REF_EXE.is_file():
        raise FileNotFoundError(f"reference binary not found: {REF_EXE}")
    if not RUST_EXE.is_file():
        raise FileNotFoundError(f"Rust binary not found: {RUST_EXE}")
    temp = Path(tempfile.mkdtemp(prefix="smtp4dev-api-parity-"))
    ref = rust = None
    try:
        ref, ref_smtp = launch_pair_server(REF_EXE, REF_CWD, temp, "ref", [])
        rust, rust_smtp = launch_pair_server(RUST_EXE, RUST_CWD, temp, "rust", [])
        seed = subprocess.run(
            [sys.executable, str(ROOT / "tests" / "parity" / "seed_messages.py"), str(ref_smtp), str(rust_smtp)],
            cwd=str(ROOT), check=False,
        )
        if seed.returncode != 0:
            return seed.returncode
        env = clean_env(temp / "appdata-runner")
        env["REF_URL"] = ref.base
        env["RUST_URL"] = rust.base
        env["PARITY_WAIT"] = os.environ.get("PARITY_WAIT", "240")
        result = subprocess.run(
            [sys.executable, str(ROOT / "tests" / "parity" / "test_api_parity.py")],
            cwd=str(ROOT), env=env, check=False,
        )
        return result.returncode
    finally:
        if rust is not None:
            rust.stop()
        if ref is not None:
            ref.stop()


if __name__ == "__main__":
    raise SystemExit(main())
