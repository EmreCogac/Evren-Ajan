#!/usr/bin/env bash
# Fails unless the commit is part of main. Needs a checkout with full history.
# Usage: check-tag-on-main.sh <commit>
set -euo pipefail

if ! git merge-base --is-ancestor "$1" origin/main; then
  echo "Commit $1 is not on main; no release is made from it." >&2
  exit 1
fi
echo "Commit $1 is on main."
