#!/usr/bin/env python3
"""Verify the local stack by effect: every service healthy and usable from the host and from a
container, with one dex issuer for both (decision log D-014, D-015). `just up` runs this after
`docker compose up --wait`; `just status` runs it on its own.

Checks:
  compose    postgres, dex, the collector and otel-lgtm are running and healthy; dex-db ran and
             exited 0; the collector's fluent port is published on 127.0.0.1 only
  postgres   a TCP connection from the host, and `select 1` through psql in the container
  dex store  the `dex` database exists, is owned by the `dex` role and holds dex's tables, and
             the signing key dex serves in its JWKS is the one stored there: the running dex uses
             Postgres, by effect (a dex on memory storage serves a key that table doesn't hold)
  dex        from the host: discovery has the expected issuer, PKCE S256 and grant types, and
             the JWKS has keys; the CLI client's device code flow completes (a code approved
             through dex's own pages as a static user yields an ID token); the web client's PKCE
             authorization request is accepted and a foreign redirect is refused; client
             credentials are refused; the password grant is refused, or with
             DEX_CONFIG=config.ci.yaml it issues an ID token for a static test user; its gRPC
             API answers HTTP/2 on 127.0.0.1:5557 (a SETTINGS frame for the client preface: a
             bare TCP connect isn't enough, since Docker's proxy accepts on a published port with
             nothing behind it; the proof of real gRPC calls and of the loopback-only publish is
             P6.1's, D-071)
  container  a host-network container sees the same discovery issuer and JWKS key IDs
  otel-lgtm  Grafana's health API, an OTLP/HTTP trace export accepted, and OTLP/gRPC answering
             HTTP/2 on 127.0.0.1:4317 (the same SETTINGS check as dex's gRPC: a bare connect
             succeeds against a paused collector, P7.3's G0.3, D-078)
  collector  the stack's second collector (P7.6d, D-084) reaches Postgres: Prometheus holds its
             connection count, both connection limits and the data disk's free space from the
             last 30 s (a running collector that can't reach Postgres fails here, not on the
             dashboard)

Usage: verify_stack.py   (run from the repository root)
Exit codes: 0 all checks passed, 1 a check failed, 2 could not check (docker or compose missing).
"""
import base64
import hashlib
import json
import os
import re
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from http.cookiejar import CookieJar  # by name: this module's http() shadows the package

COMPOSE = ["docker", "compose", "-f", "deploy/compose.yaml"]
SERVICES = ["postgres", "dex", "collector", "otel-lgtm"]
ISSUER = "http://localhost:5556/dex"
CI_CONFIG = os.environ.get("DEX_CONFIG", "config.yaml") == "config.ci.yaml"
PROBE_IMAGE = "curlimages/curl:8.16.0@sha256:463eaf6072688fe96ac64fa623fe73e1dbe25d8ad6c34404a669ad3ce1f104b6"
HOST_NETWORK_HINT = (
    "A host-network container could not reach dex on localhost:5556. Containers that consume the "
    "issuer use host networking (decision log D-015), verified with colima. Docker Desktop needs "
    "Settings > Resources > Network > 'Enable host networking'."
)
# TEST-ONLY values from deploy/dex/config.yaml.
WEB_CLIENT, WEB_SECRET, WEB_REDIRECT = "voidforge-web", "voidforge-web-local-test-secret", "http://localhost:8081/callback"
CLI_CLIENT = "voidforge-cli"
TEST_USER, TEST_PASSWORD = "alice@voidforge.test", "alice-local-test-password"

failures = []


def ok(message):
    print("ok:   " + message)


def fail(message):
    failures.append(message)
    print("FAIL: " + message)


def run(cmd):
    try:
        return subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
    except OSError as exc:
        print("error: cannot run " + cmd[0] + " (" + str(exc) + "); could not check the stack", file=sys.stderr)
        sys.exit(2)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def http(url, data=None, headers=None, auth=None):
    """(status, body text, headers); never raises for HTTP error statuses."""
    headers = dict(headers or {})
    if auth:
        headers["Authorization"] = "Basic " + base64.b64encode((auth[0] + ":" + auth[1]).encode()).decode()
    body = None
    if data is not None:
        body = data if isinstance(data, bytes) else urllib.parse.urlencode(data).encode()
        headers.setdefault("Content-Type", "application/x-www-form-urlencoded")
    req = urllib.request.Request(url, data=body, headers=headers)
    opener = urllib.request.build_opener(NoRedirect)
    try:
        with opener.open(req, timeout=10) as resp:
            return resp.status, resp.read().decode(errors="replace"), resp.headers
    except urllib.error.HTTPError as exc:
        return exc.code, exc.read().decode(errors="replace"), exc.headers
    except (urllib.error.URLError, OSError) as exc:
        return None, str(exc), {}


