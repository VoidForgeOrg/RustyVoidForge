#!/usr/bin/env bash
# The build identity follows its inputs without a clean (P7.1, decision log D-076; R2's pre-build
# §2 and the lead's worktree check). Builds voidforge-web and reads its `--version`:
#   1. VOIDFORGE_BUILD=sentinel-a.1, VOIDFORGE_GIT_SHA=40 a's     -> "sentinel-a.1 at aaaaaaa"
#   2. sentinel-b.2 and 40 b's, no clean                          -> "sentinel-b.2 at bbbbbbb"
#   3. both unset, git unable to find a repository (GIT_DIR)      -> "local at unknown", never b's
#   3b. git able again, no clean                                   -> the checkout's HEAD, never
#      a cached "unknown" (the build script must rerun once git can answer)
#   3c. the replay tool, which also prints the engine build (voidforge-store's script), with a
#      valid commit and then a malformed one (uppercase; QA's N1): both scripts agree, the
#      engine build keeps <first 12>, and a malformed commit is "unknown" in both, never two answers
#   4. in a fresh git worktree (.git is a file there) on a branch of its own, both unset: the
#      worktree's HEAD; then an empty commit on that branch, no clean -> the new commit
# The sentinels are distinct from each other and from any real build, so two matching fallbacks
# can't pass. The worktree and its branch are removed on every path.
# Exit codes: 0 every case passed; 1 a case failed.
set -euo pipefail
root=$(git rev-parse --show-toplevel)
cd "$root"
target="${CARGO_TARGET_DIR:-$root/target}"
# The worktree builds into a target of its own: cargo names a workspace crate's artifacts the same
# whatever its checkout's path, so two checkouts sharing one target overwrite each other's crates
# with files newer than either's sources, and a later build takes them as fresh. Kept between runs.
wt_target="$target/build-identity-worktree"
work=$(mktemp -d)
branch="build-identity-test-$$"
cleanup() {
    git worktree remove --force "$work/wt" > /dev/null 2>&1 || true
    git branch -D "$branch" > /dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT
failed=0

version() { # <dir> <target> [env...]: build the web in <dir> into <target>, print its --version
    local dir=$1 into=$2
    shift 2
    (cd "$dir" && env -u VOIDFORGE_BUILD -u VOIDFORGE_GIT_SHA "$@" SQLX_OFFLINE=true \
        CARGO_TARGET_DIR="$into" cargo build --quiet --locked -p "${bin:-voidforge-web}" >&2)
    "$into/debug/${bin:-voidforge-web}" --version
}

expect() { # <what> <got> <want>
    if [ "$2" = "$3" ]; then
        echo "ok: $1: $2"
    else
        echo "FAIL: $1: got '$2', want '$3'"
        failed=1
    fi
}

a=$(printf 'a%.0s' {1..40})
b=$(printf 'b%.0s' {1..40})
expect "sentinel a" "$(version "$root" "$target" VOIDFORGE_BUILD=sentinel-a.1 VOIDFORGE_GIT_SHA="$a")" \
    "voidforge-web sentinel-a.1 at aaaaaaa"
expect "sentinel b, no clean" "$(version "$root" "$target" VOIDFORGE_BUILD=sentinel-b.2 VOIDFORGE_GIT_SHA="$b")" \
    "voidforge-web sentinel-b.2 at bbbbbbb"
expect "no git, no variables" "$(version "$root" "$target" GIT_DIR=/nonexistent GIT_CEILING_DIRECTORIES=/)" \
    "voidforge-web local at unknown"
engine=$(sed -n 's/^version = "\(.*\)"$/\1/p' crates/voidforge-store/Cargo.toml | head -1)
[ -n "$engine" ] || engine=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
c=0123456789abcdef0123456789abcdef01234567
expect "replay, a valid commit: one commit, the engine's 12" \
    "$(bin=voidforge-replay version "$root" "$target" VOIDFORGE_BUILD=sentinel-c.3 VOIDFORGE_GIT_SHA="$c")" \
    "voidforge-replay sentinel-c.3 at 0123456 (engine $engine+0123456789ab)"
expect "replay, a malformed (uppercase) commit: unknown in both" \
    "$(bin=voidforge-replay version "$root" "$target" VOIDFORGE_BUILD=sentinel-d.4 VOIDFORGE_GIT_SHA="${c^^}")" \
    "voidforge-replay sentinel-d.4 at unknown (engine $engine+unknown)"
expect "git back, no clean" "$(version "$root" "$target")" "voidforge-web local at $(git rev-parse --short=7 HEAD)"

git worktree add --quiet -b "$branch" "$work/wt" HEAD
expect "the worktree's .git is a file" "$(test -f "$work/wt/.git" && echo file || echo not-a-file)" file
head=$(git -C "$work/wt" rev-parse HEAD)
expect "in the worktree, its HEAD" "$(version "$work/wt" "$wt_target")" "voidforge-web local at ${head:0:7}"
git -C "$work/wt" -c user.name=build-identity-test -c user.email=test@voidforge.test \
    commit --quiet --allow-empty -m "build identity test: an empty commit"
next=$(git -C "$work/wt" rev-parse HEAD)
expect "the commit moved" "$([ "$next" != "$head" ] && echo moved || echo same)" moved
expect "in the worktree, after a commit, no clean" "$(version "$work/wt" "$wt_target")" "voidforge-web local at ${next:0:7}"

exit $failed
