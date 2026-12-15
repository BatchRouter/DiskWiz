"""Verify an interactive DiskWiz session and terminal restoration on Unix."""

import errno
import fcntl
import os
import pty
import select
import struct
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path


def resize(fd, columns, rows):
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))


def expect(fd, text, timeout=12):
    data = b""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if not select.select([fd], [], [], max(0, deadline - time.monotonic()))[0]:
            break
        try:
            data += os.read(fd, 65536)
        except OSError as error:
            if error.errno != errno.EIO:
                raise
            break
        if text in data:
            return
    raise AssertionError(f"Missing PTY output {text!r}: {data[-2000:]!r}")


def smoke(binary, *args, env, terminate=False):
    master, slave = pty.openpty()
    try:
        resize(slave, 100, 26)
        original = termios.tcgetattr(slave)
        with subprocess.Popen(
            [binary, *args], stdin=slave, stdout=slave, stderr=slave, env=env, start_new_session=True,
        ) as process:
            try:
                expect(master, b"Partition layout")
                assert termios.tcgetattr(slave) != original, "The editor did not enter raw mode"
                os.write(master, b"?")
                expect(master, b"Keyboard help")
                os.write(master, b"\x1b")
                resize(slave, 26, 10)
                expect(master, b"Resize to at least")
                resize(slave, 78, 20)
                expect(master, b"Partition layout")
                if terminate:
                    process.terminate()
                else:
                    os.write(master, b"\x03")
                expect(master, b"\x1b[?1049l")
                assert process.wait(timeout=12) == 0
                assert termios.tcgetattr(slave) == original, "Raw mode leaked after exit"
            finally:
                if process.poll() is None:
                    process.kill()
    finally:
        os.close(slave)
        os.close(master)


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory(prefix="diskwiz-pty-") as temp:
        env = os.environ | {"TERM": "xterm-256color", "XDG_CONFIG_HOME": temp}
        if sys.platform == "linux":
            fixture = Path(__file__).resolve().parents[1] / "tests" / "fixtures" / "linux-lsblk.json"
            command = Path(temp) / "lsblk"
            command.write_text('#!/bin/sh\nexec cat "$DISKWIZ_INVENTORY_FIXTURE"\n', encoding="utf-8")
            command.chmod(0o755)
            env.update({
                "PATH": f"{temp}{os.pathsep}{os.environ['PATH']}",
                "DISKWIZ_INVENTORY_FIXTURE": str(fixture),
            })
        smoke(binary, env=env)
        smoke(binary, "tui", env=env, terminate=True)
