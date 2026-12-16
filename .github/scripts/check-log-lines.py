#!/usr/bin/env python3
"""The log-line convention, checked from source (P7.4, D-079).

Over crates/*/src, outside `#[cfg(test)]` modules and the CLI crates' command output (bots,
replay, seed: their lines are a CLI's stdout, L-1), it fails on:

1. a tracing event (`error!`, `warn!`, `info!`, `debug!`, `trace!`) whose message is missing,
   isn't a string literal, has a `{` placeholder, or has format arguments after it: the message
   is fixed, and what varies goes in a field;
2. `eprintln!` in voidforge-server or voidforge-web outside ALLOWED_EPRINTLN: one event is one
   line, so a tracing line has no stderr copy (the allowed ones run where no subscriber exists:
   before it starts, after it is shut down, or as a CLI's own output);
3. a banned field name, on an event or a span: these name personal data or secrets. A field
   that clashes but isn't personal (the database role, say) is renamed, not allowlisted.

Values can't be checked from source; deploy/privacy_scan.py reads the logs themselves.

Usage: check-log-lines.py [--root DIR] [--self-test]
"""

import os
import re
import sys

EVENTS = ("error", "warn", "info", "debug", "trace")
SPANS = tuple(level + "_span" for level in EVENTS) + ("span",)
CLI_CRATES = ("voidforge-bots", "voidforge-replay", "voidforge-seed")
EPRINTLN_CRATES = ("voidforge-server", "voidforge-web")
BANNED = ("user", "username", "email", "subject", "sub", "invite", "token", "password", "uri",
          "player_uuid")
# (path under the root, enclosing fn): every eprintln! in that function is allowed.
ALLOWED_EPRINTLN = {
    # serve's end(): the lines after its span ends and telemetry is shut down.
    ("crates/voidforge-server/src/serve.rs", "end"),
    # Before the subscriber exists (a bad release, telemetry that can't start), or after its
    # shutdown failed: there is nowhere else to say it.
    ("crates/voidforge-server/src/main.rs", "main"),
    ("crates/voidforge-web/src/main.rs", "main"),
    # A CLI's own output, with no tracing copy: the healthchecks, and `seed`'s refused input.
    ("crates/voidforge-server/src/main.rs", "health"),
    ("crates/voidforge-server/src/main.rs", "seed_command"),
    ("crates/voidforge-web/src/main.rs", "health"),
    # The panic hook (D-086): it replaces std's own stderr line, which it must keep (a panic is
    # still a crash a person reads), without the payload. Tracing inside a panic hook could panic
    # again under the subscriber's lock; the location reaches telemetry through `joined` instead.
    ("crates/voidforge-server/src/panics.rs", "install"),
}

IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def tokens(src):
    """Rust tokens, enough for macros: (kind, text, line, offset). Comments are skipped."""
    i, line, n = 0, 1, len(src)
    while i < n:
        c = src[i]
        if c == "\n":
            line += 1
            i += 1
        elif c.isspace():
            i += 1
        elif src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
        elif src.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if src.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif src.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            line += src.count("\n", i, j)
            i = j
        elif re.match(r"b?r#*\"", src[i:i + 40]):
            m = re.match(r"(b?)r(#*)\"", src[i:])
            end = src.index('"' + m.group(2), i + m.end()) + 1 + len(m.group(2))
            yield ("str", src[i:end], line, i)
            line += src.count("\n", i, end)
            i = end
        elif c == '"' or src.startswith('b"', i):
            j = i + (2 if c == "b" else 1)
            while src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            yield ("str", src[i:j + 1], line, i)
            line += src.count("\n", i, j + 1)
            i = j + 1
        elif c == "'":
            m = re.match(r"'(\\.[^']*|[^\\'])'", src[i:])
            if m:
                yield ("char", m.group(0), line, i)
                i += m.end()
            else:  # a lifetime
                m = IDENT.match(src, i + 1)
                yield ("lifetime", src[i:m.end()], line, i)
                i = m.end()
        elif IDENT.match(src, i):
            m = IDENT.match(src, i)
            yield ("ident", m.group(0), line, i)
            i = m.end()
        elif c.isdigit():
            m = re.match(r"[0-9][0-9A-Za-z_.]*", src[i:])
            yield ("num", m.group(0), line, i)
            i += m.end()
        else:
            two = src[i:i + 2]
            if two in ("::", "=>", "==", "!=", "<=", ">=", "->", "&&", "||", ".."):
                yield ("punct", two, line, i)
                i += 2
            else:
                yield ("punct", c, line, i)
                i += 1


