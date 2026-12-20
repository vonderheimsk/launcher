"""Validate contributor commits without executing message text."""

import re
import subprocess
import sys


def git(*args):
    return subprocess.check_output(["git", *args], encoding="utf-8", errors="replace")


def main(base, head):
    failed = False
    for sha in git("rev-list", f"{base}..{head}").splitlines():
        message = git("show", "-s", "--format=%B", sha).rstrip("\n")
        if not re.fullmatch(r"[a-z][a-z0-9-]*(?:\([^()\n]+\))?!?: \S(?:.*\S)?", message):
            print(f"::error::{sha[:12]} expected one line, e.g. feat(core): add profile validation")
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
