# Telemetry Evaluation (P7.2)

Dec 12, 2026 · dev-qa (author), at main `c618ca0`

**The question:** if one of seven realistic failures happens on the local stack, can someone diagnose it from today's traces, metrics and logs? Where they can't, what's missing? This report answers both by staging every failure from outside the binaries. It ends with three lists for the owner: the **gaps**, the **log lines to cut or reword**, and the **rewritten packages P7.3 to P7.6**.

## Summary

- **Every staged failure but two was noticed by somebody, rarely by Grafana alone, and nothing fires on its own.** The two that nobody notices: a damaged record before the newest snapshot (s7 `old`, found only when someone runs replay), and a full connection table under a running serve (s6 ii-a, only in Postgres's own log). The operator today (Grafana plus stderr, exit codes and the containers' logs) fully diagnoses most failures that end in one of serve's own ERROR lines. The exception is a whole-process stall (s2 b): its exit-6 line reads the same as a silent Postgres. Grafana alone fully diagnoses only four, and only when someone already knows what to query: a failed start (s1 i, ii), a full disk (s6 iii), and a player's refused commands when the player's ID is known (s4). The table at the end of section 3 has every variant.
- **Grafana misleads in three places:**
  - **a dead pipeline or a dead serve looks like a stalled engine:** Prometheus's 5-minute lookback draws flat lines, not gaps (s0, s2);
  - **event lag reads 0 while players get 503s** for "catching up" (s3). The gauge is a point read sampled every 10 s, so a lag spike a few seconds long falls between samples (dev-build's reading of the code; consistent with it, not observed);
  - **the append p99 reads 2.4 s for a real 1.0 s**, and pins at 10 s beyond that (bucket edges, s6).
- **Failures that skip the telemetry flush leave nothing in Grafana:**
  - a SIGKILL;
  - a lost lock (exit 6, by design);
  - **a recovery that finds divergence (exit 4)**: its error line isn't inside the `serve` span, and no `serve` trace reaches Tempo at all (s7). dev-build traced the cause to the `serve` span's lifetime: it hits every exit after the lock is taken that doesn't release the lock (G7.1).

  **Decided by the lead (G2.3, D-077):** P7.3 adds a bounded flush of traces, metrics and logs before every fatal exit (4 and 6 at least). Its time bound means a dead collector can't hold the exit.
- **The pieces that do work:**
  - error `serve` spans name the cause of a failed start (s1);
  - the `host.command` span carries the player, the command type and the outcome (s4);
  - serve's own ERROR lines name dex timeouts, a full disk and divergence precisely (s5, s6, s7).
- **Logs are quiet:** serve writes about 1.5 lines a minute under 8 bots. **The missing lines matter more than the noise.** The noise that exists is mostly from dependencies (sqlx), plus each fatal error printed twice.
- **Privacy holds.** A scan by effect of 68 captured stderr files found no invite, password, token or email (positive controls hit). The one leak risk is **dex's own logs**: its login lines carry the email and username (carry N1).

**The gap list has 31 gaps (G0.1 to G7.3), two of which fold into others, plus the 5 carries.** They fold into P7.3 (logs over OTLP, and failures that reach Grafana), P7.4 (log hygiene), P7.5 (dashboards), and five named P7.6 packages. Two gaps are recorded for the deployment plan, outside iteration 2.

**One decision for the owner** beyond agreeing both lists (G2.3's flush is the lead's engineering decision, recorded in D-077): whether P7.5 also provisions a few **alert rules** (pipeline absence, event lag, 5xx rate). The Phase 7 gate needs only dashboards, traces and logs. But in every scenario, nothing tells anyone that something is wrong until a person looks.

## Contents

1. [Method](#1-method)
2. [The stack and the baseline](#2-the-stack-and-the-baseline)
3. [Scenarios 0 to 7](#3-scenarios)
4. [The carries](#4-the-carries)
5. [The gap list](#5-the-gap-list)
6. [The log audit and the log-cut list](#6-the-log-audit)
7. [Packages P7.3 to P7.6](#7-packages-p73-to-p76)
8. [Appendix: queries and evidence](#appendix-queries-and-evidence)

## 1. Method

**Diagnosable** (R1's D-1, the lead's ruling). From the allowed sources alone, and starting without the answer, a responder names:

- (a) that something is wrong;
- (b) the component;
- (c) the cause class (for example "dex unreachable", "lock wait", "CPU starved", "process restarted");
- (d) the scope: which player, command or step, or "all";
- (e) when it started and ended.

The verdict is **diagnosable** for a–e, **partly** for (a) plus some of b–e (naming which are missing), and **not** when not even (a) is there. Beside each verdict, the report says whether **a signal fires on its own**. Today, none does: there are no alerts.

**Two columns per scenario:**

- **Operator today:** Grafana (Tempo and Prometheus), the stderr of our processes, exit codes, and `docker logs` of dex and Postgres. A verdict that depends on dex's or Postgres's logs says so.
- **Grafana alone:** the Phase 7 gate's rule. Where a verdict changes between the columns, that change is P7.3's input. Loki is empty today: no logs are shipped.

**Not allowed:** psql into the universe, reading source code, and knowing what was staged.

**Prediction first, then a blind start (D-3):**

- Each scenario's expected signals were written in the slice's `proof/expectations.md` before it was staged.
- Each verdict was judged from a service name and a time window (for example "voidforge-server, 21:53–21:59Z"), then checked against the staging and the code.
- A wrong conclusion from the telemetry counts as a finding. Section 3 records where the predictions were wrong.
- R1 can judge a sample blind from the raw captures, listed in the appendix.

**Staging (R1's S-1, S-2, S-7):**

- Every failure is injected from outside the binaries: signals, `docker pause`/`stop`, psql locks and fills, a cgroup CPU quota, a TCP delay proxy, a small tmpfs, and tampering at rest.
- Every scenario has a recipe in [`docs/telemetry-evaluation/staging/`](telemetry-evaluation/staging/) that restages it at the pinned SHA on the scratch project `qa-p72`. Those recipes are the contract the Phase 7 gate restages.
- Nothing in `crates/` changed.
- Staging slips that turned out to be real failure modes are kept as variants and named.
- **Known limit (R1's review):** the recipes start serve detached (`setsid`), so they record its exit code only where the recipe waits on it (s1's supervisors, s6 `conn2`, s7). Elsewhere (s6 `disk`), the code is read from the code and says so. A restage that needs the code reads it from serve's last stderr line.
- **A guard:** `universe.sh up` refuses to start unless the database URL's port is the scratch container's published port (`p72_pg_guard` in `env.sh`), so a restage can't point serve at another stack's Postgres.

## 2. The stack and the baseline

**Stack:** compose project `qa-p72`, which is `deploy/compose.yaml` plus [`compose.qa-p72.override.yaml`](telemetry-evaluation/staging/compose.qa-p72.override.yaml):

- dex is built from the CI config and tagged `qa-p72-dex:ci`;
- Postgres, otel-lgtm 0.36.0 (Grafana, Tempo, Prometheus, Loki), all on loopback;
- release binaries of `c618ca0` in their own target directory, run as host processes with `OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318` and `VOIDFORGE_RELEASE=p72-eval`;
- scenario 1 also runs the server image `qa-p72-server:ci` under compose;
- databases are `qa_p72_*` only.

The owner's `voidforge` project, its volumes and `voidforge-dex:local` were never touched (owner-before and owner-after are in the slice's PROOF.md).

**Bring it up, from a checkout of the pinned SHA:**

```sh
. docs/telemetry-evaluation/staging/env.sh   # needs P72_LOGS=<an evidence directory>
$P72_COMPOSE config >/dev/null               # S-7: the project is qa-p72, the dex image qa-p72-dex:ci
$P72_COMPOSE up -d --build --wait
CARGO_TARGET_DIR=~/.cache/dev-qa-p72-target cargo build --release --locked
docker build -f dockerfiles/Dockerfile --target server -t qa-p72-server:ci .   # scenario 1 only
```

**Tear it down:**

```sh
$P72_COMPOSE down --volumes
docker image rm qa-p72-dex:ci qa-p72-server:ci
rm -rf ~/.cache/dev-qa-p72-target
```

**Load:** `universe.sh up <name>` seeds a fresh v0-fast universe and serves it. `universe.sh load <name> <minutes> <seed>` runs the nightly's 8-bot sim against it, and each scenario records its seed.

**Baseline** (10 min, 8 bots, seed 7201; `proof/s-baseline`):

| Signal | Normal value |
| --- | --- |
| step p99 | ~0.1 ms |
| append p99 | 5–24 ms |
| event lag | 0 |
| inbox depth | 0 |
| snapshot age | 16–270 s |
| commands | 1,741 valid and ~900 refused; 20,401 reads |
| serve's stderr | 16 lines in 10 min: startup, 8 × "player joined", the clean stop |

**What exists at all:**

- **Prometheus:** only five host series:
  - `voidforge_host_{append,step}_duration_seconds`;
  - `voidforge_host_event_lag_milliseconds`;
  - `voidforge_host_inbox_depth`;
  - `voidforge_host_snapshot_age_seconds`;
  - plus the collector's own `otelcol_*` and `target_info`, and `voidforge_leaderboard_failures` after a first failure.

  There are no HTTP, refusal, process, pool or database metrics.
- **Tempo:** every request's `api.request` span, the host's `host.turn`/`host.keys`/`host.append`/`host.command` spans, the web's spans, and one long `serve` span per process. That span is exported only when the process exits.
- **Loki:** empty.
- **Log level:** fixed at INFO for every binary, with no per-target filter, so dependency INFO lines reach stderr (telemetry `Quieting`, `crates/voidforge-telemetry/src/lib.rs:271-298`).

**Instrument facts every query below depends on:**

- Tempo's search sees a trace about 30–60 s after ingest; a lookup by trace ID is immediate. An empty first search is the instrument, not a finding.
- `http.response.status_code` is exported as a **string**, so `>= 400` silently matches nothing; use `=~ "4.."`.
- Tempo refuses to return a trace over 5 MB. The bots' one-trace-per-run shape hits that, so count with TraceQL metrics (`count_over_time`) instead.
- Prometheus's 5-minute lookback repeats the last sample, so missing data draws a **flat line**. Read gaps with `absent_over_time`, or with the collector's `otelcol_process_uptime_total`.
- A histogram quantile interpolates inside its bucket. Before quoting one, read one span's duration.

## 3. Scenarios

Each scenario below gives:

- its recipe;
- the evidence: the query or the line seen;
- the two verdict columns;
- the gaps it feeds (section 5).

Times are UTC on Dec 12, 2026. The raw captures are in the slice's `proof/<scenario>/`.

### Scenario 0: the telemetry pipeline itself fails

Every other verdict depends on the pipeline working, so it comes first (R1's S-5).

**Recipe:** [`s0-pipeline.sh`](telemetry-evaluation/staging/s0-pipeline.sh). Universe `s0`, 8 bots, seed 7300.
- otel-lgtm is paused 21:25:27–21:27:13 (`docker pause`);
- then stopped 21:28:43–21:30:18 (`docker stop`, `docker start`);
- during each fault, a bare connect to 4317 and a real OTLP/HTTP POST are probed.

**Undo:** `universe.sh down s0`.

**Evidence:**
- **Players:** unaffected (the sim passed, 1,362 accepted).
- **serve's stderr:** **not one line** about the exporter failing, during the pause or the stop.
- **Probes, during the pause:** the bare connect to 4317 succeeds (Docker's userland proxy accepts with nothing answering behind it), while the POST to 4318 and Grafana hang until timeout. This is carry **N-pre** reproduced.
- **Pause, after the fact: invisible.** The SDK held its exports and delivered them after the unpause, with their own timestamps.
- **Stop:** about 1.5 minutes of spans are **lost**. `{name="api.request"} | count_over_time()` at a 30 s step reads 496, 0, 0, 550.
  - `sum(voidforge_host_step_duration_seconds_count)` holds flat at 1,560 from 21:29:00 to 21:30:00, then jumps.
  - So **the dead pipeline draws exactly what a stalled engine draws.**
  - Only `otelcol_process_uptime_total` tells them apart: it freezes through a pause and resets after a stop.

| | Operator today | Grafana alone |
| --- | --- | --- |
| (a) | Only while it lasts (Grafana hangs or refuses). Nothing on stderr. | The stop: flat lines and zero spans. The pause: nothing. |
| (b) | Only via `docker ps` uptime. Taken naively, the flat lines blame the engine: **wrong**. | Only via `otelcol_process_uptime_total`, which nothing points to. |
| (c) | Stop: docker uptime. Pause: nothing after the fact. | Uptime reset vs freeze, for someone who knows to look. |
| (d) | All services. | All. |
| (e) | ~30 s resolution. | The same. |
| **Verdict** | **Partly** (a, d, e; b and c only with knowledge nothing surfaces) | **Partly** for the stop, and it misleads on (b). **Not** for the pause. |

**Prediction check:** I predicted "a gap in every metric". The lookback drew flat lines instead. I didn't predict that a pause loses nothing.

**Gaps:** G0.1, G0.2, G0.3.

### Scenario 1: a crash or restart loop

**Recipe:**
- [`s1-restart.sh`](telemetry-evaluation/staging/s1-restart.sh) for variants i, ii and iv: the server image under [`compose.s1.yaml`](telemetry-evaluation/staging/compose.s1.yaml) with `restart: on-failure`;
- [`s1-kill-host.sh`](telemetry-evaluation/staging/s1-kill-host.sh) for variant iii: a host `until` supervisor, because `docker kill` doesn't trigger a restart policy (Docker counts it as a user stop).

**The supervisor is the staging's, not the product's (S-4).** `deploy/compose.images.yaml` has no restart policy, so in the deployment a crash is a single exit, not a loop.

**Undo:** compose down for `qa-p72-s1`, then `universe.sh down s1`.

| Variant | Staged | stderr | Tempo | Prometheus |
| --- | --- | --- | --- | --- |
| i: the database is missing | 21:36:22–21:37:53 | 12 × `ERROR: database: … database "qa_p72_s1_missing" does not exist at line 1014`; RestartCount 12, exit 4 | 12 `serve` spans, status ERROR, the message as an event | nothing (the host never starts) |
| ii: the lock is held | 21:38:21–21:39:52 | 10 × `another serve already holds this universe`; exit 3 | 10 error `serve` spans | nothing |
| iii: SIGKILL under load | 21:45:24 | **nothing from the killed process**. The next start says only `recovered the universe … snapshot_seq=0 last_seq=325` | the killed process's `serve` span is **never exported** | the summed step counter dips 373 → 275 (the old series by lookback beside the new one) |
| iv: the lock's connection terminated | 21:48:22 | `ERROR … the universe's lock connection failed: … terminating connection due to administrator command …` | **no span**: exit 6 skips the flush by design (D-065, `lock_lost`, `serve.rs:396-399`) | the same dip |

Every fatal line in i, ii and iv is printed **twice**: the tracing ERROR, then an `eprintln` (`fail`, `serve.rs:293-300`).

| Variant | Operator today | Grafana alone |
| --- | --- | --- |
| i, ii | **Diagnosable:** docker "Restarting", the ERROR names the cause, the count, the times | **Diagnosable when queried** (`{name="serve" && status=error}`; the count of spans is the restart count). Nothing fires. |
| iii | **Partly:** (c) is only "killed" (137), not why. Without a supervisor, just a dead process. | **Partly to not:** (a) only by inference (a new `serve` trace, a counter dip); no error anywhere |
| iv | **Diagnosable:** the ERROR names the lost lock | **Not:** no span, no error. The restart looks like iii. |

**Prediction check:** confirmed, including that exit 6 and SIGKILL leave no span.

**Gaps:** G1.1–G1.4.

### Scenario 2: a slow or stuck engine step

**Recipe:** [`s2-stall.sh`](telemetry-evaluation/staging/s2-stall.sh). Universe `s2`, 8 bots, seed 7302.
- (a) a psql session holds `LOCK TABLE log_records IN ACCESS EXCLUSIVE MODE`, 21:55:23–21:56:23;
- (b) `SIGSTOP` on serve for 30 s, 21:57:53–21:58:23.

**Undo:** `universe.sh down s2`.

**Evidence, (a) the lock:**
- The bots die 10 s in (their client timeout), so the load ends there.
- `max(voidforge_host_inbox_depth)` goes 0 → 4, and `max(voidforge_host_event_lag_milliseconds)` rises 18 s → 58 s, both live.
- **The append histogram never shows it** (p99 ~5 ms).
- `{duration > 5s && resource.service.name="voidforge-server"}` finds a 59.4 s `host.turn` whose child **`host.keys`** (the idempotency-key lookup) took 59.411 s, with the event `slow statement`. `host.append` took 2 ms.
- On stderr, one sqlx WARN, printed **only after the lock was released**, with the whole multi-line SQL. It says "slow statement", never "lock".
- The only line anywhere that says *lock* is Postgres's autovacuum aside: `skipping analyze of "log_records" --- lock not available`.

**Evidence, (b) SIGSTOP:**
- Nothing is exported for 30 s.
- On SIGCONT, serve **exits 6 at once**: `the universe's lock connection didn't answer within 5 s …`. That's D-065's lock fence working as designed: any whole-process stall over 5 s ends serve.
- Afterwards, event lag holds at 6.25 s by lookback, so **a dead serve shows a constant, non-zero lag**.

| | Operator today | Grafana alone |
| --- | --- | --- |
| (a) a lock wait | **Partly:** a, b (`host.keys`), d (all), e. Not (c): "slow statement", never "lock". | **Partly:** a, b, d, e; not c. The span is found only after it ends. |
| (b) whole-process stall | **Partly:** a and e after the fact (the exit-6 ERROR), d all. **b and c are ambiguous:** `the universe's lock connection didn't answer within 5 s` is exactly what a Postgres pause or a network silence produces, so the line can't tell "serve was frozen" from "Postgres didn't answer". During the stall the gauges read healthy by lookback. | **Not:** nothing during it; afterwards, no error and a frozen lag that misleads. |

**Stuck vs slow (S-3):** the step itself was fine. The stall sat in a lookup that no metric covers: **a gap in coverage, not only in alerting.**

**Gaps:** G2.1, G2.3, G2.4, G2.5 (G2.2 folds into G3.1).

**Corrected at review (R1-1):** I first judged (b) "diagnosable after the fact". R1's blind read showed that only the staging timeline told the frozen process apart from a silent database. G2.5 is the line that would.

### Scenario 3: rising event lag

**Recipe:** [`s3-cpu.sh`](telemetry-evaluation/staging/s3-cpu.sh). serve runs in a user systemd scope, under 8 bots (seed 7303). Its CPU quota drops at +2:00 for 120 s:
- to 5%, 22:01:54–22:03:54;
- to 1% (`S3_QUOTA=1%`), 22:09:13–22:11:13.

**Undo:** `universe.sh down s3`.

**Evidence:**
- **5%:** append p99 rises 0.005 → 0.195 s, and the bots pass.
- **1%:** the bots get `503 unavailable: the game state is catching up` 5 s in and stop. Append p99 reaches 2.2 s.
- **In both, event lag and inbox depth stay 0 and stderr is silent.**
- **Why lag reads 0: consistent with the code, not observed** (dev-build, from `c618ca0`; it corrects my first hypothesis, that nothing was due, which the code contradicts).
  - A 503 "catching up" means the view's `valid_until` had passed (`api/mod.rs:276-289`, core `view.rs:279-281`). `valid_until` is a queue entry, so at that instant an entry was due, and lag was above 0 (`instruments.rs:62-67`, set after each turn).
  - But the gauge is a point read, observed once per metrics export (every 10 s, `voidforge-telemetry/src/lib.rs:356`), and the query takes the last sample, not the peak.
  - The run had one stale read before the bots quit (22:09:18), and the host catches up within seconds even at 1%. So the excursion was likely a few seconds long and fell between samples.
  - So "a stuck host shows a growing lag" (`instruments.rs:16-17`) holds for a host stuck longer than ~10–20 s, not for one that's slow per event.
  - To confirm: restage with the bots retrying instead of exiting, so the pressure (and the lag) lasts across several 10 s samples; or after G3.4, whose max-since-export keeps the spike. (`max_over_time` over today's point gauge only sees the samples, so it can't confirm a spike between them.)
  - The finding stands either way: lag reads 0 while players get 503s.

| | Operator today | Grafana alone |
| --- | --- | --- |
| 5% CPU (slow) | **Partly:** a (append ×40, if someone looks), b, e. Not c (no CPU metric), and d is unstated. | **Partly**, the same. |
| 1% CPU (players refused) | **Partly:** a only from the players' 503s (`{name="api.request" && span.http.response.status_code="503"}`); b the read path; not c. | **Partly**, and **the obvious metric (lag = 0) misleads**. |

**Prediction check:** wrong. I predicted that lag would rise. In the samples it didn't, and that's the finding: brief lag excursions are invisible to a 10 s point gauge (G3.4).

**Gaps:** G3.1, G3.2, G3.3.

### Scenario 4: one player's failing commands

**Recipe:** [`s4-player.sh`](telemetry-evaluation/staging/s4-player.sh). Universe `s4` seeded for 9 players, 8 bots, seed 7304. A test player `p72eve` joins, then sends 40 refused commands, 22:20:00–22:22:01: 8 each of foreign planet, unknown planet, malformed body, invalid idempotency key, and junk token.
- **Variant (a), a staging slip kept as a real case:** with 8 homeworlds for 8 bots, eve can't join. Every one of her requests answers `422 no_free_homeworld`.

**Undo:** `universe.sh down s4`.

**Evidence:**
- **Eve** saw clear codes (`not_owner`, `unknown_planet`, `malformed_body`, `invalid_idempotency_key`, `invalid_token`).
- **stderr:** nothing for any of the 81 refusals.
- **Metrics:** none.
- **Tempo, refusals that reach the host:** `{name="host.command" && span.player="<eve>"} | count_over_time() by (span.outcome, span.command.type)` gives exactly 8 `not_owner` and 8 `unknown_planet`. **Those are findable by player and cause.**
- **Tempo, refusals before the host** (400 malformed, 400 bad key, 401): `api.request` spans with route and status only, **with no player and no code**. They're mixed into the background's 113 × 400.
- **Variant (a):** eve's 32 × 422 sat among 319 of the bots' 422s, with nothing to tell them apart.
- **Background:** normal play refuses ~10% of commands. A failing player isn't an anomaly by count, so an operator needs the player's ID first.

| | Operator today | Grafana alone |
| --- | --- | --- |
| Refusals at the host | **Diagnosable given the player ID** (the outcome, the command type, the times); without it, lost in the background | The same |
| Refusals at the API (400/401) | **Partly:** a, e as a status count; c only the status class; **d not** (no player) | The same |
| (a) can't join | **Partly:** 422s with no player and no code; nothing says "the universe is full" | The same |

**Not a gap:** logging every refused command at INFO would be noise. The span plus a counter is the right place.

**Gaps:** G4.1–G4.3.

### Scenario 5: login and registration failures

**Recipe:**
- [`s5-login.sh`](telemetry-evaluation/staging/s5-login.sh) with [`weblogin.py`](telemetry-evaluation/staging/weblogin.py), 22:25–22:32. serve with the test invite, the web on :8081, 8 bots (seed 7305), and dex paused around the "dex down" steps.
- [`s5-i1.sh`](telemetry-evaluation/staging/s5-i1.sh), at 23:01:36, for carry I1. A `NOT VALID CHECK (false)` on the scratch dex database's `password` table makes dex fail its own storage write while it stays up.

**Undo:** kill the web, `universe.sh down s5`, and `docker unpause qa-p72-dex-1` if a step failed mid-pause.

**Test values only.** dex's logs in this window carry the test emails, so they are quoted here with identities removed.

| Step | Player saw | serve / web stderr | dex's log | Tempo |
| --- | --- | --- | --- | --- |
| 20 × wrong invite | 403 `invalid_invite` | **nothing** (DEBUG only, `register.rs:445`) | nothing | 20 × 403 on /register, no code |
| 6 fast registrations (cap 6/min, burst 3) | 3 × 201, 3 × 429 | INFO ×2 per creation; **one** WARN `registration over the global cap` | — | 429 spans |
| A static user's email | 409 `email_taken` | WARN `dex did not create a login error=the email already has a login` | ERROR, cause named | 409 span |
| dex paused at create | 500 `internal` ("…try logging in first") | WARN `dex did not answer in time` + ERROR `registration failed cause="dex did not answer in time"` | nothing (paused) | 500 span, no code |
| The same username, 15 s after the unpause | 503 "may still be in progress" | INFO `…the username's registration may be in flight` | — | its own trace |
| dex fails its storage (I1) | 500 `internal` | WARN `…dex did not create the login: Unknown error` + ERROR `registration failed` | ERROR `failed to create password … violates check constraint`, **at the same millisecond**, with no email | 500 span |
| Web login, dex paused | the browser times out at dex | web INFO `a login started`, then nothing | nothing | `web.login` only |
| Web login, wrong password | dex's error page | **nothing** (the user never returns to the web) | ERROR `failed login attempt … user=<the email>` | nothing |
| A replayed login callback | 400 "Login failed …" | WARN `a login callback was refused … reason=UnknownAttempt` | INFO `login successful … username=… email=…` | web spans; the WARN is an event on `web.callback` |

| Failure | Operator today (dex's logs counted) | Grafana alone |
| --- | --- | --- |
| Invite flood | **Partly:** a, e as a 403 count; not c, not d | **Partly** |
| The cap | **Diagnosable** (the WARN, once a minute, with a count) | **Partly** (429s, no code) |
| Static email | **Diagnosable** | **Partly** (409, no code) |
| dex down at create | **Diagnosable** (the ERROR names dex timing out) | **Partly** (a 500 with no cause) |
| dex storage failure (I1) | **Diagnosable only with dex's log**; partly without it (not c) | **Partly** |
| Half-done retry | **Partly:** nothing links the 503 to the earlier 500 except route and time | **Partly** |
| Web login, dex down | **Partly** (dex's state, or the registration ERROR at the same time) | **Not** (a normal-looking `web.login`) |
| Web login, wrong password | **Partly, through dex's log only**, which carries the email | **Not** |
| Replayed callback | **Diagnosable** | **Partly** |

**Prediction check:** the static email didn't reach `Other("Unknown error")`. It maps to `Taken` by design (`dex/mod.rs:327-331`), so I1 was restaged with a storage failure (section 4).

**Gaps:** G5.1–G5.3. Also carries N2, I1, R1-1 and N1 (section 4).

### Scenario 6: a slow or full database

**Recipe:** [`s6-db.sh`](telemetry-evaluation/staging/s6-db.sh) `slow | slow2 | conn | conn2 | disk`, with [`delayproxy.py`](telemetry-evaluation/staging/delayproxy.py) and [`compose.s6.yaml`](telemetry-evaluation/staging/compose.s6.yaml). Each part drops its own database. `disk` also takes its project down with `--volumes`, on a trap if it fails.

**(i) Slow:** serve reaches Postgres through the delay proxy on 15432.
- `slow` (seed 7601): +0.2 s, 22:38:58–22:40:58.
- `slow2` (seed 7611): +2 s with live load, 22:44:41–22:46:41.
- The proxy adds exactly the delay: `SELECT 1` takes 0.3 ms, then 202 ms, then 2,002 ms.

**Evidence:**
- **The bots die within 2 s at +0.2 s**, with `503 … the game state is catching up`. Every authenticated read does an account lookup in Postgres, and the read model falls behind.
- **serve survives** +2 s. Its lock watch took ~4 s against its 5 s bound. Above ~+3 s it would exit 6: that's inferred, not staged.
- **Metrics:** the append rate falls ~4/s → ~0.1/s; event lag saw-tooths up to 8–17 s; inbox depth stays 0.
- **The append p99 reads "2.4 s" at +0.2 s for a real 1.008 s** (one span), and pins at 10 s at +2 s. That's a bucket artifact.
- **Tempo:** a `host.turn` of 8–10 s every ~10 s, each spent inside `host.append`.
- **stderr:** 59 sqlx WARNs in 2 min (baseline: 0):
  - `sqlx::pool::acquire: acquired connection, but time to acquire exceeded slow threshold` (8 in the same millisecond);
  - `sqlx::query: slow statement … summary="INSERT INTO log_records …"`, each followed by the whole multi-line SQL.

  The only line in our own words: `ERROR … the leaderboard build failed; the previous board stays error=the read model is behind a due event`.

**(ii) Connections exhausted:**
- `conn` (seed 7602): psql sessions take every slot of `max_connections` at 22:49:04, under load.
- `conn2` (seed 7612): serve is stopped first, the slots are filled, and serve is started at 22:54:05.

**Evidence:**
- **A running serve is untouched.** Its pools already hold their connections, and dex's do too.
- **A start with no free slot exits 4 after exactly 30 s**, with `ERROR … database: pool timed out while waiting for an open connection`, and an error `serve` span carries the same text.
- **The cause, `too many clients already`, appears only in Postgres's log.** sqlx retries the refused connect inside its acquire timeout and then reports only the timeout.
- **Postgres's healthcheck (`pg_isready`) stays healthy** while every new connection is refused.

**(iii) Disk full** (`disk`, seed 7603): a throwaway Postgres on a 128 MB tmpfs (project `qa-p72-s6`, port 25432); a filler table takes the space at 22:57:44.
- **Attempt 1 (64 MB), kept:** it was too small to seed. A WAL write failed, and Postgres **shut itself down for good**, because crash recovery needs the same disk.

**Evidence, 128 MB:**
- Within 2 s, players get `503 … the engine is not running`.
- serve's ERROR: `append failed; the host stops error=… could not extend file … No space left on device at line 637`. serve exits (code 6 by `serve.rs:583`; the recipe didn't capture it).
- **Tempo:** an error `host.turn` and an error `serve` span carry the cause. Unlike the lock loss, this exit-6 path flushes.
- Docker still reports Postgres **healthy**.

| Variant | Operator today | Grafana alone |
| --- | --- | --- |
| (i) slow | **Partly:** a, b (host → Postgres), d, e; c only half (slow-acquire plus slow-statement WARNs point at "Postgres or the network, not one lock", for someone who knows) | **Partly:** a, b, d, e; **not c** (a slow append looks the same whether it's a lock, the network or load) |
| (ii-a) running, slots full | **Not, from our telemetry** (Postgres's log names it) | **Not** |
| (ii-b) start, no slot | **Partly to diagnosable:** with Postgres's log, yes; serve's own "pool timed out" reads like slow or unreachable, not full | **Partly:** an error span whose cause is misleading |
| (iii) disk full | **Diagnosable** (serve's own ERROR) | **Diagnosable when queried**. **Nothing predicts it**: no metric shows the disk filling. |
| WAL path (attempt 1) | **Partly:** after the first error, every client sees "connection refused"; the cause is only in Postgres's log | **Partly to not** |

**Prediction check:**
- I predicted fast reads at +0.2 s; the account lookup made them slow too.
- I predicted "too many clients" in serve's error; sqlx hid it.
- I predicted that a lock wait and a slow network would read the same on stderr; they differ (slow acquire), but only to a reader who knows sqlx.

**Gaps:** G6.1–G6.6, and G3.1 again. **Operating limit, not a gap:** serve needs database round trips under ~3 s, or its lock fence stops it (D-065).

### Scenario 7: divergence after recovery

**Recipe:** [`s7-divergence.sh`](telemetry-evaluation/staging/s7-divergence.sh). Universe `s7` under 8 bots for 7 min (seed 7701), then SIGKILL, so a tail stays after the newest snapshot (snapshots 0, 1001 and 2001; head 2859). That becomes a template. Each variant is one copy, tampered at rest by one UPDATE whose `RETURNING` proves the plant took. Each copy then gets serve, and then `voidforge-replay postgres`.

**Undo:** every `qa_p72_s7*` database is dropped, by a trap too.

| Variant | serve | voidforge-replay | Tempo |
| --- | --- | --- | --- |
| control | up; `recovered … snapshot_seq=2001 last_seq=2859` | 0, verified | trace present |
| tail: record 2002's events emptied | **exit 4** `recovery failed: replay failed: record 2002 diverged: replay produced different events` | 1, `DIVERGED … events at seq 2002`, expected/found | **no `serve` trace (404)** |
| build: record 2002 from another build | **exit 4** `… record 2002 was written by build 0.0.9+p72tamper, not 0.1.0+c618ca023cb0` | 3, `REFUSED … build at seq 2002` | **404** |
| snaphash: snapshot 2001's hash column | **exit 4** `… column state_hash disagrees with its header` | 1, `DIVERGED … snapshot at seq 2001` | **404** |
| snappayload: one payload byte | **exit 4** `… the payload does not match the state hash` | 1 | **404** |
| old: record 2001, at the snapshot | **comes up as if nothing were wrong** | 1, `DIVERGED … events at seq 2001` | trace present, no error |

**Evidence:**
- Every serve and replay result matched dev-build's account of the code: recovery reads only the newest snapshot, and a record at or before it is caught only by replay.
- **The exit-4 recovery failures leave no `serve` trace in Tempo.** The lookups by trace ID were still 404 more than an hour later, while control's is 200. Unlike scenario 1 i's exit 4, the ERROR line carries no `serve{…}` span context.
  - **Root cause (dev-build, reproduced with a fake collector; `code-claims-check.md` in the slice):**
    - **The span is never closed.** The lock watch's in-flight `pg_sleep` query holds a clone of the `serve` span, because sqlx wraps every query stream in `in_current_span()`. On any return that doesn't release the lock, `Held::drop` forgets the watch future (`serve.rs:372-377`, by design, D-065), and the span clone with it. tracing-opentelemetry exports a span only when its last handle drops. With `forget` replaced by `drop` (a local experiment only), the trace exported.
    - **The ERROR isn't on the span:** `recover_universe` and `start` are spawned onto the server runtime without `.instrument(...)` (`serve.rs:485-487`, `:500`).
  - **The scope is wider than s7:** every return after the lock is taken that doesn't release it loses `serve` the same way. That covers a recovery failure, a signal while recovering, a `start` or bind failure (exit 4), a second signal while draining or stopping (exit 6), and the 10 s host-join timeout (exit 6). The full-disk exit (s6) releases the lock first, so it exports.
- **`voidforge-replay`'s own trace** is one `replay` span with **status unset and no event**. Its verdict exists only on stdout.
- **Nothing runs replay on its own.**

| | Operator today | Grafana alone |
| --- | --- | --- |
| tail, build, snaphash, snappayload | **Diagnosable:** exit 4; the ERROR names divergence vs another build vs a damaged snapshot, and the seq. When the damage happened isn't known. | **Not:** a serve that never appears |
| old | **Not:** nothing says anything is wrong until someone runs replay | **Not** |

**Prediction check:** I predicted an error `serve` span for every exit 4. There was none.

**Gaps:** G7.1–G7.3, and G1.2 again.

### The verdicts at a glance

| Scenario | Variant | Operator today | Grafana alone |
| --- | --- | --- | --- |
| 0 pipeline | stop | partly | partly (misleads) |
| | pause | partly | not |
| 1 restart | i database missing, ii lock held | diagnosable | diagnosable when queried |
| | iii SIGKILL | partly | partly to not |
| | iv lock lost | diagnosable | not |
| 2 stuck step | a lock wait | partly | partly |
| | b process stall | partly (serve or Postgres: ambiguous) | not |
| 3 lag | 5% CPU | partly | partly |
| | 1% CPU | partly | partly (lag misleads) |
| 4 one player | host refusals | diagnosable given the player ID | the same |
| | API refusals | partly | partly |
| | can't join | partly | partly |
| 5 login and registration | cap, static email, dex down at create, replayed callback | diagnosable | partly |
| | dex storage (I1) | diagnosable with dex's log | partly |
| | invite flood, half-done retry, login with dex down or a wrong password | partly | partly or not |
| 6 database | slow | partly | partly |
| | slots full (running) | not | not |
| | slots full (start) | partly | partly (misleads) |
| | disk full | diagnosable | diagnosable when queried; nothing predicts it |
| 7 divergence | refused at start | diagnosable | not |
| | before the newest snapshot | not | not |

## 4. The carries

| Carry | Evidence | Position |
| --- | --- | --- |
| **N-pre** (R1): check_otel's OTLP 4317 check is a bare connect (`deploy/verify_stack.py:370-374`) | s0: the bare connect succeeds against a **paused** collector. | Use the HTTP/2 preface-and-SETTINGS check that `verify_stack.py` already uses for dex's gRPC. **P7.3**, with a mutant: a paused otel-lgtm must fail it. G0.3. |
| **P6.3 QA N2:** invalid invites unbounded and DEBUG-only | s5: 20 wrong invites leave no line and no metric. | **R1's position stands:** a `voidforge.register.refusals` counter by `code` (invalid_invite, rate_limited, closed, email_taken, username_taken, in_flight, dex_unavailable, dex_timeout, dex_unknown), plus a once-a-minute WARN with a count (D-054's pattern, as the cap already does). Fixed labels only, never the invite. **P7.6a** (counter) and **P7.4** (WARN). |
| **P6.2 QA I1:** dex refusals read `Other("Unknown error")` | Restaged from outside (s5-i1): the player gets 500 and serve logs "Unknown error", while **dex's log names the cause at the same millisecond**, with no email in that line. The static email never was I1: it maps to `Taken` by design. | **I1 stays open, and is answered by dex's logs, not new serve labels.** serve can't name a dex-side `Unknown` more finely without matching dex's text, which P6.2 deliberately drops. So: (1) ship dex's **ERROR** lines to Loki with `user`/`email`/`username` dropped at the collector (**P7.6d**, under N1's condition); (2) count the outcome as `dex_unknown` on the refusal counter (**P7.6a**). R1's other safe labels are moot: P6.3's validation makes the cost bound and `TooLong` unreachable, and the static user is `Taken`. |
| **R1-1:** a registration correlator, since the dex user ID left the logs (D-047) | s5: a 500 at create (dex paused), then the retry's 503 "in flight". Two traces, nothing linking them but route and time. | **No keyed hash now.** At this traffic, route plus time link them unambiguously, and the player is told what to do. Revisit if registrations become concurrent enough that time stops telling them apart. Any correlator must stay off the subject and the email. |
| **Phase 6 gate QA N1:** dex's INFO login line logs the email and username | s5: confirmed, `login successful … username=… preferred_username=… email=…`; dex's failed-login ERROR also carries `user=<email>`. | **dex's stderr is never shipped as it is.** Either it stays out of OTLP, or the collector drops those attributes first, and a scan with a positive control proves it. We don't own dex's code, so its lines can't be reworded. Recorded on the log-cut list as a condition (D11), and in **P7.6d**'s done-when. |

## 5. The gap list

**Size:** S is under a day and one focused change; M is a new component or scrape.

**Every proposed attribute and label obeys D-047:**
- fixed labels, route templates, the player's UUIDv7, and checked error text;
- never the subject, an email, a username, an invite, a token, or a query string.

| ID | Scenario | What to add | Size | Package |
| --- | --- | --- | --- | --- |
| G0.1 | 0 | serve and web log a rate-limited WARN when OTLP export fails, and an INFO when it recovers | S | P7.3 |
| G0.2 | 0, 1, 2 | Make absence visible: a panel (and optionally an alert) on `absent_over_time` of serve's step counter or `target_info`, and on `otelcol_process_uptime_total` resets, so a dead serve or collector isn't read as a stalled engine | S | P7.5 |
| G0.3 | 0 (N-pre) | `check_otel` uses the HTTP/2 preface check on 4317 | S | P7.3 |
| G1.1 | 1 | `service.instance.id` (a per-process UUID) on the resource, so each start is its own series and restarts can be counted | S | P7.3 |
| G1.2 | 1, 7 | At recovery, when `last_seq > snapshot_seq`, a WARN "the last stop was unclean", with both seqs; the same as attributes on `serve` | S | P7.4 |
| G1.3 | 1 | Don't rely on the long `serve` span for liveness (it's exported at exit): covered by G0.2 | — | (G0.2) |
| G1.4 | 1 | A restart policy for serve in the deployment (`deploy/compose.images.yaml` has none) | S | deployment plan |
| G2.1 | 2 | A `voidforge.host.turn.duration` histogram, with the key lookup inside it, so a slow turn shows in Prometheus, not only in a span afterwards | S | P7.6b |
| G2.2 | 2 | A stall watchdog: **folded into G3.1**, on the expectation that `world.behind` rises live during a stuck turn. That metric doesn't exist yet, so P7.6b's done-when proves it with a restaged s2 (a) | — | (G3.1) |
| G2.3 | 2, 1, 7 | Exit 6 (the lock fence) skips the flush by design, and recovery's exit 4 leaves no trace, so neither reaches Grafana. **Decided by the lead (D-077):** a bounded flush of traces, metrics and logs before every fatal exit (4 and 6 at least), with a time bound so a dead collector can't hold the exit. The fence still holds: the host has stopped before the flush, and the flush only delays the exit. Without it, the Phase 7 gate couldn't pass s1 iv, s2 (b) or s7. The other exit-6 paths do flush today, but they lose `serve` to G7.1's span lifetime, so both fixes are needed | S | P7.3 |
| G2.5 | 2, 1 | The lock watch tells its two causes apart, from the monotonic time since its own last tick: "this process wasn't running for N s" when the gap far exceeds the bound, else "Postgres didn't answer within 5 s". Each is a fixed message with `elapsed_ms`, logged before the exit, so it reaches Loki through G2.3's flush. It stays inside D-065's fence | S | P7.4 |
| G2.4 | 2 | Panels for event lag and inbox depth, documented as "queued work", beside `world.behind` (G3.1). *Amended by D-082: event lag was retired; inbox depth stays, beside world behind* | S | P7.5 |
| G3.1 | 3, 2, 6 | `voidforge.host.world.behind`: wall-clock game time minus the read model's time (ms). (Built in P7.6b against what a read needs instead, now minus the published world's first due event, since a quiet world's model time ages while its reads stay valid: D-082.) It fires on CPU starvation, a stuck step and a slow database, where the sampled event lag read 0 | S | P7.6b |
| G3.2 | 3 | Process CPU and cgroup throttling metrics, so "CPU starved" is nameable | S–M | P7.6b |
| G3.3 | 3, 4, 5 | `http.server.request.duration` (OTel semconv) by route template and status: latency and the 503/5xx rate as metrics | S | P7.6a |
| G3.4 | 3 | Event lag keeps brief excursions: report the max since the last export (reset on read), or a histogram of each event's delay when it's processed, so a few-second spike between 10 s samples still shows. *Amended by D-082: event lag was retired, and `world.behind` holds its peak instead* | S | P7.6b |
| G4.1 | 4, 5 | `api.request` carries `error.code` (the API's code) and, once authenticated, `player` (the UUIDv7); the status is recorded as an int | S | P7.6a |
| G4.2 | 4, 5 | A `voidforge.api.refusals` counter by route and code (no player label: cardinality) | S | P7.6a |
| G4.3 | 4 | A rate-limited WARN when a join is refused for no free homeworld (an operator's action) | S | P7.4 |
| G5.1 | 5 (N2, I1) | `voidforge.register.refusals` by code, incl. `dex_unknown` and `dex_timeout` | S | P7.6a |
| G5.2 | 5 | `voidforge.web.logins` by outcome (started, completed, refused, expired), so a falling completion rate shows when dex is down or logins fail | S | P7.6a |
| G5.3 | 5 | The dex timeout's 500 carries `error.code=dex_timeout` on its span, so a 5xx alert can tell a dependency from a bug | S | P7.6a |
| G6.1 | 6 | Spans for the hot database calls: the account lookup inside `api.request`, and `host.append` split into acquire, statements and commit (`db.operation` and a summary, never values) | S–M | P7.6c |
| G6.2 | 6 | Append (and turn) histogram boundaries between 1 and 30 s (0.75, 1.5, 2, 3, 4, 6, 8, 15, 30), so the p99 stops reading 2.4 for 1.0 | S | P7.6b |
| G6.3 | 6 | Pool metrics per pool: in use, idle, waiting, acquire time | S | P7.6c |
| G6.4 | 6 | A start whose connect fails says why (`too many clients already`, `password authentication failed`, `connection refused`), not "pool timed out" | S | P7.4 |
| G6.5 | 6 | Postgres in Grafana: connections against `max_connections`, database size and the data volume's free space (a `postgresql` receiver in the collector, or an exporter) | M | P7.6d |
| G6.6 | 6 | The stack's Postgres healthcheck (`pg_isready`, `deploy/compose.yaml:17-18`) is green on a full disk and on a full connection table: one that does a write as the app's role | S | P7.6d (local stack); deployment plan |
| G7.1 | 7 | Every exit after the lock is taken that doesn't release it loses its `serve` trace (see s7's root cause). **The fix is the span's lifetime, not only a flush call:** poll the lock watch outside the `serve` span (e.g. instrumented with `Span::none()`), so the forgotten query holds no span; spawn `recover_universe` and `start` with `.instrument(Span::current())`, so their ERROR is a span event. A regression test asserts on a fake collector | S | P7.3 |
| G7.2 | 7 | The `replay` span's status is error on DIVERGED or REFUSED, with `seq` and `kind` (events, build, snapshot) | S | P7.6e |
| G7.3 | 7 | Something verifies the log behind the newest snapshot on its own: `voidforge-replay` on a schedule, with its result and last success time as metrics | M | P7.6e |

**Carries** (section 4): N-pre is G0.3. N2 is G5.1 plus the WARN in P7.4. I1 is P7.6d plus G5.1. R1-1 needs nothing now. N1 is a condition in P7.6d.

**For the deployment plan (outside iteration 2):** G1.4, the restart policy, and the deployment's Postgres healthcheck and disk alerting (G6.6, G6.5). Also the operating limit from s6: database round trips must stay under ~3 s.

## 6. The log audit

### L-1: inventory

A mechanical inventory of every call site in `crates/*/src` at `c618ca0` (`inventory.py`; the TSV is in the slice's `proof/audit/inventory.tsv`).

| Kind | Non-test | In inline test modules | Grep, total |
| --- | --- | --- | --- |
| `error!`/`warn!`/`info!`/`debug!`/`trace!` | **136** (47 error, 15 warn, 62 info, 12 debug, 0 trace) | 11 | 147 |
| `println!`/`eprintln!` | 52 | 2 | 54 |
| spans (`#[instrument]`, `info_span!`) | 32 | 11 | 43 |

The grep that the counts must match:

```sh
grep -rEn '\b(tracing::)?(error|warn|info|debug|trace)!\s*\(' crates/*/src | wc -l           # 147
grep -rEn '\b(println|eprintln)!\s*\(' crates/*/src | wc -l                                 # 54
grep -rEn '#\[(tracing::)?instrument\b|\b(info_span|debug_span|span)!\s*\(' crates/*/src | wc -l   # 43
```

One file-level test (`voidforge-core/src/quantity/tests.rs:409`, a `println!`) counts as non-test by the inline-module rule. The `println!` lines in the bots, replay and seed are command output (a CLI's stdout), not operator logs, so they stay as they are.

**Dependencies at INFO on stderr:**
- sqlx: the `_sqlx_migrations` notice, slow statements, slow acquires;
- dex's own lines (N1);
- Postgres's own lines.

### L-2: frequency

`freq.py` counts line shapes across every captured stderr: 85 shapes in `proof/audit/freq.tsv`.

- **Under 8 bots, serve writes ~1.5 lines a minute,** all of them startup lines and "player joined". A refused command, a 4xx and a 503 log nothing.
- **The volume grows only under faults, and from sqlx:**
  - 59 slow-statement and slow-acquire WARNs in 2 minutes at +2 s (s6);
  - 8 slow-acquire WARNs in the same millisecond.
- **Per start:** every serve start writes the `_sqlx_migrations` notice, 47 times in the captures.
- **Every fatal error appears twice** (`serve.rs:294` and `:299`).

**Conclusion:** noise is small, and it's in three dependency lines and one duplicate. **The audit's weight is the missing lines (L-5).**

### L-3: privacy

**By effect:** `proof/audit/privacy-scan-final.txt`, rerun at the end. Every captured stderr and log (96 files) was grepped for:
- the test invite and passwords;
- `@example.test`, `@voidforge.test`;
- `eyJ` (a JWT);
- the web's client secret;
- `invite=`;
- the test usernames (`p72w`, `p72r`, `p72half`, `p72eve`, `p72i1`).

(The usernames: 0 in every serve, web and bots stderr. They appear only in a recipe's own log of the requests it sent.)

**0 hits.** The positive control, the recipes that hold those values, hits.

**By code:**
- Every field on every line and span is a fixed label, a route template, the player's UUIDv7 (`player_uuid`), a seq or a number, or an error Display.
- No URI or query string is recorded anywhere: no `TraceLayer`, no `uri()` in a field.
- Fieldless enums are logged with `?` (`forms::Check`, `pages::Refusal`, `limit::Class`).

**The mapping P7.4 needs:** "to which player" means the `player` field holding the player's UUIDv7. Never the subject, the dex user ID, the email or the username.

**Two error Displays carry upstream text:**
- sqlx errors carry Postgres's message plus `at line NNNN`, which is Postgres's C source line. That text includes object names and file paths (`could not extend file "base/16385/16422"`), not player data.
- dex's message is dropped by design (`dex/mod.rs:324-335`).

**The one leak risk is dex's own log (N1):** its INFO login line and its failed-login ERROR carry the email and username.

### L-4: one field convention, for P7.4 and every new line

The web's `the API refused` line (`voidforge-web/src/api.rs:421`) is the model. Every line follows these rules:

- **The message is fixed text:** a short sentence, with no interpolation (`"a command was refused"`).
- **`outcome`** is a fixed snake_case label from a closed set, the same values the span's `outcome` and the counters use.
- **`player`** is the player's UUIDv7, when there is one. Never the subject, the email, the username or the dex user ID.
- **`command`** (the command type), **`route`** (the route template, never the URI) or **`step`/`seq`** for the host: whichever applies.
- **`error`** is our own Display, checked to carry no upstream free text and no values:
  - Postgres errors as `<message> (SQLSTATE <code>)`, without ` at line N`;
  - dex errors as the gRPC code name.
- **`trace_id`** comes from P7.3 on every line automatically. No line adds it by hand.
- **Rate:** any line that can fire per request at WARN or above uses D-054's once-a-minute pattern with a count field (`refused_since_last_warning`).
- **One event, one line:** no `eprintln!` copy of a tracing line, and no second line for the same event in another module.

### The log-cut list

**Verdicts:** cut, to debug, reword, or new (L-5, a missing line). The line numbers are at `c618ca0`. Each row gives its new message and fields.

| # | Where | Today (level, text) | Seen | Verdict | New message and fields |
| --- | --- | --- | --- | --- | --- |
| D1 | `voidforge-server/src/serve.rs:299` (`fail`) | `eprintln!` "voidforge-server serve: ERROR/REFUSED: {message}", after the tracing ERROR at `:294` | s1, s2, s6, s7: every fatal, twice | **cut** the duplicate | Keep one line: tracing ERROR, the fixed message per exit (`"serve stopped"`), with `exit` (refused, input, unclean) and `error`. No script reads the eprintln (checked: no consumer in the repo). |
| D2 | `voidforge-web/src/main.rs:78` | `eprintln!` after the tracing ERROR at `:77` | (same pattern) | **cut** the duplicate | As D1 |
| D3 | dependency `sqlx::postgres::notice` | INFO `relation "_sqlx_migrations" already exists, skipping` | every start (47) | **cut** | A `Quiet` entry (target `sqlx::postgres::notice`, INFO, contains `_sqlx_migrations`): serve switches to `init_quieting`, the filter the web already uses (`voidforge-web/src/main.rs:37`) |
| D4 | every sqlx database error, via our `error` fields (e.g. `voidforge-host/src/lib.rs:798`, `serve.rs` startup) | `… does not exist at line 1014`, `… No space left on device at line 637` | s1, s6 | **reword** | `error` = `<Postgres message> (SQLSTATE <code>)`, without ` at line N` (L-4). ` at line N` is sqlx's own `Display`, so we format the error ourselves from the database error's message and code: a helper at each site, or in the store's error types |
| D5 | dependency `sqlx::query` | WARN `slow statement: execution time exceeded alert threshold … summary=… db.statement=<the whole SQL>` | s2, s6 (24 in a turn) | **replace** (sqlx's wording isn't ours: only its level and threshold are settings) | sqlx's slow-statement log goes to DEBUG or off. **Our own** WARN `"a database call was slow"`, from timing we take around the host's append and the store's calls, with `operation`, `summary`, `elapsed_ms` and the span context. Our own rate limit: at most one a minute per summary, with a count |
| D6 | dependency `sqlx::pool::acquire` | WARN `acquired connection, but time to acquire exceeded slow threshold` | s6: 8 in the same ms | **replace** (as D5) | sqlx's slow-acquire log goes to DEBUG. **Our own** timing around acquire, and a WARN `"database connections are slow to acquire"` with `count` and `max_ms`, once a minute |
| D7 | `voidforge-server/src/serve.rs:645` | INFO `recovered the universe … snapshot_seq last_seq` | every start | **reword** (G1.2) | Keep INFO when clean. When `last_seq > snapshot_seq`: WARN `"the last stop was unclean; recovery replayed the tail"`, with `snapshot_seq`, `last_seq` and `replayed` |
| D8 | `voidforge-server/src/dex/mod.rs:227` + `register.rs:595` | INFO `dex created a login` + INFO `registration created a login` | s5: two lines per registration | **to debug** (`dex/mod.rs:227`) | One INFO `"registration created a login"`, `outcome=created` |
| D9 | `voidforge-server/src/dex/mod.rs:321` + `register.rs:480` | WARN `dex did not create a login error=…` + ERROR `registration failed cause=…` | s5: two lines per failure | **reword** into one | ERROR `"registration failed"`, with `outcome` (dex_timeout, dex_unavailable, dex_unknown) and `error` (the gRPC code name). `dex/mod.rs:321` goes to DEBUG. |
| D10 | `voidforge-server/src/leaderboard.rs:127` | ERROR `the leaderboard build failed; the previous board stays error=the read model is behind a due event` | s6 | **reword** | A board that is merely behind is a WARN `"the leaderboard is behind"` with `outcome=behind`. Real build failures stay ERROR. |
| D11 | dex's own log (not our code) | INFO `login successful … username email`; ERROR `failed login attempt … user=<email>` | s5 | **condition on shipping** (N1) | Never shipped as is: dropped or redacted at the collector (P7.6d) |
| N1′ | `voidforge-server/src/register.rs:445` | DEBUG `registration refused code=…` | s5: 20 invites, nothing | **new** WARN (N2) | Once a minute: WARN `"registrations were refused"`, with `code` and `count` |
| N2′ | `voidforge-server/src/accounts.rs:137` | INFO `join refused code=…` | s4a | **new** WARN (G4.3) for `no_free_homeworld` only | Once a minute: WARN `"a join found no free homeworld"`, with `count` |
| N3′ | startup connect (serve's database open, `voidforge-store/src/lib.rs:302-304`) | ERROR `database: pool timed out while waiting for an open connection` | s6 ii-b | **reword** (G6.4) | ERROR `"the database refused the connection"`, with `error` = Postgres's reason (L-4). sqlx retries `too many clients` (53300) inside the acquire timeout and returns a bare `PoolTimedOut`, so on that error serve makes **one direct connect** and reports its error |
| N4′ | `voidforge-telemetry` | (nothing) | s0 | **new** (G0.1) | WARN `"telemetry export failed"`, with `signal` (traces, metrics, logs) and `count`, once a minute; INFO `"telemetry export recovered"` . Count failures from the exporter's result, not from the SDK's own internal logs, which must not feed back into the export |
| N5′ | `voidforge-server/src/serve.rs` lock watch (`:385-389`) | ERROR `the universe's lock connection didn't answer within 5 s` | s2 (b) | **reword** (G2.5) | ERROR `"serve was not running; the lock can't be trusted"` or `"Postgres didn't answer the lock watch"`, with `elapsed_ms` and `bound_ms` |

**Kept as they are**, each checked against the scenarios and L-4:
- serve's startup configuration lines (`serve.rs:676`, `:699`, `:708`, `:710`, `:762`): they say which limits a run had, once per start;
- "player joined" (`accounts.rs:129`), once per player;
- the cap's WARN (`register.rs:296`), already D-054's pattern;
- the host's fatal ERRORs (`voidforge-host/src/lib.rs:653`, `:798`, `:829`), which named the full disk in s6;
- exit 6's lock-loss ERROR (`lock_lost`, `fail` at `serve.rs:400-405`): it named the cause in s1 iv. In s2 (b) it misattributed a frozen process to the database, which G2.5 fixes;
- the web's login and refusal lines (`routes.rs:1405`, `:1419`, `:1506`; `api.rs:421`);
- `trace_id=` on serve's exit (`main.rs:190`), which made s7's missing traces findable.

The web's other ERRORs in `routes.rs` (23 sites, from `:297` to `:1513`: session, form-key and store failures) fired in no scenario. Each names its failure and carries no player data, so they're kept.

### L-5: what the logs leave out, per scenario

| Scenario | The missing line | Where it's listed |
| --- | --- | --- |
| 0 | the exporter failing | N4′ (G0.1) |
| 1 | an unclean last stop | D7 (G1.2) |
| 1, 2 | a frozen process vs a silent database at exit 6 | N5′ (G2.5) |
| 2 | "a turn is stalled", live | `world.behind` (G3.1): a metric, not a line, so the line stays out (a per-turn WARN would be noise) |
| 3 | "reads are refused: catching up" | metric G3.3. A per-request line would be noise. |
| 4 | the universe is full | N2′ (G4.3) |
| 5 | the invite flood | N1′ |
| 5 | a dex-side storage failure | dex's ERROR, shipped (I1) |
| 6 | the cause of a refused connect | N3′ (G6.4) |
| 6 | the slow-database summary | D5, D6 |
| 7 | the recovery failure in Tempo | G7.1, a span, not a new line |
| 7 | replay's verdict | G7.2 |

## 7. Packages P7.3 to P7.6

**Rewritten in [the plan](Voidforge%20Technical%20Plan%20Iteration%202.md#phase-7-telemetry-workstream-2) in this PR.**

- Each package is one pull request, and each done-when is checked by **restaging a scenario from this report** with its recipe.
- **Order:** P7.3 → P7.4 → P7.5 → P7.6a–e. P7.5 builds the provisioned dashboards from what exists after P7.4, and each P7.6 package adds its own panels to them.
- The Phase 7 gate restages every scenario in section 3 and judges it from Grafana alone.

| Package | Gaps | Done when (by effect) |
| --- | --- | --- |
| **P7.3** Logs over OTLP, and failures that reach Grafana | Logs over OTLP with trace IDs; G0.1, G0.3, G1.1, G7.1, and G2.3's bounded flush before every fatal exit | A command's log lines show under its trace in Grafana. Restaged: s0's stop shows the export WARN in Loki; s1 i shows one series per start; **s1 iv, s2 (b) and s7's `tail` each show their fatal error in Grafana**, and so does a start whose bind fails (G7.1's wider scope: a fake-collector test fixes the span's lifetime) (s7: an error `serve` trace naming record 2002); a stopped collector delays no exit beyond the bound. **D-065's fence, by test:** before the flush starts, the host has stopped appending and the lock-loss ERROR (with G2.5's wording) is logged; the flush writes nothing to the database; a mutant that appends during the flush fails; check_otel fails against a paused otel-lgtm. |
| **P7.4** Log hygiene | the log-cut list D1–D10, N1′–N4′ (incl. G1.2, G4.3, G6.4); the L-4 convention | Every listed line is gone or reworded (a test per reworded line). The privacy scan of a bot run's logs in Loki finds 0, with a positive control. Restaged s6 `conn2` says `too many clients already`. Restaged s1 iii says the last stop was unclean. |
| **P7.5** Dashboards as code | G0.2, G2.4, and the panels for what exists | `just up` shows the engine and host, the API (Tempo metrics), registration and login, and the pipeline's own health, with live data from a bot run. Restaged s0's stop shows as absence, not as a flat line. *(Owner's decision: also a few alert rules.)* |
| **P7.6a** API and registration signals | G3.3, G4.1, G4.2, G5.1, G5.2, G5.3 (N2, I1) | Restaged s4: eve's 400s are found in Grafana by player and code. s5's invite flood is a rate of `invalid_invite`. s5's dex pause shows as `dex_timeout`. s3 at 1% shows the 503 rate on a panel. |
| **P7.6b** Host progress and timing | G2.1, G3.1 (with G2.2), G3.2, G3.4, G6.2 | Restaged s3 at 1%: `world.behind` rises, CPU throttling shows, and event lag shows its excursion. s2 (a): `world.behind` rises while the lock is held, and the turn's duration shows while it's stuck. s6 `slow`: the append p99 reads within one bucket of the span's real duration. |
| **P7.6c** Database calls and pools | G6.1, G6.3 | Restaged s6 `slow`: the account lookup and the append's acquire vs statement show as their own spans. The pool's waiting count rises in Prometheus on a staged starvation case (amended by D-083: s6 `slow` can queue callers, but too briefly and erratically to prove the gauge, so it is proven on the sustained starvation case). |
| **P7.6d** Postgres and dex in the stack | G6.5, G6.6 (local stack); I1 and N1 (dex's ERROR lines shipped, redacted) | Restaged s6 `conn`: connections at the maximum show on a panel while serve still runs. s6 `disk`: free space falls on a panel before writes fail; the healthcheck goes unhealthy. s5-i1: dex's cause is in Loki next to serve's 500, and a scan of the shipped dex lines finds no email or username (positive control). Amended by D-084: the healthcheck writes nothing; it checks free space, free inodes and a connection as the app role. |
| **P7.6e** Replay verification | G7.2, G7.3 | Restaged s7 `old`: a scheduled replay run marks the divergence in Grafana (an error `replay` span with the seq, and the verified/diverged metric), with no person running it. |

## Appendix: queries and evidence

**Tools:**
- The queries go through Grafana's datasource proxy, with [`q.py`](telemetry-evaluation/staging/q.py): `q.py prom START END STEP 'promql'`, `q.py traceql START END 'traceql'`, `q.py trace ID`.
- Raw evidence, which stays out of the repo, is in the slice's `proof/<scenario>/`: stderr captures, `timeline.txt`, query results and trace JSON.
- The predictions are in `proof/expectations.md`, and the log audit in `proof/audit/`.
- For R1's blind sample, any scenario's `serve.stderr` plus its window in `timeline.txt` is a starting point.

**PromQL:**

```promql
sum(voidforge_host_step_duration_seconds_count)                      # s0, s1: flat = no data or a stall
otelcol_process_uptime_total                                         # s0: freezes on pause, resets on restart
absent_over_time(voidforge_host_step_duration_seconds_count[1m])     # absence, not a flat line
max(voidforge_host_inbox_depth)                                      # s2
max(voidforge_host_event_lag_milliseconds)                           # s2, s6 (0 in s3: see G3.1); retired by D-082, read voidforge_host_world_behind_milliseconds
histogram_quantile(0.99, sum by (le) (rate(voidforge_host_append_duration_seconds_bucket[1m])))  # s3, s6 (bucket caveat)
sum(rate(voidforge_host_append_duration_seconds_count[1m]))          # s6: the append rate
```

**TraceQL:**

```traceql
{name="serve" && status=error}                                        # s1 i, ii; s6 ii-b, iii
{resource.service.name="voidforge-server" && duration > 5s}           # s2 (a), s6 (i)
{name="host.append" && duration > 1s}                                 # s2 (a): none, s6: many
{name="api.request" && span.http.response.status_code="503"}         # s3, s6 (the status is a string)
{name="api.request" && span.http.response.status_code=~"4.."}        # s4
{name="host.command" && span.player="<player uuid>"} | count_over_time() by (span.outcome, span.command.type)   # s4
{name="api.request"} | count_over_time()                              # s0: the lost window
```

**Trace by ID:** `GET /api/datasources/proxy/uid/tempo/api/traces/<trace_id>`. The trace ID is on serve's stderr at exit (`trace_id=…`). That is how s7's missing traces were established.

**Screenshots:** none. Every finding here is a number or a line that the queries above reproduce on a restaged run, and a screenshot of the scratch stack would add a privacy check without adding evidence.