def skip_test_modules(toks):
    """The tokens outside `#[cfg(test)]` items."""
    out, i, n = [], 0, len(toks)
    while i < n:
        t = toks[i]
        if (t[1] == "#" and i + 6 < n and [x[1] for x in toks[i + 1:i + 7]] ==
                ["[", "cfg", "(", "test", ")", "]"]):
            j = i + 7
            # The item runs to its first `;` or its balanced `{ … }`.
            while j < n and toks[j][1] not in ("{", ";"):
                j += 1
            if j < n and toks[j][1] == "{":
                depth = 0
                while j < n:
                    depth += {"{": 1, "}": -1}.get(toks[j][1], 0)
                    j += 1
                    if depth == 0:
                        break
            else:
                j += 1
            i = j
            continue
        out.append(t)
        i += 1
    return out


def macro_args(toks, open_index):
    """The macro's top-level arguments, each a token list, and the index after its close."""
    closer = {"(": ")", "[": "]", "{": "}"}
    depth, args, cur, j = 0, [], [], open_index
    while j < len(toks):
        text = toks[j][1]
        if text in closer:
            depth += 1
            if depth == 1:
                j += 1
                continue
        elif text in (")", "]", "}"):
            depth -= 1
            if depth == 0:
                if cur:
                    args.append(cur)
                return args, j + 1
        if depth == 1 and text == ",":
            args.append(cur)
            cur = []
        else:
            cur.append(toks[j])
        j += 1
    return args, j


def field_name(arg):
    """The field an argument records, or None for a message or a `target:`-style key."""
    texts = [t[1] for t in arg]
    if len(texts) >= 2 and texts[1] == ":" and texts[0] in ("target", "parent", "name"):
        return None
    if texts and texts[0] in ("%", "?"):
        texts = texts[1:]
    name = []
    for k, text in enumerate(texts):
        if text == "=" :
            return "".join(name) or None
        if arg[k + (len(arg) - len(texts))][0] == "str" and not name:
            return None  # a string-literal field name: "name" = value
        name.append(text)
    # Shorthand: `field`, `%field`, `?a.b`.
    joined = "".join(name)
    return joined if re.fullmatch(r"[A-Za-z_][\w.]*", joined) else None


def is_message(arg):
    return len(arg) == 1 and arg[0][0] == "str"


def check_event(path, name, args, line):
    problems = []
    fields = []
    message_at = None
    for k, arg in enumerate(args):
        if is_message(arg) and message_at is None:
            # `"name" = value` is a field; a lone literal is the message.
            message_at = k
            continue
        if message_at is not None:
            problems.append((path, line, "%s! has format arguments after its message" % name))
            break
        f = field_name(arg)
        if f is None and not (arg and arg[0][1] in ("target", "parent", "name")):
            problems.append((path, line, "%s! has a message that isn't a string literal" % name))
            break
        if f:
            fields.append(f)
    else:
        if message_at is None:
            problems.append((path, line, "%s! has no fixed message" % name))
    if message_at is not None:
        literal = args[message_at][0][1]
        if re.search(r"(?<!\{)\{(?!\{)", literal):
            problems.append((path, line, "%s!'s message interpolates: %s" % (name, literal)))
    return problems, fields


def check_file(root, rel):
    with open(os.path.join(root, rel), encoding="utf-8") as f:
        src = f.read()
    crate = rel.split("/")[1]
    toks = skip_test_modules(list(tokens(src)))
    problems = []
    fn_stack = []  # (name, brace depth at its body)
    depth = 0
    pending_fn = None
    i = 0
    while i < len(toks):
        kind, text, line, _ = toks[i]
        if text == "fn" and i + 1 < len(toks) and toks[i + 1][0] == "ident":
            pending_fn = toks[i + 1][1]
        elif text == ";" and pending_fn:
            pending_fn = None  # a declaration without a body
        elif text == "{":
            depth += 1
            if pending_fn:
                fn_stack.append((pending_fn, depth))
                pending_fn = None
        elif text == "}":
            if fn_stack and fn_stack[-1][1] == depth:
                fn_stack.pop()
            depth -= 1
        elif (kind == "ident" and i + 2 < len(toks) and toks[i + 1][1] == "!"
              and toks[i + 2][1] in ("(", "[", "{")):
            # Only tracing's: `tracing::x!` or a bare x! (the crates import tracing's).
            qualified = i >= 2 and toks[i - 1][1] == "::"
            via_tracing = qualified and toks[i - 2][1] == "tracing"
            if text in EVENTS + SPANS and (via_tracing or not qualified):
                args, after = macro_args(toks, i + 2)
                if text in EVENTS:
                    if crate not in CLI_CRATES:
                        found, fields = check_event(rel, text, args, line)
                        problems += found
                    else:
                        fields = [f for a in args for f in [field_name(a)] if f]
                else:
                    fields = [f for a in args[1:] for f in [field_name(a)] if f]
                for f in fields:
                    if f in BANNED or f.split(".")[-1] in BANNED:
                        problems.append((rel, line, "%s! records the banned field %r" % (text, f)))
                # Keep scanning inside: the brace tracking needs every token.
                i += 2
                continue
            if text == "eprintln" and crate in EPRINTLN_CRATES and not qualified:
                fn = fn_stack[-1][0] if fn_stack else None
                if (rel, fn) not in ALLOWED_EPRINTLN:
                    problems.append((rel, line, "eprintln! in %s, outside the allowlist: "
                                     "a tracing line has no stderr copy" % (fn or "a module")))
        i += 1
    return problems


