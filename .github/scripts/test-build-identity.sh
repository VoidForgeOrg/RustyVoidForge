#!/usr/bin/env bash
# The build identity follows its inputs without a clean (P7.1, decision log D-076; R2's pre-build
# §2 and the lead's worktree check). Builds voidforge-web and reads its `--version`:
#   1. VOIDFORGE_BUILD=sentinel-a.1, VOIDFORGE_GIT_SHA=40 a's     -> "sentinel-a.1 at aaaaaaa"
#   2. sentinel-b.2 and 40 b's, no clean                          -> "sentinel-b.2 at bbbbbbb"
#   3. both unset, git unable to find a repository (GIT_DIR)      -> "local at unknown", never b's
#   3b. git able again, no clean                                   -> the checkout's HEAD, never
#      a cached "unknown" (the build script must rerun once git can answer)
#   3c. the engine build (voidforge-store's build script, compiled alone and run): a table of
#      VOIDFORGE_GIT_SHA inputs, each with what the base (2f10d33) gave and what it gives now. It
#      accepts what the base accepted (ASCII alphanumeric, at most 40) and keeps the first 12, so
#      an input of up to 12 (the 12 the old CI and `just images` passed) gives the base's value
#      and a full commit gives the base's value for that commit's 12 (lead's ruling 2).
#      BASE_REV=<rev> also compiles that revision's script and checks the "base" column against it.
#      Then the replay tool's --version, which prints both, for a full commit.
#   4. in a fresh git worktree (.git is a file there) on a branch of its own, both unset: the
#      worktree's HEAD; then an empty commit on that branch, no clean -> the new commit
# The sentinels are distinct from each other and from any real build, so two matching fallbacks
# can't pass. The worktree's branch gets a random name; the script refuses to run if a branch
# by that name exists, and its cleanup deletes the worktree and the branch only once `worktree add
# -b` has created them (R2's MEDIUM), so it never touches a branch it didn't make.
# `--self-test` runs that cleanup's regression cases in a disposable repository, with no build.
# Exit codes: 0 every case passed; 1 a case failed.
set -euo pipefail

if [ "${1:-}" = --self-test ]; then
    script=$(realpath "$0")
    scratch=$(mktemp -d)
    trap 'rm -rf "$scratch"' EXIT
    git init --quiet "$scratch/repo"
    g() { git -C "$scratch/repo" -c user.name=t -c user.email=t@voidforge.test "$@"; }
    g commit --quiet --allow-empty -m base
    g commit --quiet --allow-empty -m "a branch someone else owns"
    g branch theirs
    g reset --quiet --hard HEAD~1
    theirs=$(g rev-parse theirs)
    bad=0
    check() { # <what> <ok?>
        if [ "$2" = yes ]; then echo "ok: $1"; else echo "FAIL: $1"; bad=1; fi
    }
    # 1. The chosen name is a branch that exists: refused, and the branch survives.
    code=0
    (cd "$scratch/repo" && BUILD_IDENTITY_BRANCH=theirs "$script" > "$scratch/out1" 2>&1) || code=$?
    check "a pre-existing branch with the chosen name: the run fails" "$([ "$code" != 0 ] && echo yes || echo no)"
    check "it says why" "$(grep -q "already exists" "$scratch/out1" && echo yes || echo no)"
    check "and the branch survives at its commit" \
        "$([ "$(g rev-parse --verify --quiet theirs || true)" = "$theirs" ] && echo yes || echo no)"
    # 2. A fresh name, then an early failure (no workspace to build here): nothing is deleted.
    before=$(g for-each-ref --format='%(refname) %(objectname)' refs/heads)
    code=0
    (cd "$scratch/repo" && "$script" > "$scratch/out2" 2>&1) || code=$?
    check "an early failure: the run fails" "$([ "$code" != 0 ] && echo yes || echo no)"
    check "and every branch is as it was" \
        "$([ "$(g for-each-ref --format='%(refname) %(objectname)' refs/heads)" = "$before" ] && echo yes || echo no)"
    check "and no worktree is left" "$([ "$(g worktree list | wc -l)" = 1 ] && echo yes || echo no)"
    [ "$bad" = 0 ] && echo "ok: every cleanup case passed" || { cat "$scratch/out1" "$scratch/out2" >&2; exit 1; }
    exit 0
