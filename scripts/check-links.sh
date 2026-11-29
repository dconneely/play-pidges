#!/bin/sh
set -eu

# Runs the same lychee check as .github/workflows/link-check.yml, so a broken link can be
# reproduced locally rather than found on the next scheduled run. Invoke with sh/bash explicitly
# (works via Git Bash on Windows):
#   sh scripts/check-links.sh
#
# Requires `lychee` on PATH - CI installs its own pinned copy (see the workflow), but this script
# does not, since it also has to run on whatever platform you develop on:
#   Windows: scoop install lychee
#   macOS:   brew install lychee
#   other:   cargo install lychee
#   (or download a prebuilt binary: https://github.com/lycheeverse/lychee/releases)
#
# Any arguments are passed straight through to lychee, e.g. `sh scripts/check-links.sh -v`.

if ! command -v lychee >/dev/null 2>&1; then
  echo "error: lychee not found on PATH - install it: https://github.com/lycheeverse/lychee#installation" >&2
  exit 1
fi

cd "$(dirname "$0")/.."

# --accept replaces lychee's default accepted-status set, so the normal 2xx range is listed
# alongside 429: a host having a bad day should report rate limiting, not fail the scheduled run.
# --include-fragments checks the heading anchors behind links between documents.
exec lychee "$@" --no-progress --include-fragments --accept '200..=299,429' '**/*.md'
