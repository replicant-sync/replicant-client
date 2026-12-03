#!/usr/bin/env python3
"""Builds web/target/wasm32-wasip1-threads/release/libreplicant_client_web.a.

Needs `rustup target add wasm32-wasip1-threads`, LLVM_ROOT (clang) and WASI_SYSROOT (threads).
"""
import json
import os
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WEB = ROOT / "web"
TARGET = "wasm32-wasip1-threads"

# Stable rustc builds this target with atomics but hides the feature from crates; without the cfg
# tokio assumes there are no threads and sleeps while it holds its lock.
RUSTFLAGS = '--cfg tokio_unstable --cfg target_feature="atomics" -A explicit_builtin_cfgs_in_flags'
SQLITE_FLAGS = "-DSQLITE_OS_OTHER=1 -DSQLITE_TEMP_STORE=3 -DSQLITE_DEFAULT_MEMSTATUS=0"


def fill_vendor():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT))
    for patch in sorted((WEB / "patches").glob("*.patch")):
        name = patch.stem
        package = next(p for p in metadata["packages"] if p["name"] == name)
        destination = WEB / "vendor" / name
        shutil.rmtree(destination, ignore_errors=True)
        shutil.copytree(Path(package["manifest_path"]).parent, destination)
        subprocess.run(["git", "apply", f"--directory=web/vendor/{name}", str(patch)], cwd=ROOT, check=True)


def main():
    llvm = Path(os.environ["LLVM_ROOT"])
    sysroot = Path(os.environ["WASI_SYSROOT"]).as_posix()
    suffix = ".exe" if os.name == "nt" else ""
    fill_vendor()
    environment = dict(
        os.environ,
        RUSTFLAGS=RUSTFLAGS,
        CC_wasm32_wasip1_threads=str(llvm / "bin" / f"clang{suffix}"),
        AR_wasm32_wasip1_threads=str(llvm / "bin" / f"llvm-ar{suffix}"),
        CFLAGS_wasm32_wasip1_threads=f"--target={TARGET} --sysroot={sysroot} -pthread -matomics -mbulk-memory {SQLITE_FLAGS}",
        # libsqlite3-sys builds SQLite single-threaded for WASI; these flags come after its own.
        LIBSQLITE3_FLAGS="-USQLITE_THREADSAFE -DSQLITE_THREADSAFE=1",
    )
    subprocess.run(["cargo", "build", "--release", "--locked", "--target", TARGET], cwd=WEB, env=environment, check=True)
    print(WEB / "target" / TARGET / "release" / "libreplicant_client_web.a")


if __name__ == "__main__":
    main()
