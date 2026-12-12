#!/usr/bin/env bash
# The build's identity for CI (Technical Plan iteration 2, Decision 9; decision log D-076), as
# NAME=value lines for $GITHUB_ENV:
#   VOIDFORGE_GIT_SHA  the full commit actually checked out (on a pull request, the merge commit CI
#                      builds; never the event's SHA, which can name another commit)
#   VOIDFORGE_BUILD    <branch>.<run number>: the PR's head branch, else the pushed ref's name, with
#                      anything outside [A-Za-z0-9._-] turned into '-', cut to 50 characters
# Outside CI (no GITHUB_RUN_NUMBER) the build is `local`. It never fails for a missing variable.
set -euo pipefail
sha=$(git rev-parse HEAD 2>/dev/null || true)
if [[ ! $sha =~ ^[0-9a-f]{40}$ ]]; then
    echo "build-identity: no commit checked out; the binaries will say unknown" >&2
    sha=
fi
if [ -n "${GITHUB_RUN_NUMBER-}" ]; then
    branch="${GITHUB_HEAD_REF:-${GITHUB_REF_NAME:-unknown}}"
    branch=$(printf %s "$branch" | tr -c 'A-Za-z0-9._-' '-' | cut -c1-50)
    build="$branch.$GITHUB_RUN_NUMBER"
else
    build=local
fi
echo "VOIDFORGE_GIT_SHA=$sha"
echo "VOIDFORGE_BUILD=$build"
