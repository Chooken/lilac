"""Runs the tests, and ends one that hangs, so that the CI run says which it was.

Without this the whole job is stopped at its limit, and nobody learns anything from it.
What cargo prints goes on to the output and into the log. A test that is still running after
`--limit` minutes is named there as failed, and the programs below cargo are ended.
Cargo then goes on with the next file.

Usage: python scripts/ci/run_tests.py [--limit=<minutes>] <log> <command>...
"""

import os
import re
import signal
import subprocess
import sys
import threading
import time

# Longer than any test takes on the slowest of CI's computers.
LIMIT_MINUTES = 40.0

SLOW = re.compile(r"test (?P<name>\S.*?) has been running for over 60 seconds")
# On Windows the `cargo` that is started is rustup's, which starts the real one.
CARGO = re.compile(r'^"?(\S*[\\/])?cargo(\.exe)?"?(\s|$)')
DONE = re.compile(r"^test (?P<name>\S.*?) \.\.\. (ok|FAILED|ignored)")


def processes():
    """Every process there is: its number, its parent's and its command."""
    if os.name == "nt":
        script = (
            "Get-CimInstance Win32_Process | ForEach-Object "
            '{ "$($_.ProcessId) $($_.ParentProcessId) $($_.CommandLine)" }'
        )
        command = ["powershell", "-NoProfile", "-Command", script]
    else:
        command = ["ps", "-A", "-o", "pid=,ppid=,args="]

    text = subprocess.run(command, capture_output=True, text=True, errors="replace").stdout
    rows = (line.split(None, 2) for line in text.splitlines())
    return [
        (int(row[0]), int(row[1]), row[2] if len(row) > 2 else "")
        for row in rows
        if len(row) > 1 and row[0].isdigit() and row[1].isdigit()
    ]


def below(parent):
    """The processes that `parent` started, and those that they did."""
    everyone = processes()
    found = []
    waiting = [parent]
    while waiting:
        number = waiting.pop()
        children = [row for row in everyone if row[1] == number and row not in found]
        found += children
        waiting += [row[0] for row in children]
    return found


def end(number):
    try:
        os.kill(number, signal.SIGTERM if os.name == "nt" else signal.SIGKILL)
    except OSError:
        # It ended by itself.
        pass


class Watch:
    """Which tests are taking long, by what cargo printed."""

    def __init__(self, log, limit):
        self.log = log
        self.limit = limit
        self.slow = {}
        self.lock = threading.Lock()

    def say(self, text):
        sys.stdout.write(text)
        sys.stdout.flush()
        self.log.write(text)
        self.log.flush()

    def take(self, line):
        with self.lock:
            self.say(line)
            # One file's tests are over when the next file's begin.
            if line.lstrip().startswith(("Running ", "Doc-tests ")):
                self.slow.clear()
            if match := SLOW.search(line):
                self.slow.setdefault(match["name"], time.monotonic() - 60)
            elif match := DONE.match(line):
                self.slow.pop(match["name"], None)

    def end_hung(self, cargo):
        with self.lock:
            now = time.monotonic()
            hung = [name for name, since in self.slow.items() if now - since > self.limit]
            if not hung:
                return

            programs = [row for row in below(cargo) if not CARGO.match(row[2])]
            listed = "\n".join(f"    {command[:300]}" for _, _, command in programs)
            self.say("\n")
            for name in hung:
                self.say(
                    f"test {name} ... FAILED\n\n---- {name} stdout ----\n"
                    f"It was still running after {self.limit / 60:g} minutes, so it was ended.\n"
                    f"These programs were running:\n{listed}\n\nfailures:\n    {name}\n\n"
                )
            self.slow.clear()

        for number, _, _ in programs:
            end(number)


def main():
    arguments = sys.argv[1:]
    limit = LIMIT_MINUTES
    if arguments[0].startswith("--limit="):
        limit = float(arguments.pop(0).removeprefix("--limit="))

    # Windows' own encoding can't write everything a test prints.
    sys.stdout.reconfigure(encoding="utf-8")

    with open(arguments[0], "w", encoding="utf-8") as log:
        cargo = subprocess.Popen(
            arguments[1:],
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            encoding="utf-8",
            errors="replace",
        )
        watch = Watch(log, limit * 60)

        def look():
            while cargo.poll() is None:
                time.sleep(1)
                watch.end_hung(cargo.pid)

        threading.Thread(target=look, daemon=True).start()
        for line in cargo.stdout:
            watch.take(line)

    sys.exit(cargo.wait())


if __name__ == "__main__":
    main()
