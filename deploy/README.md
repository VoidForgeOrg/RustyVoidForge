# Local stack

Postgres, dex, Grafana otel-lgtm and the collector that reads Postgres and dex for them, for local runs and CI ([Technical Plan, Local development](../docs/Voidforge%20Technical%20Plan.md#local-development); decision log [D-014](../docs/decision-log.md#d-014-local-stack) and [D-015](../docs/decision-log.md#d-015-one-dex-issuer-for-the-browser-the-host-and-containers)).

Backing up and restoring a universe, step by step: [RUNBOOK.md](RUNBOOK.md#backup-and-restore), rehearsed by `just backup-drill`.

```sh
just up                               # build, start, wait until healthy, verify by effect
DEX_CONFIG=config.ci.yaml just up     # the same with the CI dex config (password grant on)
just status                           # verify the running stack again
just logs dex                         # follow one service's logs
just down                             # stop; Postgres data stays in the voidforge_postgres-data volume
docker compose -f deploy/compose.yaml down --volumes   # stop and delete this stack's Postgres data
```

`just up` is safe to repeat: it leaves healthy containers alone and recreates a service only when its definition in compose changed (its image, config, mounts, healthcheck or logging).

**After a pull, stop `just serve` before the first `just up`.** That `just up` may recreate postgres, which kills serve's lock connection: serve exits 6 (`lock_lost`). No data is lost (recovery replays the log), but start serve again only after `just up` is done. From a stack older than P7.5, that first `just up` also recreates otel-lgtm, so Grafana's history starts empty once (Telemetry, *History*). Each run also runs `dex-db` once (below), which changes nothing when dex's database exists. It exits non-zero and names the failing check if anything is unhealthy or wrong.

## Addresses

Every port is published on 127.0.0.1 only.

| Service | Address | Health |
| --- | --- | --- |
| Postgres | `postgres://voidforge:voidforge-local-test-password@localhost:5432/voidforge_dev` (the development universe; `voidforge` is the owner's, and nothing defaults to it, D-055) | free space and inodes under its data, and a free ordinary connection slot, checked as `voidforge` without writing (P7.6d, below) |
| dex | issuer `http://localhost:5556/dex`; discovery at `/dex/.well-known/openid-configuration`, keys at `/dex/keys` | discovery answers |
| dex gRPC API | `127.0.0.1:5557`, plaintext, no authentication (below) | answers HTTP/2 |
| dex-db | a one-shot container: it creates dex's role and database if absent, then exits 0 | dex starts only after it |
| Grafana | `http://localhost:3000` | every otel-lgtm component ready |
| OTLP | gRPC `localhost:4317`, HTTP `localhost:4318` | |
| Collector (the stack's own, P7.6d) | fluent forward `127.0.0.1:24224`, for Docker's log driver: dex's lines come in here | its health endpoint answers, inside the container |

## Test-only credentials

These values exist only for local runs and CI. They are not secrets, and they must never be reused anywhere real.

| What | Value |
| --- | --- |
| Postgres user / password / database | `voidforge` / `voidforge-local-test-password` / `voidforge` |
| dex's Postgres role / password / database | `dex` / `dex-local-test-password` / `dex` |
| dex user | `alice@voidforge.test` / `alice-local-test-password` |
| dex user | `bob@voidforge.test` / `bob-local-test-password` |
| dex users for the nightly bots (password grant only) | `bot1@voidforge.test` to `bot6@voidforge.test` / `bot<n>-local-test-password` (D-066) |
| Web client (confidential, authorization code with PKCE) | `voidforge-web` / `voidforge-web-local-test-secret`, redirect `http://localhost:8081/callback` |
| CLI client (public, device code) | `voidforge-cli`, device callback `/dex/device/callback` (the issuer's path plus `/device/callback`: dex builds it that way, so a bare `/device/callback` refuses every approval, D-053) |

The password grant for the static users is enabled only in `dex/config.ci.yaml`. Client credentials are never enabled.

## dex's user store and gRPC API (P6.1)

dex keeps its users, keys and sessions in Postgres, in its own `dex` database on this stack's Postgres, so users created through its gRPC API survive a restart (decision log [D-071](../docs/decision-log.md#d-071-dex-as-the-user-store-postgres-storage-and-the-grpc-api)). The static users above stay in both configs.

- **`dex-db` creates the database.** Postgres's init scripts run only on an empty volume, so a one-shot `dex-db` container runs on every `up` instead, on a fresh volume or an old one, locally and in CI. It creates the `dex` role and the `dex` database (owned by that role) if they are absent, and nothing else: no DROP, no ALTER, nothing in any other database. An existing `dex` role is left as it is.
- **The gRPC API has no authentication.** It is published on `127.0.0.1:5557` only, for a cargo-run server. Inside the compose network dex listens on `0.0.0.0:5557`, so any container on that network, and this host through the container's own address, reaches it too. That is accepted on the local stack; isolating it when hosted belongs to the deployment plan (iteration 2, Decision 7).
- `just up` checks that `dex-db` exited 0, that the `dex` database holds dex's tables, that the signing key dex serves is the one stored there (so the running dex really uses Postgres), and that `127.0.0.1:5557` answers HTTP/2 (a SETTINGS frame for the client preface; a bare TCP connect isn't enough, since Docker's proxy accepts on a published port with nothing behind it).

```sh
docker compose -f deploy/compose.yaml exec postgres psql -U voidforge -d dex -c 'select email, username from password'   # users created through gRPC
```

## A second stack of your own

dex needs this stack's Postgres, so a dex no longer runs alone (D-071). For a dex with the password grant that isn't the owner's stack, copy `deploy/` to a scratch directory, change the copy's `name:` (the compose project) and its dex `image:` tag (`voidforge-dex:local` is the stack's; building any project with it retags the owner's image), and run it with `DEX_CONFIG=config.ci.yaml`. It reuses the standard ports, so start it only while the owner's stack is stopped; or change its ports and the issuer in its dex configs, and pass that issuer as `E2E_ISSUER`. Scripts that run `docker compose -f deploy/compose.yaml exec` (e2e.sh, seed.sh) reach the copy with `COMPOSE_PROJECT_NAME=<its name>`. Take it down with `docker compose -f <copy>/compose.yaml down --volumes` and remove its image tag.

## Telemetry

Binaries export traces, metrics and logs when `OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318` is set, and only log locally without it. `just serve` and `just images-up` set it to the stack's collector unless you set it yourself (an empty value turns it off; P7.6e, [D-085](../docs/decision-log.md#d-085-serves-replay-verifier)) ([D-016](../docs/decision-log.md#d-016-telemetry-bootstrap), [D-064](../docs/decision-log.md#d-064-telemetry-a-commands-trace-the-hosts-metrics-and-trace-context-across-http), [D-078](../docs/decision-log.md#d-078-logs-over-otlp-every-exit-in-grafana-and-the-write-fence)). Grafana at `http://localhost:3000` shows them in **Explore**, with no dashboard to set up. Undelivered telemetry is an ERROR on stderr and never changes an exit code (only `telemetry-check` fails on it).

- **Dashboards** (P7.5, [D-080](../docs/decision-log.md#d-080-dashboards-and-the-absence-rules)): Grafana's **Dashboards > Voidforge** folder (one folder, shared with the rules) has five, provisioned from `deploy/grafana/` by `just up`:
  - `vf-pipeline`, *pipeline and serve presence*: is serve exporting, is the collector up, what it takes in, and serve's stops by cause;
  - `vf-host`, *engine and host*: how far the world is behind what a read needs, the current turn's age, turns and their p50 and p99, serve's CPU and its throttling (P7.6b, [D-082](../docs/decision-log.md#d-082-host-progress-and-timing-and-the-world-behind-rule)); then inbox depth, snapshot age, steps and the leaderboard; and a **Database** row (P7.6c, [D-083](../docs/decision-log.md#d-083-database-calls-and-pools)): each pool's connections used, idle and its most, callers waiting for one (a held peak), the connection wait's p50 and p99, connection timeouts, the appends and their duration, slow database calls, and a Tempo list of store spans over 500 ms; and a **Replay verification** row (P7.6e, [D-085](../docs/decision-log.md#d-085-serves-replay-verifier)): serve's verifier's verdict, its finding's seq and kind, coverage, the last interval, and its runs by result;
  - `vf-api`, *API*: requests by status class and by route, p50 and p99 by route, 5xx by status and cause, refusals by code, and Tempo searches for 5xx, slow requests and one player's refused requests (type the UUID in `player`);
  - `vf-accounts`, *registration and login*: joins, the web's logins by outcome and completed per started, registrations created and refused by code, a full universe, and the web's 5xx (P7.6a, [D-081](../docs/decision-log.md#d-081-api-and-registration-signals-and-the-5xx-rule));
  - `vf-stack`, *Postgres and dex* (P7.6d, [D-084](../docs/decision-log.md#d-084-postgres-and-dex-in-the-local-stack)): connections against both limits, free space and inodes under Postgres's data, database sizes, dex's errors by class and its records not shipped, dex's errors beside serve's, and whether dex answers its discovery URL (the Phase 7 repair, [D-086](../docs/decision-log.md#d-086-the-phase-7-repair-round)): the collector asks every 5 s, with a 2 s timeout, and draws *answers*, or *not answering* with a closed `reason` (`timeout`: dex is paused or hung; `unreachable`: dex is stopped). A dex that's quiet but answering is idle; a dex that doesn't answer is down, and `vf-dex-down` fires (below).
- **Absence, not flat lines:** a presence panel (serve present, the collector's uptime, the host's gauges) reads the newest sample within 30 s and is drawn at a 15 s step, so a stopped serve or collector shows as a gap with "no data" once it has been silent for about 45 s. A bare gauge in Explore repeats its last value for 5 minutes after its sender stops, which looks like a quiet engine; and at the datasource's 60 s default step, a 30 s window misses an outage under about 90 s, which is why those panels set their own interval. **A rate panel smooths over a short outage:** `rate(…[5m])` draws an unbroken line through a minute with nothing observed, so read the gap on the presence panel.
- **World behind is what players feel** (P7.6b, D-082): now minus the first event the published world hasn't processed, 0 when none is due. Reads wait 1 s, then are refused as catching up, so above about 1 s players get 503s; `vf-world-behind` fires at 1,000 ms. It is the peak of the last 20 to 30 s, so a few-second excursion between two exports still shows, and it stays raised that long after recovery. Inbox depth is queued commands, not lateness. Quantiles are estimates within coarse buckets (they now reach 30 s).
- **A panel marked "Empty until: …"** stays empty on a healthy run; its description names the event that fills it. `python3 deploy/verify_dashboards.py` runs every panel's and rule's query live and fails on an error or an unexpected empty panel.
- **Changing a dashboard:** edit its JSON under `deploy/grafana/dashboards/`; Grafana reads the folder every 10 s. Edits in Grafana's UI can't be saved over the files. `just lint` runs `check-grafana.py`, which parses every PromQL query with promtool and requires every metric it reads to be listed in `deploy/grafana/series.txt`, the series seen live.
- **Events per step, counted from birth** (P7.6a): the request, refusal, registration and login panels show events per step with `(X - X offset $__interval) or (X unless X offset $__interval)`, never `rate()`. A new process's first burst is already in its series' first sample, which `rate()` and `increase()` read as 0; each start is a new series, so this counts it from 0. A series counts whole only if its process started within the step or was already seen a step ago (`voidforge_process_start_time_seconds`), so totals Prometheus missed during a recreate or a long stop are never counted as new. `check-grafana.py` fails on `rate()` over those counters and on the form without that guard. Quantile panels keep `rate()` on the buckets and say they're estimates.
- **Alert rules** (Alerting > Alert rules, folder Voidforge):
  - `vf-serve-absent`, *serve isn't reporting*, fires about 75 to 105 s after serve's last export. It also fires on a stack where serve was never started.
  - `vf-pipeline-absent`, *the telemetry pipeline is absent or restarted*, fires when the collector inside otel-lgtm stopped, and for 15 minutes after a restart of otel-lgtm, saying the data has a gap. It can't fire while otel-lgtm itself is down: then serve's stderr says `telemetry export failed`.
  - **They notify no one.** Nothing provisions a contact point, and otel-lgtm's default policy routes to an `empty` receiver. The deployment plan adds the routing.
  - Grafana reads rules when it starts: after editing `deploy/grafana/provisioning/alerting/voidforge.yaml`, run `docker compose -f deploy/compose.yaml restart otel-lgtm`, which keeps the data.
  - `vf-api-5xx`, *serve is answering server errors* (P7.6a): 3 or more 500, 502 or 504 answers from serve in 5 minutes, held for 1 minute; the summary names the commonest cause (`error_type`). It resolves about 5 minutes after the last. 503s are on vf-api's 5xx panel, not in the rule: they're designed backpressure, a world behind (P7.6b) or a stopping serve. Under 20 requests in 5 minutes it reads **No data**, neither healthy nor firing; Grafana's alertmanager shows that as an active `DatasourceNoData` alert, which whoever routes the rules decides about on purpose.
  - `vf-world-behind`, *the world is behind; reads are catching up* (P7.6b, [D-082](../docs/decision-log.md#d-082-host-progress-and-timing-and-the-world-behind-rule)), in its own group `voidforge-progress`: the world 1,000 ms or more behind what a read needs, held for 10 s. Reads wait 1 s, then players get 503 `catching_up`. It resolves about 30 s after the world catches up (the gauge holds its peak). Before serve's first publish or with serve gone it reads **No data** (an active `DatasourceNoData` alert), never a healthy 0; `vf-serve-absent` says which.
  - The world-behind rule comes with its metric (P7.6b).
  - `vf-pg-disk-low`, *Postgres's disk is nearly full* (the Phase 7 repair, [D-086](../docs/decision-log.md#d-086-the-phase-7-repair-round)), in its own group `voidforge-disk`: free space under Postgres's data below twice `VOIDFORGE_PG_MIN_FREE_MB` (the healthcheck's threshold, so the two share one setting), firing at once. vf-stack's free-space panel draws both lines. A full disk takes Postgres down, and the WAL path may keep it down, so this warns while there's still room. An invalid `VOIDFORGE_PG_MIN_FREE_MB` (the healthcheck refuses it too) reads **No data**; so does a value holding a quote, with an error in `just logs collector` each scrape.
  - Slice 75 ([D-097](../docs/decision-log.md#d-097-alerts-for-dex-serves-restarts-and-a-corruption-at-start-slice-75)), each in its own group:
    - `vf-dex-down`, *dex isn't answering its discovery URL* (`voidforge-dex`): no probe answered for 30 s, held 30 s more. It reads **No data** when the collector isn't probing at all.
    - `vf-serve-restarts`, *serve keeps restarting* (`voidforge-restarts`): 3 or more serve processes, or 3 or more logged stops, in 15 minutes.
    - `vf-serve-start-corrupt`, *serve found the universe unusable at its start* (`voidforge-corruption`): a `serve stopped` with `cause=recovery_failed` in 15 minutes.

    The RUNBOOK says what to do for each. **They are new: after pulling them, run `docker compose -f deploy/compose.yaml restart otel-lgtm` once** (it keeps the data); until then `deploy/verify_stack.py` reports them missing.
  - **Nine rules:** `deploy/verify_stack.py` expects them all. After pulling the disk rule, `just up` recreates the collector (its definition changed). If it also recreated otel-lgtm (from a stack older than P7.5 it does; `docker compose -f deploy/compose.yaml ps otel-lgtm` shows it just created), nothing more. Otherwise run `docker compose -f deploy/compose.yaml restart otel-lgtm` once, which keeps the data.
  - `vf-replay-diverged`, *the log behind a snapshot doesn't replay* (P7.6e, [D-085](../docs/decision-log.md#d-085-serves-replay-verifier)), in its own group `voidforge-replay`: serve's background verifier found a record behind a snapshot that no longer reproduces what it recorded, or no longer decodes. It fires at once and stays while that serve runs; the RUNBOOK says what to run. **It is new: after pulling it, run `docker compose -f deploy/compose.yaml restart otel-lgtm` once** (Grafana reads rules only at its start; the restart keeps the data). `just up` doesn't recreate otel-lgtm for it, and `deploy/verify_stack.py` reports the rule missing until then.
- **Postgres and dex** (P7.6d, [D-084](../docs/decision-log.md#d-084-postgres-and-dex-in-the-local-stack)): the stack's own `collector` (otelcol-contrib from the same otel-lgtm image) reads Postgres every 10 s as `voidforge`, and the filesystem under its data through a read-only mount of the volume. On a named volume that's Docker's disk, shared with everything else on it. Postgres's healthcheck goes unhealthy, naming the cause in `docker inspect`'s health log, when that disk has under `VOIDFORGE_PG_MIN_FREE_MB` (default 1024) MiB or 1% of its inodes free, or when every ordinary connection slot is taken: dex, an ordinary role, is then locked out, while serve, which connects as the superuser `voidforge`, can still use the reserved slots. It writes nothing. dex's container logs to the collector through Docker's fluentd driver; only dex's ERROR records whose message is on dex's own constant list reach Loki, as that message and an `error.type` class, never dex's error text or fields (`{service_name="dex"}`). Everything else is one line, `a dex record was not shipped`, with its `reason`. `just logs dex` still shows dex's raw lines, which stay on the host. dex starts and runs with the collector down.
- **History:** Prometheus, Loki and Tempo keep their data in the container. A restart keeps it; a recreate (`just down`, or `just up` after `otel-lgtm` changed in compose) starts empty. The first `just up` with these mounts recreates otel-lgtm once. P7.6d's first `just up` leaves otel-lgtm alone: it recreates postgres (its healthcheck changed; the data volume is kept) and dex (its logging changed), and starts the collector.

- **Logs** (Explore > Loki): the lines stderr shows, nothing more. `{service_name="voidforge-server"}` lists the server's. A line logged inside a span has its `trace_id`, and the link beside it opens the trace in Tempo. From a trace, **Logs for this span** goes the other way. A request's lines are in its `api.request` trace. The host's own lines (an append that failed, the engine stopping) are in its `host.turn` trace, which links to each command it carried.
- **How a line reads** (P7.4, [D-079](../docs/decision-log.md#d-079-log-hygiene-one-event-one-line-one-field-convention)): one event is one line, and its message is fixed, so `|= "serve stopped"` finds every serve stop. What varies is in fields: `cause` and `outcome` from closed lists, `player` as the player's UUID, `operation`, `count`, `elapsed_ms`, and `error` (Postgres's message and SQLSTATE, never its DETAIL, the SQL or a URL). A line repeated under load is said once, then at most once a minute with a `count` (the slow-call lines also with `max_ms`): `registrations were refused` (`code`), `registration over the global cap`, `a join found no free homeworld`, `a database call was slow` and `database connections are slow to acquire` (`operation`: `keys`, `append`, `snapshot`, `account_lookup`; over 1 s, in the call's span). A user's own mistakes (a wrong form, a taken username) stay at debug. sqlx's own lines are not shown (P7.6c, D-083): they repeat ours or quote what we keep out; two are kept, a connection that failed its check on release and a Postgres WARNING about a statement. serve says itself when an idle connection failed its check and was replaced (INFO), and names a `--database-url` parameter the driver doesn't recognise (WARN, the key only). `deploy/privacy_scan.py` checks a run's stderr and Loki for personal data and secrets.
- **When export fails** (P7.3): stderr says `telemetry export failed` with the `signal` (traces, metrics or logs) at once, then at most once a minute with a `count`. When export works again, `telemetry export recovered` gives the outage's `failed` count and `outage_ms`, at most a minute after the last line even if nothing else is exported, and that line always reaches Loki. The warnings themselves reach Loki only if their batch outlived the outage.
- **Which process sent it:** `service.instance.id` is a fresh UUID per start. In Prometheus it is the `instance` label, so each start is its own series.

- **A command's trace** (Explore > Tempo, query type TraceQL):
  - `{ name = "web.act" } && { name = "host.append" }` finds a browser form's trace;
  - `{ name = "host.command" && span.outcome != "accepted" }` finds rejected commands.
  - A trace runs `web.act` (voidforge-web) → `api.request` (voidforge-server; `http.route`, the status as an int, and since P7.6a `error.code` on every non-2xx, `error.type` on a 5xx and `player` once the account resolves) → `host.inbox` (the wait) and `host.command` (`command.type`, `player` as the API's UUID, `seq`, `outcome`) → `host.step` and `host.append` (`batch.size`). The bots' commands start under their `e2e` span.
  - **The database calls** (P7.6c, [D-083](../docs/decision-log.md#d-083-database-calls-and-pools)): one append serves a whole turn, so it runs once, in the host's `host.turn` trace, and each command's `host.append` **links** to it (Tempo shows the link on the span). Its children are the write's phases: `store.acquire` (the wait for the log pool's one connection), `store.begin`, `store.insert` (one span for the batch, `statements` = its rows) and `store.commit` (`outcome` committed, or fenced with a ROLLBACK when the lock was lost; not an error). An authenticated request's `api.request` holds `store.account_lookup` (`outcome` found, created or raced) with its own acquire, select and, on first sight, insert and commit. Every store span has `operation`, `db.system.name`, and `db.operation.name`/`db.collection.name` where it runs a statement; a failed one has `error.type` and the SQLSTATE (`db.response.status_code`), never the message, SQL, values, database, address or user. `{ resource.service.name="voidforge-server" && name =~ "store[.].*" && duration > 500ms }` finds the slow ones.
- **The host's metrics** (Explore > Prometheus):

  | Metric | Query |
  |---|---|
  | Inbox depth (commands waiting) | `voidforge_host_inbox_depth` |
  | World behind (game-time ms, the peak of the last 20 to 30 s; replaced event lag in P7.6b) | `voidforge_host_world_behind_milliseconds` |
  | The current turn's age (s; 0 between turns) | `voidforge_host_turn_running_seconds` |
  | Turn latency, p99 | `histogram_quantile(0.99, sum by (le) (rate(voidforge_host_turn_duration_seconds_bucket[5m])))` |
  | serve's CPU (CPUs) | `sum(rate(process_cpu_time_seconds_total{job="voidforge-server"}[1m]))` |
  | Throttled share of the cgroup's quota periods | `rate(voidforge_process_cpu_throttled_periods_total[1m]) / rate(voidforge_process_cpu_periods_total[1m])` |
  | Step latency, p99 by kind | `histogram_quantile(0.99, sum by (le, kind) (rate(voidforge_host_step_duration_seconds_bucket[5m])))` |
  | Append latency, p99 | `histogram_quantile(0.99, sum by (le) (rate(voidforge_host_append_duration_seconds_bucket[5m])))` |
  | Snapshot age (game-time s) | `voidforge_host_snapshot_age_seconds` |
  | A pool's connections, by `db_client_connection_state` (used, idle) (P7.6c) | `db_client_connection_count` (label `db_client_connection_pool_name`: log, accounts, usernames) |
  | A pool's most connections | `db_client_connection_max` |
  | Callers that have gone over 10 ms without a connection: queued, or opening one (the peak of the last 20 to 30 s; a fresh start shows a short blip) | `voidforge_db_pool_waiting` |
  | Connection wait, p99 by pool (buckets to 60 s) | `histogram_quantile(0.99, sum by (le, db_client_connection_pool_name) (rate(db_client_connection_wait_time_seconds_bucket[5m])))` |
  | Connection timeouts (sqlx's 30 s), counted from birth | `db_client_connection_timeouts_total` |
  | Leaderboard builds failing | `rate(voidforge_leaderboard_failures_total[5m])` (exported once a build fails; the name follows the collector's counter rule, not yet seen live) |

  Event lag and snapshot age are game time, which is wall time while the game clock never pauses.
- **The HTTP metrics** (P7.6a, [D-081](../docs/decision-log.md#d-081-api-and-registration-signals-and-the-5xx-rule)), every response either app sent, panics, the write fence's 503s and 404s included:

  | Metric | Labels |
  |---|---|
  | `http_server_request_duration_seconds` (serve: `job="voidforge-server"`; the web: `job="voidforge-web"`) | `http_request_method`, `http_route` (the template, absent when nothing matched), `http_response_status_code`, `error_type` (5xx: the closed cause) |
  | `voidforge_api_refusals_total` (serve) | `http_route`, `error_code` (the wire's code), `error_type` (5xx) |
  | `voidforge_register_refusals_total` (serve) | `code`: the wire's code, or the finer cause (`in_flight`, `dex_unavailable`, `dex_timeout`, `create_timeout`, `dex_unknown`, `dex_refused_valid`, `pending_row_gone`, `bad_dex_id`, `usernames_database`) |
  | `voidforge_web_logins_total` (the web) | `step` (`login`, `callback`, `page`), `outcome` (`started`, `completed`, `refused`, `failed`, `busy`, `session_expired`), `reason` (refused: `provider`, `unknown_attempt`, `no_code`, `rejected`, `unavailable`) |

  Every label is a template or a closed list: never a path, a query, a username or an email.
- **Which build sent it** (P7.1, [D-076](../docs/decision-log.md#d-076-version-info-the-build-identity-version-and-the-trace-resource)): every span, metric and log line's resource carries `service.version` (the release when `VOIDFORGE_RELEASE` is set, else the build), `voidforge.build`, `voidforge.commit` and, with a release, `voidforge.release`. In Tempo they're under the span's **Resource** attributes; TraceQL `{ resource.voidforge.commit = "<full commit>" }` finds one build's traces.
- `just trace-check` runs each binary's hidden `telemetry-check`, finds its span in Tempo, and checks the span's resource names the build that binary's `--version` reports.

```sh
OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318 cargo run -p voidforge-server -- telemetry-check   # prints trace_id=<hex>
just trace-check   # every binary: export, then find its span through Grafana's Tempo datasource
```

## Containers and the issuer

The issuer is `http://localhost:5556/dex` everywhere. A container that needs it runs with host networking, so `localhost:5556` reaches dex as it does from the host. It then reaches Postgres and the other services through their `localhost` ports, not compose service names. dex itself isn't such a container: it reaches Postgres as `postgres` on the compose network. `just up` proves this with a host-network probe container.

## The images (P5.2)

`dockerfiles/Dockerfile` builds `voidforge-server:local` and `voidforge-web:local`: distroless, no shell, running as 65532:65532. Nothing is pushed. They run under `deploy/compose.images.yaml`, a project of its own (`voidforge-images`) beside this stack, never inside it, so compose never recreates the stack's containers (D-065).

```sh
just images                                        # build both, then check user, size and contents (`just images 1` for one build job)
E2E_ISSUER=http://localhost:5563/dex just images-compose   # both up healthy on a scratch database, stopped cleanly, taken down
E2E_ISSUER=http://localhost:5563/dex just smoke-images     # the smoke test against the images
VOIDFORGE_DATABASE_URL=postgres://…/<scratch> just images-up   # leave both running; `just images-down` stops them
```

- `VOIDFORGE_DATABASE_URL` is required and has no default: name a seeded scratch database, never `voidforge`.
- `docker compose stop` sends SIGTERM to serve itself (PID 1); it drains and stops with its final snapshot, exit 0. SIGKILL comes only after 40 s.
- Health: serve's is `voidforge-server health` on `/openapi.json`, the web's `voidforge-web --health-check` on `/`. Serve's start period is 300 s, so a long recovery reads "starting", never "unhealthy".
- On colima, "host" is the VM's network; colima forwards each listening port to the Mac with an ssh listener that outlives a stopped container by up to ~3 s. The web walk waits for its own previous web's port to come free, and after its web's receipt waits for the forward (20-30 ms). A known colima limit (D-065): in that gap the receipt proves the bind in the VM, not on the Mac; Linux has no forward and no gap.

## Troubleshooting

- **"A host-network container could not reach dex"**: Docker Desktop needs Settings > Resources > Network > "Enable host networking". This stack is verified with colima; Docker on a Linux host supports host networking by design; the CI images job (P5.2) runs both images that way.
- **"docker: unknown command: docker compose"**: install the Compose plugin (Compose 2.17 or later for `up --wait`).
- **A port is already in use**: something else listens on 5432, 5556, 5557, 3000, 4317, 4318 or 24224. Stop it, or stop the other stack; this stack never stops containers that are not its own.
- **"Unregistered redirect_uri" after entering a device code**: dex's device callback is the issuer's path plus `/device/callback`, so `voidforge-cli` must register `/dex/device/callback`. A running dex keeps the config it was built with: run `just up` to rebuild it after the config changes (D-053).
- **dex doesn't start, and `dex-db` failed**: `just logs dex-db` shows psql's error. A `dex` role made by hand with another password makes dex's own login fail instead; `dex-db` never changes an existing role.
- **dex exits with "permission denied for schema public"**: a `dex` database left over from before, owned by another role. `dex-db` skips an existing database and never changes its owner. Drop that database yourself if it holds nothing you need, or make `dex` its owner, then `just up` again.
- **Why dex is built, not mounted**: the dex config is copied into a small local image, because some Docker VMs cannot read the checkout (for example colima with the repository under `~/Documents`) (D-014).
