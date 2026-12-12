#!/usr/bin/env bash
# The docs-only classifier (decision log D-068): CI's `changes` job runs it last, and the other jobs
# skip only when it prints `docs_only=true`. FAIL-CLOSED: it prints that line only at the end of its
# success path, when every changed file is docs. When the diff can't be determined, it prints
# `docs_only=false` with the reason on stderr. On any error it prints nothing and exits non-zero.
# In every one of those cases the full CI runs.
#
# A file is docs when its path ends in `.md` (case-sensitive; README.MD is code) or starts with
# `docs/` (the diagrams included). `docs.rs` and `src/docs/x.rs` are code. A rename counts as its
# deletion plus its addition (`--no-renames`), so renaming or deleting code is code. Paths are read
# NUL-separated (`-z`), so spaces and newlines in names can't split or hide one. An empty diff is code.
#
# Usage: docs-only.sh pull_request <base sha> <head sha>   (the diff from their merge base to head)
#        docs-only.sh push <before sha> <after sha>        (before..after; a zero or missing before,
#                                                           or a force-push, is undetermined)
# Run from the repository, with history for both SHAs (the job checks out with fetch-depth: 0).
# stdout carries only the one output line; reasons and the changed files go to stderr.
# Exit codes: 0 classified (true or false); 2 an error or bad arguments (nothing printed).
set -euo pipefail

fail() { echo "error: docs-only: $*" >&2; exit 2; }
undetermined() { echo "docs-only: $*; the full CI runs" >&2; echo "docs_only=false"; exit 0; }

[ "$#" -eq 3 ] || fail "usage: docs-only.sh pull_request|push <base> <head>"
event=$1 base=$2 head=$3
sha='^[0-9a-f]{40}$'
[[ "$head" =~ $sha ]] || undetermined "no head commit (got '$head')"
git cat-file -e "$head^{commit}" 2> /dev/null || undetermined "head $head isn't in this clone"

case "$event" in
    pull_request)
        [[ "$base" =~ $sha ]] || undetermined "no base commit (got '$base')"
        git cat-file -e "$base^{commit}" 2> /dev/null || undetermined "base $base isn't in this clone"
        from=$(git merge-base "$base" "$head") || undetermined "no merge base of $base and $head"
        ;;
    push)
        [[ "$base" =~ $sha ]] || undetermined "no before commit (got '$base')"
        [[ "$base" =~ ^0+$ ]] && undetermined "before is all zeros (a new branch or the first push)"
        git cat-file -e "$base^{commit}" 2> /dev/null || undetermined "before $base isn't in this clone"
        git merge-base --is-ancestor "$base" "$head" || undetermined "before $base isn't an ancestor of $head (a force-push)"
        from=$base
        ;;
    *) fail "unknown event '$event'" ;;
esac

list=$(mktemp)
trap 'rm -f "$list"' EXIT
git diff --name-only -z --no-renames "$from" "$head" -- > "$list" || fail "git diff $from $head failed"

files=0 code=0
while IFS= read -r -d '' path; do
    files=$((files + 1))
    case "$path" in
        *.md | docs/*) echo "docs: $path" >&2 ;;
        *) code=$((code + 1)); echo "code: $path" >&2 ;;
    esac
done < "$list"

[ "$files" -gt 0 ] || undetermined "the diff $from..$head is empty"
if [ "$code" -gt 0 ]; then
    echo "docs-only: $code of $files changed files aren't docs; the full CI runs" >&2
    echo "docs_only=false"
    exit 0
fi
echo "docs-only: all $files changed files are docs; the build and test jobs skip" >&2
echo "docs_only=true"
