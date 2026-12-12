#!/usr/bin/env bash
# Regression cases for docs-only.sh (D-068): on a scratch Git repository, each case makes a change
# and checks that the classifier says docs_only=true only when every changed file is docs. Every
# other case must yield false, or nothing with a non-zero exit: either way the full CI runs.
# Run by CI's `changes` and lint jobs and by just lint. Exit codes: 0 every case passed; 1 one failed.
set -uo pipefail

classifier="$(cd "$(dirname "$0")" && pwd)/docs-only.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
bad=0
repo="$tmp/repo"
git init -q -b main "$repo"
g() { git -C "$repo" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }
mkdir -p "$repo/docs" "$repo/src/docs" "$repo/crates/a"
echo base > "$repo/README.md"; echo '[]' > "$repo/docs/plan.md"; echo png > "$repo/docs/d.png"
echo 'fn main() {}' > "$repo/crates/a/lib.rs"; echo x > "$repo/src/docs/x.rs"
g add -A; g commit -qm base
root=$(g rev-parse HEAD)

# change <name> <shell commands run in the repo>: a branch from the base with one commit.
change() {
    g checkout -q -B "$1" "$root"
    (cd "$repo" && eval "$2")
    g add -A; g commit -qm "$1" --allow-empty
    g rev-parse HEAD
}
# expect <label> <expected: true|false|none> <event> <base> <head>
expect() {
    local out code
    out=$(cd "$repo" && "$classifier" "$3" "$4" "$5" 2> "$tmp/err"); code=$?
    local got
    case "$out" in
        docs_only=true) got=true ;;
        docs_only=false) got=false ;;
        "") got=none ;;
        *) got="other:$out" ;;
    esac
    # "none" must come with a non-zero exit; true/false with 0.
    local exit_ok=no
    if [ "$got" = none ]; then [ "$code" != 0 ] && exit_ok=yes; else [ "$code" = 0 ] && exit_ok=yes; fi
    if [ "$got" = "$2" ] && [ "$exit_ok" = yes ]; then
        echo "pass: $1 ($got)"
    else
        echo "FAIL: $1: expected $2, got $got (exit $code): $(tail -1 "$tmp/err")"; bad=1
    fi
}

h=$(change md-only 'echo more >> README.md; echo n > "notes with space.md"')
expect "pull request, .md files only (one with a space)" true pull_request "$root" "$h"
expect "push, .md files only" true push "$root" "$h"
h=$(change docs-tree 'echo png2 > docs/d.png; echo y > docs/new.txt')
expect "anything under docs/, the diagrams included" true pull_request "$root" "$h"
h=$(change md-and-rs 'echo more >> README.md; echo "// c" >> crates/a/lib.rs')
expect ".md plus .rs" false pull_request "$root" "$h"
h=$(change delete-rs 'git rm -q crates/a/lib.rs')
expect "a deleted .rs" false pull_request "$root" "$h"
h=$(change rename-rs 'git mv crates/a/lib.rs crates/a/lib.md')
expect "a .rs renamed to .md (its deletion is code)" false pull_request "$root" "$h"
h=$(change docs-rs 'echo x > docs.rs')
expect "docs.rs isn't under docs/" false pull_request "$root" "$h"
h=$(change nested-docs 'echo y >> src/docs/x.rs')
expect "src/docs/x.rs isn't under docs/" false pull_request "$root" "$h"
h=$(change upper-md 'echo x > NOTES.MD')
expect "README.MD-style upper case is code" false pull_request "$root" "$h"
h=$(change newline-name 'printf x > "$(printf "evil\n.md\nx")"; echo n > ok.md')
expect "a name with newlines that ends in a non-.md line is code" false pull_request "$root" "$h"
h=$(change newline-md 'printf x > "$(printf "a\nb.rs\nc.md")"')
expect "a name with newlines, ending .md, is one docs path" true pull_request "$root" "$h"
h=$(change empty '')
expect "an empty diff" false pull_request "$root" "$h"
md=$(change md-again 'echo again >> README.md')
expect "push with a zero before" false push 0000000000000000000000000000000000000000 "$md"
expect "push with an empty before" false push "" "$md"
other=$(change other 'echo o >> README.md; echo z > z.md')
expect "push after a force-push (before isn't an ancestor)" false push "$other" "$md"
expect "an unknown before" false push 1111111111111111111111111111111111111111 "$md"
expect "an unknown head" false pull_request "$root" 2222222222222222222222222222222222222222
expect "an unknown event" none merge_group "$root" "$md"
expect "an empty head" false pull_request "$root" ""
out=$(cd "$repo" && "$classifier" pull_request "$root" 2> /dev/null); code=$?
[ -z "$out" ] && [ "$code" = 2 ] && echo "pass: two arguments (none, exit 2)" \
    || { echo "FAIL: two arguments: '$out' exit $code"; bad=1; }
# A shallow clone without the base: undetermined, never docs.
git clone -q --depth 1 --no-local -b md-again "$repo" "$tmp/shallow" 2> /dev/null
out=$(cd "$tmp/shallow" && "$classifier" pull_request "$root" "$md" 2> /dev/null)
[ "$out" != docs_only=true ] && echo "pass: a shallow clone without the base (${out:-none})" \
    || { echo "FAIL: a shallow clone without the base said docs_only=true"; bad=1; }
# Outside a repository: an error, never docs.
out=$(cd "$tmp" && "$classifier" pull_request "$root" "$md" 2> /dev/null)
[ "$out" != docs_only=true ] && echo "pass: outside a repository (${out:-none})" \
    || { echo "FAIL: outside a repository said docs_only=true"; bad=1; }

[ "$bad" = 0 ] && echo "ok: every docs-only case passed"
exit "$bad"
