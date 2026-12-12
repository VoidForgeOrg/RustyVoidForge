#!/usr/bin/env python3
"""Registration by effect against the run's serve and a real dex (iteration 2, P6.3; D-073).

  refused    a wrong invite is 403 invalid_invite and creates no login
  register   a fresh username, email and a 72-byte password of 24 euro signs: 201 {username}
  taken      the same username in another case is 409 username_taken; a static user's email is
             409 email_taken
  login      the new email and password log in through dex's password grant (the CI config), and
             the token's name is the username
  join       the first /players/me with that token joins the player (200), as for any login

The invite is the TEST-ONLY value e2e.sh gives serve. Afterwards e2e.sh checks that neither the
invite nor this password reached serve's log.

Usage: register-check.py --api <url> --issuer <dex issuer> --invite <test invite>
           --password-out <file>   (the password used, for e2e.sh's log check)
Exit codes: 0 every check passed, 1 a check failed, 2 could not run.
"""
import argparse
import base64
import json
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

failures = []


def ok(message):
    print(f"ok: {message}", flush=True)


def fail(message):
    print(f"FAILED: {message}", flush=True)
    failures.append(message)


def call(method, url, body=None, headers=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(url, data=data, method=method)
    if body is not None:
        request.add_header("content-type", "application/json")
    for k, v in (headers or {}).items():
        request.add_header(k, v)
    try:
        with urllib.request.urlopen(request, timeout=30) as r:
            return r.status, json.loads(r.read() or b"null")
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            return e.code, json.loads(raw)
        except ValueError:
            return e.code, raw.decode(errors="replace")


def grant(issuer, email, password):
    form = urllib.parse.urlencode({
        "grant_type": "password",
        "username": email,
        "password": password,
        "client_id": "voidforge-web",
        "client_secret": "voidforge-web-local-test-secret",  # TEST-ONLY, deploy/dex/config.ci.yaml
        "scope": "openid email profile",
    }).encode()
    try:
        with urllib.request.urlopen(f"{issuer}/token", data=form, timeout=30) as r:
            return json.loads(r.read())["id_token"]
    except urllib.error.HTTPError:
        return None


def claims(token):
    payload = token.split(".")[1]
    return json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--api", required=True)
    parser.add_argument("--issuer", required=True)
    parser.add_argument("--invite", required=True)
    parser.add_argument("--password-out", required=True)
    args = parser.parse_args()
    run = time.strftime("%H%M%S") + str(time.time_ns() % 10000)
    username = f"Reg{run}"[:20]
    email = f"reg-{run}@voidforge.test"
    password = "€" * 24  # 72 bytes: bcrypt's whole input, hashed in Rust, verified by dex in Go
    assert len(password.encode()) == 72
    with open(args.password_out, "w", encoding="utf-8") as f:
        f.write(password)
    register = f"{args.api}/register"
    body = {"invite": args.invite, "username": username, "email": email, "password": password}

    status, reply = call("POST", register, dict(body, invite="not-the-invite"))
    if (status, reply.get("code") if isinstance(reply, dict) else None) == (403, "invalid_invite"):
        ok("a wrong invite is 403 invalid_invite")
    else:
        fail(f"a wrong invite answered {status} {reply}")
    if grant(args.issuer, email, password) is None:
        ok("and created no login")
    else:
        fail("a wrong invite created a login")

    status, reply = call("POST", register, body)
    if (status, reply) == (201, {"username": username}):
        ok(f"registered {username}: 201")
    else:
        fail(f"registration answered {status} {reply}")
        return

    status, reply = call("POST", register, dict(body, username=username.lower(), email="x" + email))
    if (status, reply.get("code")) == (409, "username_taken"):
        ok("the username in another case is 409 username_taken")
    else:
        fail(f"a taken username answered {status} {reply}")
    status, reply = call("POST", register, dict(body, username=f"S{run}"[:20], email="alice@voidforge.test"))
    if (status, reply.get("code")) == (409, "email_taken"):
        ok("a static user's email is 409 email_taken")
    else:
        fail(f"a static user's email answered {status} {reply}")

    token = grant(args.issuer, email.upper(), password)
    if token is None:
        fail("the registered login doesn't log in through dex")
        return
    c = claims(token)
    if c.get("name") == username and c.get("email") == email:
        ok("the new login logs in through dex; its token names the username")
    else:
        fail(f"the token's name and email are {c.get('name')!r} and {c.get('email')!r}")
    status, reply = call("GET", f"{args.api}/players/me", headers={"authorization": f"Bearer {token}"})
    if status == 200 and isinstance(reply, dict) and reply.get("homeworld_id") is not None:
        ok("the first /players/me joined the new player")
    else:
        fail(f"/players/me answered {status} {str(reply)[:200]}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError) as e:
        print(f"register-check: could not run: {e}", file=sys.stderr)
        sys.exit(2)
    sys.exit(1 if failures else 0)
