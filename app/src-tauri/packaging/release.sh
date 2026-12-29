#!/usr/bin/env bash
# Creates a DRAFT release from the files in a folder. A human publishes it.
# Usage: RELEASE_TAG=v1.2.3 GITHUB_REPOSITORY=owner/repo [DRY_RUN=1] release.sh <folder>
set -euo pipefail

folder=$1
[[ "$RELEASE_TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Unexpected tag form." >&2; exit 1; }
(cd "$folder" && sha256sum --check --strict SHA256SUMS)

command=(gh release create "$RELEASE_TAG"
  --repo "$GITHUB_REPOSITORY"
  --draft
  --verify-tag
  --title "Evren Ajan (gayriresmi) $RELEASE_TAG"
  --notes-file "$(dirname "$0")/release-notes.md")
for file in "$folder"/*; do
  command+=("$file")
done

if [[ "${DRY_RUN:-}" == 1 ]]; then
  printf 'dry run, not executed: '
  printf '%q ' "${command[@]}"
  printf '\n'
else
  "${command[@]}"
fi
