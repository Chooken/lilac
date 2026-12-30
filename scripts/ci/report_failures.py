"""Puts a test run's failures on the CI run's page, as annotations.

A job's log can be read only by someone signed in with access to the
repository, but its annotations are public. So this writes one with the names
of every test that failed, then one per test with the end of what it printed.

Usage: python scripts/ci/report_failures.py <cargo test's output>
"""

import re
import sys

# GitHub keeps ten error annotations a step, and cuts long messages off.
MOST_DETAILS = 9
MOST_CHARACTERS = 3500

FAILED_TEST = re.compile(r"^test (?P<name>.+?) \.\.\. FAILED$", re.MULTILINE)
COLOR = re.compile(r"\x1b\[[0-9;]*m")


def escape(text):
    """`text` on one line, as GitHub's commands want it."""
    return text.replace("%", "%25").replace("\r", "").replace("\n", "%0A")


def annotate(title, message):
    """Writes one error annotation."""
    title = escape(title).replace(":", "%3A").replace(",", "%2C")
    print(f"::error title={title}::{escape(message)}")


def output_of(name, log):
    """What the test `name` printed, up to the next test's part of the log.

    What `lilac test` prints has a `failures:` and `----` lines of its own. Only cargo's
    `failures:` is followed by names.
    """
    part = re.search(
        rf"^---- {re.escape(name)} stdout ----$\n"
        r"(?P<text>.*?)(?=^---- \S+ stdout ----$|^failures:\n    \S|^successes:$|\Z)",
        log,
        re.MULTILINE | re.DOTALL,
    )
    return part["text"].strip() if part else "(it printed nothing)"


def main():
    # Windows' own encoding can't write everything a test prints.
    sys.stdout.reconfigure(encoding="utf-8")

    with open(sys.argv[1], encoding="utf-8", errors="replace") as file:
        log = COLOR.sub("", file.read())

    failed = sorted(set(FAILED_TEST.findall(log)))

    if not failed:
        annotate("No test failed by name", log[-MOST_CHARACTERS:])
        return

    annotate(f"Tests that failed: {len(failed)}", "\n".join(failed)[:MOST_CHARACTERS])

    for name in failed[:MOST_DETAILS]:
        annotate(name, output_of(name, log)[-MOST_CHARACTERS:])


if __name__ == "__main__":
    main()