def follow_within_dex(url):
    """Follow redirects while they stay on dex's origin; return the final (status, body, url)."""
    origin = ISSUER.split("/dex")[0]
    for _ in range(5):
        status, body, headers = http(url)
        location = headers.get("Location") if status in (301, 302, 303, 307, 308) else None
        if not location:
            return status, body, url
        url = urllib.parse.urljoin(url, location)
        if not url.startswith(origin + "/"):
            return status, body, url
    return status, body, url


def check_compose():
    proc = run(COMPOSE + ["ps", "--all", "--format", "json"])
    if proc.returncode != 0:
        print(proc.stderr, file=sys.stderr)
        print("error: docker compose ps failed; could not check the stack", file=sys.stderr)
        sys.exit(2)
    text = proc.stdout.strip()
    rows = json.loads(text) if text.startswith("[") else [json.loads(l) for l in text.splitlines() if l.strip()]
    by_service = {r.get("Service"): r for r in rows}
    for service in SERVICES:
        row = by_service.get(service)
        if row is None:
            fail("compose: %s has no container" % service)
        elif row.get("State") != "running" or row.get("Health") != "healthy":
            fail("compose: %s is %s/%s" % (service, row.get("State"), row.get("Health") or "no health"))
        else:
            ok("compose: %s running and healthy (%s)" % (service, row.get("Image")))
    row = by_service.get("collector") or {}
    published = {(p.get("URL"), p.get("PublishedPort")) for p in row.get("Publishers") or []
                 if p.get("PublishedPort")}
    if published and published != {("127.0.0.1", 24224)}:
        fail("compose: the collector publishes %s, not 127.0.0.1:24224 only (D-084)"
             % sorted(published))
    elif published:
        ok("compose: the collector's fluent port is on 127.0.0.1:24224 only")
    row = by_service.get("dex-db")
    if row is None:
        fail("compose: dex-db has no container (it creates dex's database, D-071)")
    elif row.get("State") != "exited" or row.get("ExitCode") != 0:
        fail("compose: dex-db is %s, exit code %s; see `just logs dex-db`" % (row.get("State"), row.get("ExitCode")))
    else:
        ok("compose: dex-db created or found dex's role and database, and exited 0")


def check_postgres():
    try:
        socket.create_connection(("127.0.0.1", 5432), timeout=5).close()
        ok("postgres: accepts TCP connections on 127.0.0.1:5432 from the host")
    except OSError as exc:
        fail("postgres: no TCP connection on 127.0.0.1:5432 from the host (%s)" % exc)
    proc = run(COMPOSE + ["exec", "-T", "postgres", "psql", "--username=voidforge", "--dbname=voidforge",
                          "--tuples-only", "--no-align", "--command=select 1"])
    if proc.returncode == 0 and proc.stdout.strip() == "1":
        ok("postgres: select 1 returns 1 in database voidforge")
    else:
        fail("postgres: select 1 failed (exit %d): %s" % (proc.returncode, (proc.stderr or proc.stdout).strip()))


def psql(database, sql):
    return run(COMPOSE + ["exec", "-T", "postgres", "psql", "--username=voidforge", "--dbname=" + database,
                          "--tuples-only", "--no-align", "--command=" + sql])