def sources(root):
    crates = os.path.join(root, "crates")
    for crate in sorted(os.listdir(crates)):
        src = os.path.join(crates, crate, "src")
        for dirpath, _, files in os.walk(src):
            for name in sorted(files):
                if name.endswith(".rs"):
                    yield os.path.relpath(os.path.join(dirpath, name), root)


def check(root):
    problems = []
    for rel in sources(root):
        problems += check_file(root, rel)
    return problems


# --- The self-test: each break planted in a scratch tree. ---

GOOD = r'''
use tracing::info;
fn serve() {
    tracing::error!(exit = exit.label(), cause = cause.as_str(), error = %error, "serve stopped");
    info!(player = %id, outcome = "created", "registration created a login");
    tracing::warn!(target: "x", count, "a database call was slow");
    let span = tracing::info_span!("api.request", method = %m, player = tracing::field::Empty);
    tracing::debug!("a {{literal}} brace is fine");
    let s = format!("{x}");
    let r = r#"error!(x, "{y}")"#; // a macro in a string isn't one
    // tracing::warn!("{commented}");
}
fn end() { eprintln!("serve: the flush failed"); }
#[cfg(test)]
mod tests {
    fn t() { tracing::info!("test {x}"); eprintln!("debugging"); let user = 1; info!(user, "x"); }
}
'''

BREAKS = [
    ("interpolated", 'fn f() { tracing::warn!("slow by {ms} ms"); }', "interpolates"),
    ("format args", 'fn f() { tracing::error!("failed: {}", e); }', "interpolates"),
    ("args after", 'fn f() { tracing::error!(cause = "x", "failed", e); }', "format arguments"),
    ("no message", 'fn f() { tracing::info!(count = 1); }', "no fixed message"),
    ("non-literal", 'fn f() { tracing::info!(msg); }', "no fixed message"),
    ("a variable message", 'fn f() { tracing::info!(cause = "x", &msg); }', "isn't a string"),
    ("eprintln", 'fn fail() { eprintln!("serve: ERROR"); }', "eprintln! in fail"),
    ("banned field", 'fn f() { tracing::info!(email = %e, "x"); }', "banned field 'email'"),
    ("banned shorthand", 'fn f() { tracing::warn!(%username, "x"); }', "banned field 'username'"),
    ("banned on a span", 'fn f() { tracing::info_span!("s", sub = %s); }', "banned field 'sub'"),
    ("banned dotted", 'fn f() { tracing::info!(req.token = %t, "x"); }', "banned field"),
]


def self_test():
    import tempfile
    failures = 0
    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "crates", "voidforge-server", "src")
        os.makedirs(path)
        target = os.path.join(path, "serve.rs")

        def run(body):
            with open(target, "w") as f:
                f.write(body)
            return check(tmp)

        found = run(GOOD)
        if found:
            print("FAIL: the clean fixture was flagged: %s" % found)
            failures += 1
        else:
            print("pass: the clean fixture")
        for name, body, expect in BREAKS:
            found = run(GOOD + body)
            if any(expect in p[2] for p in found):
                print("pass: %s is caught" % name)
            else:
                print("FAIL: %s was not caught (%s)" % (name, found))
                failures += 1
        # The CLI crates' messages are their stdout; their field names still count.
        cli = os.path.join(tmp, "crates", "voidforge-bots", "src")
        os.makedirs(cli)
        with open(os.path.join(cli, "main.rs"), "w") as f:
            f.write('fn f() { tracing::info!("bot {n} joined"); tracing::info!(token = %t, "x"); }')
        with open(target, "w") as f:
            f.write(GOOD)
        found = check(tmp)
        if len(found) == 1 and "banned field 'token'" in found[0][2]:
            print("pass: a CLI crate's message is its output; its banned field is caught")
        else:
            print("FAIL: the CLI crate: %s" % found)
            failures += 1
    if failures:
        print("error: %d self-test case(s) failed" % failures, file=sys.stderr)
        return 1
    print("ok: check-log-lines.py catches every planted break")
    return 0


def main(argv):
    if "--self-test" in argv:
        return self_test()
    root = argv[argv.index("--root") + 1] if "--root" in argv else "."
    if not os.path.isdir(os.path.join(root, "crates")):
        print("error: run from the repository root", file=sys.stderr)
        return 2
    problems = check(root)
    for rel, line, what in problems:
        print("%s:%d: %s" % (rel, line, what))
    if problems:
        print("error: %d log line(s) break the convention (D-079)" % len(problems),
              file=sys.stderr)
        return 1
    print("ok: every log line has a fixed message and no banned field; no stray eprintln!")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