fi
root=$(git rev-parse --show-toplevel)
cd "$root"
target="${CARGO_TARGET_DIR:-$root/target}"
# The worktree builds into a target of its own: cargo names a workspace crate's artifacts the same
# whatever its checkout's path, so two checkouts sharing one target overwrite each other's crates
# with files newer than either's sources, and a later build takes them as fresh. Kept between runs.
wt_target="$target/build-identity-worktree"
branch="${BUILD_IDENTITY_BRANCH:-build-identity-test-$(od -An -tx1 -N6 /dev/urandom | tr -d ' \n')}"
if git show-ref --verify --quiet "refs/heads/$branch"; then
    echo "error: a branch named $branch already exists; this test only uses a branch it creates" >&2
    exit 1
fi
work=$(mktemp -d)
created=0 # set once `git worktree add -b` has made the worktree and its branch
cleanup() {
    if [ "$created" = 1 ]; then
        git worktree remove --force "$work/wt" > /dev/null 2>&1 || true
        git branch -D "$branch" > /dev/null 2>&1 || true
    fi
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
engine=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
c=0123456789abcdef0123456789abcdef01234567
store_build() { # <compiled script> <input>: the engine build it emits for VOIDFORGE_GIT_SHA=<input>
    (cd "$work" && env -i PATH="$PATH" CARGO_PKG_VERSION=0.1.0 VOIDFORGE_GIT_SHA="$2" "$1") \
        | sed -n 's/^cargo:rustc-env=VOIDFORGE_ENGINE_BUILD=//p'
}
rustc --edition 2024 -o "$work/store-now" crates/voidforge-store/build.rs
if [ -n "${BASE_REV:-}" ]; then
    git show "$BASE_REV:crates/voidforge-store/build.rs" > "$work/store-base.rs"
    rustc --edition 2024 -o "$work/store-base" "$work/store-base.rs"
fi
# input | what the base gave | what it gives now
while IFS='|' read -r input base now; do
    [ -n "$input" ] || continue
    input=${input//_/ }
    expect "engine build of '$input', now" "$(store_build "$work/store-now" "$input")" "0.1.0+$now"
    if [ -n "${BASE_REV:-}" ]; then
        expect "engine build of '$input', at $BASE_REV" "$(store_build "$work/store-base" "$input")" "0.1.0+$base"
    fi
done <<TABLE
0123456789ab|0123456789ab|0123456789ab
ABCDEF012345|ABCDEF012345|ABCDEF012345
abc123|abc123|abc123
__0123456789ab__|0123456789ab|0123456789ab
$c|$c|0123456789ab
${c^^}|${c^^}|0123456789AB
g123-bad|unknown|unknown
${c}8|unknown|unknown
TABLE
expect "replay, a full commit: the commit, and the engine's first 12" \
    "$(bin=voidforge-replay version "$root" "$target" VOIDFORGE_BUILD=sentinel-c.3 VOIDFORGE_GIT_SHA="$c")" \
    "voidforge-replay sentinel-c.3 at 0123456 (engine $engine+0123456789ab)"
expect "git back, no clean" "$(version "$root" "$target")" "voidforge-web local at $(git rev-parse --short=7 HEAD)"

git worktree add --quiet -b "$branch" "$work/wt" HEAD
created=1
expect "the worktree's .git is a file" "$(test -f "$work/wt/.git" && echo file || echo not-a-file)" file
head=$(git -C "$work/wt" rev-parse HEAD)
expect "in the worktree, its HEAD" "$(version "$work/wt" "$wt_target")" "voidforge-web local at ${head:0:7}"
git -C "$work/wt" -c user.name=build-identity-test -c user.email=test@voidforge.test \
    commit --quiet --allow-empty -m "build identity test: an empty commit"
next=$(git -C "$work/wt" rev-parse HEAD)
expect "the commit moved" "$([ "$next" != "$head" ] && echo moved || echo same)" moved
expect "in the worktree, after a commit, no clean" "$(version "$work/wt" "$wt_target")" "voidforge-web local at ${next:0:7}"

exit $failed