def check_dex_store(kids):
    kids = kids or []
    proc = psql("voidforge", "select pg_get_userbyid(datdba) from pg_database where datname = 'dex'")
    owner = proc.stdout.strip()
    if proc.returncode != 0 or owner != "dex":
        fail("dex store: no database dex owned by the dex role (owner %r, exit %d): %s"
             % (owner, proc.returncode, proc.stderr.strip()))
        return
    ok("dex store: database dex exists, owned by the dex role")
    # dex's SQL storage creates these on its first start (its migrations).
    want = ["migrations", "password"]
    proc = psql("dex", "select table_name from information_schema.tables where table_schema = 'public' "
                       "and table_name in ('migrations', 'password') order by table_name")
    found = proc.stdout.split()
    if proc.returncode == 0 and found == want:
        ok("dex store: dex migrated its database (tables %s present)" % ", ".join(want))
    else:
        fail("dex store: dex's tables %s missing from database dex (found %s): is dex's storage Postgres?"
             % (want, found))
        return
    proc = psql("dex", "select convert_from(signing_key_pub, 'UTF8') from keys")
    try:
        stored = json.loads(proc.stdout).get("kid")
    except ValueError:
        stored = None
    if proc.returncode == 0 and stored and stored in kids:
        ok("dex store: the JWKS signing key %s is the one in database dex (dex runs on it)" % stored)
    else:
        fail("dex store: the JWKS keys %s don't include the signing key stored in database dex (%r): "
             "dex isn't running on its Postgres storage" % (sorted(kids), stored))


# HTTP/2's client preface, then an empty SETTINGS frame (RFC 9113, 3.4 and 6.5).
H2_PREFACE = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n" + b"\x00\x00\x00\x04\x00\x00\x00\x00\x00"


def h2_answers(host, port, timeout=5.0):
    """Whether an HTTP/2 server answers on host:port: (True, None), or (False, why).

    A bare TCP connect isn't enough: Docker's userland proxy accepts on a published port with
    nothing behind it, and a paused container's port still accepts. A gRPC server answers the
    client preface with a SETTINGS frame: a 9-byte header of type 0x4 on stream 0, its length a
    multiple of 6. The whole exchange is bounded by `timeout`.
    """
    import time
    deadline = time.monotonic() + timeout
    try:
        with socket.create_connection((host, port), timeout=timeout) as sock:
            sock.sendall(H2_PREFACE)
            header = b""
            while len(header) < 9:
                left = deadline - time.monotonic()
                if left <= 0:
                    return False, "no answer within %.0f s" % timeout
                sock.settimeout(left)
                chunk = sock.recv(9 - len(header))
                if not chunk:
                    return False, "closed after %d bytes: %r" % (len(header), header)
                header += chunk
    except socket.timeout:
        return False, "no answer within %.0f s" % timeout
    except OSError as exc:
        return False, str(exc)
    length = int.from_bytes(header[0:3], "big")
    stream = int.from_bytes(header[5:9], "big") & 0x7FFFFFFF
    if header[3] != 0x4 or stream != 0 or length % 6 != 0:
        return False, "not an HTTP/2 SETTINGS frame: %r" % header
    return True, None


def check_dex_grpc():
    answers, why = h2_answers("127.0.0.1", 5557)
    if answers:
        ok("dex: gRPC API answers HTTP/2 on 127.0.0.1:5557")
    else:
        fail("dex: no HTTP/2 server answers on 127.0.0.1:5557 (%s)" % why)


