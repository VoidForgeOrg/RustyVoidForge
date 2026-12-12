# Voidforge Technical Plan: Iteration 2

Dec 12, 2026 · @Tomáš Grbálik

Iteration 2 lets invited players register and log in through the existing web app, and checks whether our telemetry can diagnose real problems, then closes the gaps it finds. Deployment (environments, CI/CD, release versioning, hosting) is left for a later plan.

## Overview

Phases 0 to 5 delivered the MVP on a local stack: the engine, Postgres persistence, dex login, the API, the server-rendered web app, images built in CI, nightly runs and a backup drill. Iteration 2 adds two things, built strictly one after the other:

| # | Workstream | Outcome |
| --- | --- | --- |
| 1 | Registration and login | The existing web UI gains a short public landing page that explains the game, and a registration page. An invited person enters the invite secret, an email address, a username and a password, then logs in through dex with the email and password |
| 2 | Telemetry | Version info on every binary and trace, an evaluation of whether today's logs, metrics and traces can diagnose a problem, a cleanup of noisy logs, dashboards for the local Grafana, and the packages that close the gaps it finds |

Everything runs and is proven on the local stack and in CI, so this plan needs no accounts, hosts or setup from the owner.

The same rules as iteration 1 apply ([Agent factory rules](Voidforge%20Technical%20Plan.md#agent-factory-rules)): the game design and architectural design win over this plan, one package is one pull request, and the team closes its own gates.

Out of scope: deployment and everything it needs (the cd repo, environments, image publishing, releases and their version names, Cloudflare, OpenTofu, Grafana Cloud, Dockhand, backups to R2), the CLI and AI players, load generation, upstream logins (GitHub, Google), gameplay changes, a second universe and horizontal scaling.

## Decisions

Nine choices shape the iteration, all agreed with the owner.

| # | Decision | Baseline | Main alternative | Status |
| --- | --- | --- | --- | --- |
| 1 | Build order | Linear: registration first, then telemetry | Telemetry first | Agreed |
| 2 | Web UI | The existing `voidforge-web`, extended with a registration page and an unauthenticated landing page that says briefly what Voidforge is, both replaced after the pre-alpha. Open PR #59 stays open and out of this plan | A static app | Agreed |
| 3 | Identity store | dex's own password database, in Postgres storage instead of memory: no new service. Players log in with their email address. The static test users (`staticPasswords`, whose passwords are public in this repo) stay in the local and CI configs only | lldap behind dex's LDAP connector, for username logins | Agreed for the pre-alpha |
| 4 | Registration | `POST /register` on the API checks the invite secret, bcrypt-hashes the password and creates the user through dex's gRPC API (`CreatePassword`). The first login then creates the player account as today. dex keys users by email only, so the API checks username uniqueness itself; the race this leaves is accepted at this scale | Registration inside the web app, calling dex itself | Agreed |
| 5 | Invite gate | One high-entropy invite secret per environment, from config, entered in a text box or passed as a query parameter on the registration page | Single-use invite codes stored in Postgres | Agreed |
| 6 | Registration abuse limits | The invite is checked first, in constant time, before any hashing or call to dex. A global cap on `/register` (a few a minute, from config) bounds the bcrypt work and user creation. Passwords are at most 72 bytes, bcrypt's limit. Per-IP limits wait for deployment, where the client's address is known | A per-IP limiter in the API, which behind the web sees one address for everyone | Agreed |
| 7 | dex's gRPC API | It has no authentication of its own, so on the local stack it is published on 127.0.0.1 only, for the cargo-run server. When hosted, it sits on a network shared only by dex and `voidforge-server` (the deployment plan). The password grant stays off outside CI | Mutual TLS on the gRPC API | Agreed |
| 8 | Telemetry | An evaluation comes first: a written report with no code that checks today's signals against failure scenarios on the local stack. Its gap list sets the later packages. Logs join traces and metrics over OTLP (today they go to stderr, and as span events inside traces) | Build first, evaluate afterwards | Agreed |
| 9 | Version info | Each binary embeds its build identity: branch and build number plus the commit (main.482 at a1b2c3d), set through `voidforge-telemetry` so the web needs no store dependency. An optional release name is read at runtime from `VOIDFORGE_RELEASE`, ready for the deployment plan. `/version` on the server and the web reports build, commit and release, and every trace carries them as resource attributes (`service.version` is the release when set, else the build). The engine build recorded in the log stays as it is | Leave version info for the deployment plan | Agreed |

Decisions 3 to 6 are for the pre-alpha. dex's password database needs no new service and stores only bcrypt hashes, and every existing login flow keeps working. Its catch is that the login identifier is the email address, with the username kept beside it as a claim. Before a real launch, identity is revisited with Google and GitHub logins, which in dex are connector configuration.

Decision 4 changes an iteration 1 principle. The Auth section says "The API never sees a password". With `/register`, the password passes through `voidforge-web` and the API in transit, once, to be hashed and handed to dex, and neither stores nor logs it. The Auth section must say so before the package lands (P6.0).

## Phases

Two phases continue the numbering from iteration 1, in a straight line: one package at a time, the second phase only after the first gate closes. Phase 6 starts once Phase 5 is fully done. Each package is one pull request in this repository. A new dependency gets its decision-log row and its `deny.toml` entries in the package that adds it, as in iteration 1. Done-when checks are run by agents: the smoke walk (the e2e job's web walk, extended in P6.4) is the standard proof that a person can register and play.

### Phase 6: Registration and login, on the local stack (workstream 1)

| ID | Package | Done when |
| --- | --- | --- |
| P6.0 | Docs: the Auth section's change for Decision 4 (the password passes through the web and the API in transit); `/register` in the architectural design's endpoint table; iteration 1's Decision 6 and its in-memory dex marked Changed, pointing here | Merged, with a decision-log entry |
| P6.1 | dex as the user store: Postgres storage in its own database, created idempotently so existing local volumes get it too; the gRPC API published on 127.0.0.1 only, for the cargo-run server; the static test users stay in the local and CI configs | The e2e scenario and the smoke walk still pass, a user created through gRPC survives a dex restart, and the gRPC port answers on 127.0.0.1 and nowhere else |
| P6.2 | dex client in the server: a gRPC client (tonic and prost) and bcrypt hashing, behind one small module | An integration test creates a user through gRPC who then logs in through dex |
| P6.3 | `POST /register` per Decisions 4 to 6: invite first in constant time, validation (email, username, password of at most 72 bytes), username uniqueness, the global cap, 403 for a wrong invite and 409 for a taken email or username | `/openapi.json` covers it, a registered user logs in, the cap answers 429, and a test proves neither the password nor the invite reaches a log or a span |
| P6.4 | Registration page in `voidforge-web`: invite (prefilled from the query string), email, username and password, then on to login; the smoke walk gains a registration step | The smoke walk registers a new user, logs in and plays one loop, and the web's own no-password, no-invite log test passes |
| P6.5 | Landing page: the logged-out Home explains in a few short paragraphs what Voidforge is and how to start, with links to register and log in. It keeps its `/rules` read (D-059). It is replaced after the pre-alpha | The smoke walk starts there and follows its links |

Gate: on the local stack and in CI, an invited person registers from the web page, logs in and plays. Without the invite, registration is refused. A logged-out visitor lands on the landing page and finds the way to register.

### Phase 7: Telemetry (workstream 2)

P7.2's report ([Telemetry Evaluation](Telemetry%20Evaluation.md)) rewrote the packages after it from its gap list. They land in order, P7.3 to P7.6e. Its two deployment gaps (a restart policy for serve, and the deployment's database health and disk alerting) are recorded for the deployment plan.

| ID | Package | Done when |
| --- | --- | --- |
| P7.1 | Version info per Decision 9: the build identity embedded through `voidforge-telemetry`, `VOIDFORGE_RELEASE` read at runtime, `/version` on the server and the web, the telemetry resource attributes, and OCI labels on both images | `/version` on an image built in CI reports the commit in its OCI label, the release when the variable is set, and the local Grafana shows the build on every trace |
| P7.2 | Evaluation, a written report with no code: for each diagnosis scenario on the local stack, what today's traces (with their span events), metrics and stderr logs show, and what is missing. Scenarios: a crash or restart loop, a slow or stuck engine step, rising event lag, one player's failing command, login or registration failures, a slow or full database, divergence after recovery. It also audits log noise: lines that help no scenario are cut or moved to debug, and every kept line is short and carries the facts needed (what happened, to which player, command or step, and the error) | The report, its gap list and its list of log lines to cut or reword are merged, and the owner agrees both lists |
| P7.3 | Logs over OTLP beside traces and metrics, with trace IDs on every line, and the failures that today leave nothing in Grafana ([Telemetry Evaluation](Telemetry%20Evaluation.md) G0.1, G0.3, G1.1, G7.1, G2.3): a rate-limited WARN when export fails, the HTTP/2 preface check on OTLP 4317, `service.instance.id` per process, the `serve` span's lifetime fixed so every exit after the lock exports it (the lock watch holds a span clone that `Held::drop` forgets) with recovery's error on it, and a bounded flush of traces, metrics and logs before every fatal exit (4 and 6 at least; D-077), timed so a dead collector can't hold the exit | A command's log lines show under its trace in the local Grafana. Restaged with the report's recipes: scenario 0's stop shows the export WARN in Loki, scenario 1 i shows one series per start, scenarios 1 iv, 2 (b) and 7's `tail` each show their fatal error in Grafana (7: an error `serve` trace naming the record), as does a start whose bind fails, a stopped collector delays no exit beyond the bound, and check_otel fails against a paused otel-lgtm. D-065's fence holds by test: before the flush, the host has stopped appending and the lock-loss ERROR is logged, the flush writes nothing to the database, and a mutant that appends during the flush fails |
| P7.4 | Log hygiene: every line on the report's log-cut list cut, moved to debug or reworded to its one field convention (a fixed message, `outcome`, `player` as the player ID, `command`/`route`/`step`, a checked `error`), plus its missing lines: an unclean last stop, a full universe, the invite flood, the cause of a refused database connect, and the lock watch telling a frozen serve (its own monotonic gap) from a silent Postgres | Every listed line is gone or reworded, each with a test. A privacy scan of a bot run's logs finds no secret or personal data, with a positive control. Restaged, scenario 6's `conn2` says `too many clients already`, scenario 1 iii says the last stop was unclean, and scenario 2 (b) says serve wasn't running, while scenario 1 iv says Postgres didn't answer |
| P7.5 | Dashboards as code for the local Grafana (otel-lgtm), provisioned from files in the repo, shaped by P7.2's scenarios: the telemetry pipeline's own health (absence, not flat lines), the engine and host (inbox depth, event lag, step and append latency, append rate, snapshot age), the API, and registration and login. Each P7.6 package adds its own panels | `just up` shows every dashboard with live data from a bot run, and the restaged scenario 0 stop shows as missing data, not as a stalled engine |
| P7.6a | API and registration signals (G3.3, G4.1, G4.2, G5.1 to G5.3, carries N2 and I1): `http.server.request.duration` by route and status, `error.code` and the player ID on `api.request`, refusal counters for the API and for registration by code (including `dex_timeout` and `dex_unknown`), and the web's logins by outcome. Fixed labels only | Restaged: scenario 4's refused requests are found in Grafana by player and code, scenario 5's invite flood shows as an `invalid_invite` rate and its dex pause as `dex_timeout`, and scenario 3 at 1% CPU shows the 503 rate on a panel |
| P7.6b | Host progress and timing (G2.1, G3.1, G3.2, G3.4, G6.2): how far the world is behind the wall clock, an event lag that keeps brief excursions, a turn duration histogram, process CPU and throttling, and histogram boundaries between 1 and 30 s | Restaged: scenario 3 at 1% CPU shows the world falling behind, the lag's excursion and the CPU throttled, scenario 2's lock shows the world falling behind and the stuck turn while it lasts, and scenario 6's slow append reads within one bucket of its span's duration |
| P7.6c | Database calls and pools (G6.1, G6.3): spans for the account lookup and for the append's acquire, statements and commit (operation and summary, never values), and each pool's in-use, idle, waiting and acquire time | Restaged scenario 6 `slow`: the account lookup and the append's phases show as their own spans, and the pool's waiting count rises in the local Grafana |
| P7.6d | Postgres and dex in the local stack (G6.5, G6.6, carries I1 and N1): Postgres connections, database size and free space in Grafana, a healthcheck that a full disk or connection table fails, and dex's ERROR lines in Loki with every email and username dropped at the collector | Restaged: scenario 6's full connection table and filling disk show on a panel before anything fails and turn the healthcheck unhealthy, and scenario 5's dex storage failure shows dex's cause in Loki next to serve's 500, with a scan of the shipped dex lines finding no email or username (positive control) |
| P7.6e | Replay verification (G7.2, G7.3): the `replay` span records DIVERGED or REFUSED with the seq, and a scheduled replay run exports its result and last success time | Restaged scenario 7 `old`: the divergence shows in Grafana from a scheduled run, with no person running replay |

Gate: every scenario in P7.2's report, staged on the local stack, is diagnosed from the local Grafana's dashboards, traces and logs alone.
