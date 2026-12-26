#!/usr/bin/env python3
"""Starts a program in a terminal and tells whether it opens and stays open.

usage: tools/opens.py SECONDS TEXT PROGRAM [ARGUMENT]...

TEXT has to be on its screen within SECONDS. The program is then ended, and has to end by itself
when it is asked to.
"""

import fcntl
import os
import pty
import re
import select
import signal
import struct
import sys
import termios
import time


def main() -> None:
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    seconds, text, command = float(sys.argv[1]), sys.argv[2], sys.argv[3:]
    pid, terminal = pty.fork()
    if pid == 0:
        os.environ["TERM"] = "xterm-256color"
        os.execvp(command[0], command)
    fcntl.ioctl(terminal, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
    os.kill(pid, signal.SIGWINCH)

    seen = b""

    def read(until: float, done) -> bool:
        """Reads what it draws, until it is done, ends or the time is up. False if it ended."""
        nonlocal seen
        while time.monotonic() < until and not done():
            if select.select([terminal], [], [], 0.2)[0]:
                try:
                    part = os.read(terminal, 65536)
                except OSError:
                    part = b""
                if not part:
                    return False
                seen += part
        return True

    def words() -> str:
        plain = re.sub(rb"\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b[\[?0-9;>=]*[ -/]*[@-~]", b" ", seen)
        return " ".join(plain.decode(errors="replace").split())

    def fail(why: str) -> None:
        print(words()[-3000:])
        sys.exit(f"{' '.join(command)}: {why}")

    if not read(time.monotonic() + seconds, lambda: text in words()):
        fail("it ended instead of staying open")
    if text not in words():
        fail(f"no {text!r} after {seconds:g} seconds")
    # It has to stay, too.
    if not read(time.monotonic() + 5, lambda: False):
        fail("it ended after it had opened")
    os.kill(pid, signal.SIGTERM)
    read(time.monotonic() + 10, lambda: False)
    for _ in range(50):
        if os.waitpid(pid, os.WNOHANG)[0]:
            break
        time.sleep(0.1)
    else:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
        fail("it didn't end when it was asked to")
    if "panicked at" in words():
        fail("it panicked")
    print(f"{' '.join(command)}: open, with {text!r}")


main()