def check_dex():
    status, body, _ = http(ISSUER + "/.well-known/openid-configuration")
    if status != 200:
        fail("dex: discovery from the host returned %s: %s" % (status, body[:200]))
        return None
    disco = json.loads(body)
    if disco.get("issuer") == ISSUER:
        ok("dex: discovery from the host, issuer %s" % ISSUER)
    else:
        fail("dex: discovery issuer is %r, expected %r" % (disco.get("issuer"), ISSUER))
    grants = set(disco.get("grant_types_supported", []))
    want = {"authorization_code", "refresh_token", "urn:ietf:params:oauth:grant-type:device_code"}
    if CI_CONFIG:
        want.add("password")
    if grants == want:
        ok("dex: grant types are exactly %s" % ", ".join(sorted(grants)))
    else:
        fail("dex: grant types are %s, expected %s" % (sorted(grants), sorted(want)))
    if "S256" in disco.get("code_challenge_methods_supported", []):
        ok("dex: PKCE S256 supported")
    else:
        fail("dex: PKCE S256 not advertised")

    kids = None
    jwks_uri = disco.get("jwks_uri", "")
    status, body, _ = http(jwks_uri)
    if status == 200 and jwks_uri.startswith(ISSUER + "/"):
        kids = sorted(k.get("kid") for k in json.loads(body).get("keys", []))
        if kids:
            ok("dex: JWKS at %s has %d signing key(s)" % (jwks_uri, len(kids)))
        else:
            fail("dex: JWKS at %s has no keys" % jwks_uri)
    else:
        fail("dex: JWKS at %r returned %s" % (jwks_uri, status))

    # The public CLI client's device flow completes, not just starts (decision log D-053: its
    # callback was once registered without the issuer's /dex path, so every approval failed).
    status, body, _ = http(disco.get("device_authorization_endpoint", ISSUER + "/device/code"),
                           data={"client_id": CLI_CLIENT, "scope": "openid email profile"})
    if status == 200 and "device_code" in body:
        complete_device_flow(json.loads(body), disco.get("token_endpoint", ISSUER + "/token"))
    else:
        fail("dex: device code request for %s returned %s: %s" % (CLI_CLIENT, status, body[:200]))

    # The confidential web client's PKCE authorization request is accepted; a foreign redirect is not.
    verifier = base64.urlsafe_b64encode(os.urandom(32)).rstrip(b"=").decode()
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
    params = {"client_id": WEB_CLIENT, "redirect_uri": WEB_REDIRECT, "response_type": "code",
              "scope": "openid email", "state": "verify", "code_challenge": challenge,
              "code_challenge_method": "S256"}
    status, body, final = follow_within_dex(disco["authorization_endpoint"] + "?" + urllib.parse.urlencode(params))
    if status == 200 and "/auth/local/login" in final:
        ok("dex: web client %s PKCE authorization request reaches the login page" % WEB_CLIENT)
    else:
        fail("dex: web client PKCE authorization request ended at %s with %s: %s" % (final, status, body[:200]))
    params["redirect_uri"] = "http://localhost:9999/elsewhere"
    status, body, final = follow_within_dex(disco["authorization_endpoint"] + "?" + urllib.parse.urlencode(params))
    if status == 400 and "Unregistered redirect_uri" in body:
        ok("dex: web client refuses an unregistered redirect URI (HTTP 400)")
    else:
        fail("dex: unregistered redirect URI was not refused (ended at %s with %s)" % (final, status))

    token = disco["token_endpoint"]
    status, body, _ = http(token, data={"grant_type": "client_credentials", "scope": "openid"},
                           auth=(WEB_CLIENT, WEB_SECRET))
    if status is not None and status >= 400:
        ok("dex: client credentials grant refused (HTTP %s)" % status)
    else:
        fail("dex: client credentials grant was not refused (HTTP %s)" % status)

    status, body, _ = http(token, data={"grant_type": "password", "username": TEST_USER,
                                        "password": TEST_PASSWORD, "scope": "openid email"},
                           auth=(WEB_CLIENT, WEB_SECRET))
    if CI_CONFIG:
        claims = {}
        if status == 200 and "id_token" in body:
            payload = json.loads(body)["id_token"].split(".")[1]
            claims = json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))
        if claims.get("iss") == ISSUER and claims.get("aud") == WEB_CLIENT and claims.get("email") == TEST_USER:
            ok("dex: CI config issues %s an ID token through the password grant (iss %s, aud %s)"
               % (TEST_USER, ISSUER, WEB_CLIENT))
        else:
            fail("dex: CI password grant for %s returned %s: %s" % (TEST_USER, status, body[:200]))
    elif status is not None and status >= 400:
        ok("dex: password grant refused in the local config (HTTP %s)" % status)
    else:
        fail("dex: password grant was not refused in the local config (HTTP %s)" % status)
    return kids


def complete_device_flow(code, token_endpoint):
    """Approves `code` as a browser would, through dex's own pages as the static test user, then
    requires the token endpoint to issue an ID token."""
    opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(CookieJar()))
    origin = ISSUER.split("/dex")[0]

    def page(url, data=None):
        body = urllib.parse.urlencode(data).encode() if data is not None else None
        try:
            with opener.open(url, body, timeout=10) as resp:
                return resp.read().decode(errors="replace")
        except urllib.error.HTTPError as exc:
            text = re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", exc.read().decode(errors="replace")))
            raise RuntimeError("HTTP %s at %s: %s" % (exc.code, url.split("?")[0], text.strip()[:200]))

    try:
        verify = page(code.get("verification_uri_complete")
                      or code["verification_uri"] + "?user_code=" + code["user_code"])
        action = re.search(r'<form[^>]*action="([^"]+)"', verify).group(1).replace("&amp;", "&")
        login = page(origin + action, {"user_code": code["user_code"]})
        form = re.search(r'<form method="post" action="([^"]+)"', login)
        if not form:
            raise RuntimeError("no login form after the user code")
        done = page(origin + form.group(1).replace("&amp;", "&"), {"login": TEST_USER, "password": TEST_PASSWORD})
        if "Login Successful" not in done:
            raise RuntimeError("dex didn't confirm the login")
    except (RuntimeError, AttributeError, urllib.error.URLError, OSError) as exc:
        fail("dex: the device code flow for %s doesn't complete: %s" % (CLI_CLIENT, exc))
        return
    status, body, _ = http(token_endpoint, data={"grant_type": "urn:ietf:params:oauth:grant-type:device_code",
                                                 "device_code": code["device_code"], "client_id": CLI_CLIENT})
    if status == 200 and "id_token" in body:
        ok("dex: public client %s completes the device code flow (approved as %s, ID token issued)"
           % (CLI_CLIENT, TEST_USER))
    else:
        fail("dex: device flow approved but the token endpoint returned %s: %s" % (status, body[:200]))


