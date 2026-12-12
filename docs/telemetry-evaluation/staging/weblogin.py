#!/usr/bin/env python3
"""P7.2 scenario 5's web probes, over HTTP as web-login.py does: one login attempt through the web
app on localhost:8081 and dex's password form. Usage: weblogin.py <email> <password> [replay]
Prints one line: the step reached and the status. With `replay`, a successful callback URL is sent
a second time (a replayed callback)."""
import http.cookiejar, re, sys, urllib.error, urllib.parse, urllib.request

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **k):
        return None

def opener():
    return urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()), NoRedirect())

def go(op, url, data=None):
    try:
        r = op.open(urllib.request.Request(url, data=data), timeout=15)
        return r.status, r.headers.get("Location"), r.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as e:
        return e.code, e.headers.get("Location"), e.read().decode("utf-8", "replace")
    except Exception as e:
        return 0, None, repr(e)

email, password = sys.argv[1], sys.argv[2]
web, dex = opener(), opener()
s, loc, _ = go(web, "http://localhost:8081/login")
if s not in (302, 303) or not loc:
    sys.exit(print(f"web /login: {s} {loc}"))
for _ in range(5):  # follow dex's own redirects to its password form
    s, nxt, body = go(dex, urllib.parse.urljoin("http://localhost:5556/", loc))
    if nxt:
        loc = nxt
        continue
    break
form = re.search(r'<form[^>]*action="([^"]+)"', body or "")
if s != 200 or not form:
    sys.exit(print(f"dex form: {s} {(body or '')[:120]!r}"))
action = urllib.parse.urljoin(urllib.parse.urljoin("http://localhost:5556/", loc), form.group(1).replace("&amp;", "&"))
s, loc, body = go(dex, action, urllib.parse.urlencode({"login": email, "password": password}).encode())
for _ in range(5):
    if loc and loc.startswith("http://localhost:8081/"):
        break
    if not loc:
        err = re.search(r'(Invalid[^<]{0,60}|incorrect[^<]{0,60})', body or "", re.I)
        sys.exit(print(f"dex login: {s} {err.group(1) if err else (body or '')[:80]!r}"))
    s, loc, body = go(dex, urllib.parse.urljoin("http://localhost:5556/", loc))
s, loc2, body = go(web, loc)
print(f"web callback: {s} -> {loc2}")
if len(sys.argv) > 3:
    s, loc3, body = go(web, loc)
    print(f"replayed callback: {s} -> {loc3} {re.sub(r'<[^>]+>', ' ', body or '')[:120].split()!r}")