def check_container_view(host_kids):
    url = ISSUER + "/.well-known/openid-configuration"
    proc = run(["docker", "run", "--rm", "--network", "host", PROBE_IMAGE, "-fsS", "--max-time", "10", url])
    if proc.returncode != 0:
        fail("container: discovery from a host-network container failed: %s" % proc.stderr.strip())
        print("hint: " + HOST_NETWORK_HINT)
        return
    disco = json.loads(proc.stdout)
    if disco.get("issuer") == ISSUER:
        ok("container: a host-network container sees the same issuer %s" % ISSUER)
    else:
        fail("container: issuer seen from a container is %r, expected %r" % (disco.get("issuer"), ISSUER))
    proc = run(["docker", "run", "--rm", "--network", "host", PROBE_IMAGE, "-fsS", "--max-time", "10",
                disco.get("jwks_uri", "")])
    kids = sorted(k.get("kid") for k in json.loads(proc.stdout).get("keys", [])) if proc.returncode == 0 else None
    if kids and kids == host_kids:
        ok("container: JWKS from the container has the same key IDs as from the host")
    else:
        fail("container: JWKS key IDs from the container %s differ from the host's %s" % (kids, host_kids))


def check_otel():
    status, body, _ = http("http://localhost:3000/api/health")
    if status == 200 and json.loads(body).get("database") == "ok":
        ok("otel-lgtm: Grafana health OK on localhost:3000")
    else:
        fail("otel-lgtm: Grafana health returned %s: %s" % (status, body[:200]))
    status, body, _ = http("http://localhost:4318/v1/traces", data=b'{"resourceSpans":[]}',
                           headers={"Content-Type": "application/json"})
    if status == 200:
        ok("otel-lgtm: OTLP/HTTP trace export accepted on localhost:4318")
    else:
        fail("otel-lgtm: OTLP/HTTP export returned %s: %s" % (status, body[:200]))
    answers, why = h2_answers("127.0.0.1", 4317)
    if answers:
        ok("otel-lgtm: OTLP/gRPC answers HTTP/2 on 127.0.0.1:4317")
    else:
        fail("otel-lgtm: no HTTP/2 server answers OTLP/gRPC on 127.0.0.1:4317 (%s)" % why)
    check_grafana_provisioning()


def check_collector():
    """The stack's collector reaches Postgres and the data disk (P7.6d, D-084), by its series in
    Prometheus, through Grafana's datasource proxy; its first scrape is due 10 s after it starts."""
    want = {
        "connections": 'count(last_over_time(voidforge_postgres_connections{job="postgres"}[30s]))',
        "limits": 'count(last_over_time(voidforge_postgres_connections_limit{job="postgres"}[30s]))',
        "free space": 'count(last_over_time(system_filesystem_usage_bytes{job="postgres", '
                      'state="free"}[30s]))',
    }
    need = {"connections": 1, "limits": 2, "free space": 1}
    got = {}
    for _ in range(30):
        for name, query in want.items():
            status, body, _ = http("http://localhost:3000/api/datasources/proxy/uid/prometheus/api/v1/query?"
                                   + urllib.parse.urlencode({"query": query}))
            result = json.loads(body)["data"]["result"] if status == 200 else []
            got[name] = int(float(result[0]["value"][1])) if result else 0
        if all(got[k] >= v for k, v in need.items()):
            break
        time.sleep(1)
    missing = [k for k, v in need.items() if got.get(k, 0) < v]
    if missing:
        fail("collector: Prometheus has no recent %s from the stack's collector (got %s): see "
             "`just logs collector`" % (", ".join(missing), got))
    else:
        ok("collector: Postgres's connections, both limits and the data disk's free space reach "
           "Prometheus")


def check_grafana_provisioning():
    """Voidforge's dashboards and alert rules are provisioned, from the mounted files, in one
    folder titled Voidforge (P7.5, D-080; QA's F2): a missing mount fails `just up` instead of
    leaving an empty folder. The folder's UID is generated; nothing depends on it."""
    here = os.path.dirname(os.path.abspath(__file__))
    want = sorted(f[:-5] for f in os.listdir(os.path.join(here, "grafana", "dashboards"))
                  if f.endswith(".json"))
    for _ in range(20):  # the provider's first scan can trail Grafana's health by a few seconds
        status, body, _ = http("http://localhost:3000/api/folders")
        folders = [f["uid"] for f in json.loads(body) if f.get("title") == "Voidforge"] \
            if status == 200 else []
        have = []
        if len(folders) == 1:
            status, body, _ = http("http://localhost:3000/api/search?type=dash-db&folderUIDs="
                                   + urllib.parse.quote(folders[0]))
            have = sorted(d["uid"] for d in json.loads(body)) if status == 200 else []
        if have == want:
            break
        time.sleep(1)
    if len(folders) != 1:
        fail("otel-lgtm: %d folders titled Voidforge (status %s), not one: the rules and the "
             "dashboard provider must both name it by title only" % (len(folders), status))
        return
    if have == want:
        ok("otel-lgtm: the Voidforge dashboards are provisioned in one folder (%s)"
           % ", ".join(want))
    else:
        fail("otel-lgtm: folder Voidforge has dashboards %s, the repo %s (status %s): are "
             "deploy/grafana's mounts in place?" % (have, want, status))
    status, body, _ = http("http://localhost:3000/api/v1/provisioning/alert-rules")
    rules = {r["uid"]: r.get("folderUID") for r in json.loads(body)} if status == 200 else {}
    # The two wanted rules (P7.5), serve's 5xx rule (P7.6a, D-081), the world behind
    # (P7.6b, D-082), serve's verifier's divergence (P7.6e, D-085) and Postgres's free space (the
    # Phase 7 gate, D-086), and slice 75's dex, restarts and start-time corruption (D-097). A rule added to the repo loads only after
    # `docker compose -f deploy/compose.yaml restart otel-lgtm` (README): this says it's missing.
    wanted = {"vf-serve-absent", "vf-pipeline-absent", "vf-api-5xx", "vf-world-behind",
              "vf-replay-diverged", "vf-pg-disk-low", "vf-dex-down", "vf-serve-restarts",
              "vf-serve-start-corrupt"}
    if not wanted <= set(rules):
        fail("otel-lgtm: the rules aren't all provisioned (rules: %s, status %s); a rule new in "
             "the repo loads after `docker compose -f deploy/compose.yaml restart otel-lgtm` "
             "(README)" % (sorted(rules), status))
    elif {rules[u] for u in wanted} != {folders[0]}:
        fail("otel-lgtm: the rules are in folder(s) %s, not the dashboards' %s"
             % (sorted({rules[u] for u in wanted}), folders[0]))
    else:
        ok("otel-lgtm: the nine rules are provisioned in the same folder (vf-serve-absent, "
           "vf-pipeline-absent, vf-api-5xx, vf-world-behind, vf-replay-diverged, "
           "vf-pg-disk-low, vf-dex-down, vf-serve-restarts, vf-serve-start-corrupt); they "
           "notify no one")


def main():
    if not os.path.isfile("deploy/compose.yaml"):
        print("error: run from the repository root; could not check the stack", file=sys.stderr)
        return 2
    print("dex config: " + ("config.ci.yaml (CI, password grant on)" if CI_CONFIG else "config.yaml (local)"))
    check_compose()
    check_postgres()
    kids = check_dex()
    check_dex_store(kids)
    check_dex_grpc()
    check_container_view(kids)
    check_otel()
    check_collector()
    if failures:
        print("error: %d stack check(s) failed" % len(failures), file=sys.stderr)
        return 1
    print("ok: the local stack is healthy: postgres, dex (issuer %s, host and container; its Postgres store; gRPC on 127.0.0.1:5557), the collector and otel-lgtm" % ISSUER)
    return 0


if __name__ == "__main__":
    sys.exit(main())
