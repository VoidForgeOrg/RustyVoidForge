# Voidforge operations runbook

Step-by-step procedures for an operator, beside the compose files they name. `deploy/README.md` is the stack's manual: its addresses, telemetry, images and troubleshooting. Values in examples are the local stack's TEST-ONLY ones.

## Backup and restore

A universe lives in its Postgres database: the log (`log_records`), the snapshots, the players' accounts and the epoch (`universe`). A backup is a `pg_dump` of that one database. It can be taken **while the server runs**: pg_dump reads every table inside one transaction, and the server writes each turn's records in one transaction, so a backup always holds the whole log up to some record, never half a turn ([D-067](../docs/decision-log.md#d-067-the-backup-and-restore-drill)).

**This backup holds the universe only, not the logins.** Players' logins (registered email addresses and passwords, and dex's own state) live in dex's separate `dex` database ([D-071](../docs/decision-log.md#d-071-dex-as-the-user-store-postgres-storage-and-the-grpc-api)), which this procedure doesn't dump. A universe's account rows name a login by dex's issuer and subject; they hold no password. So:
- A restore brings the universe back, but players can log in only if the **original dex data and issuer** are still there: the same `dex` database (or an untouched copy of it) and the same issuer URL.
- If the `dex` database is lost (for example with the Postgres volume both databases share on the local stack), **this backup can't recover registered logins**: the universe comes back, and its registered players can't log in.
- Backing up `dex` and a coordinated restore of both databases are an **open deployment carry** (the deployment plan's backups), not done in this iteration.

The restored world is checked by its **state hash**: the replay tool hashes the restored log at its last record, B, and the source's log at the same record. Equal hashes mean the same world, record for record. Use the `voidforge-replay` built from the same commit as the server: it refuses a log written by another build (exit 3) unless you name that build with `--build`.

`just backup-drill` rehearses all of this on two scratch stacks of its own. Run it before you need it.

In the commands below, `$SOURCE_URL` is the running universe's database URL and `$TARGET_URL` the fresh one's. `$SRC` and `$DST` run commands inside their Postgres containers, for example `docker compose -f deploy/compose.yaml -p voidforge exec -T postgres` for the stack's. Always name the compose project with `-p`.

### 1. Back up (the server can keep running)

```sh
$SRC pg_dump -U voidforge --format=custom --no-owner -d voidforge > voidforge-$(date -u +%Y%m%dT%H%M%SZ).dump
```

- Custom format (`-Fc`) has a table of contents, so a damaged file fails the restore instead of loading part of the universe.
- Check that the file isn't empty, and keep it away from the machine it came from.
- A failed `pg_dump` exits non-zero with its reason. Don't keep that file.

### 2. Bring up a fresh Postgres

The same Postgres version as the source (the pin in `deploy/compose.yaml`), with an empty database. On another machine that can be the stack itself (`just up`). Beside a running stack, use another project and port: `deploy/compose.drill.yaml` is one, with `DRILL_PG_PORT=<port> docker compose -f deploy/compose.drill.yaml -p <project> up --detach --wait`, which creates an empty `voidforge_drill`.

### 3. Restore

```sh
$DST pg_restore -U voidforge --exit-on-error --single-transaction --no-owner -d <empty database> < voidforge-….dump
```

- `--single-transaction --exit-on-error` restores all of it or nothing.
- A truncated or corrupt file fails here with `pg_restore: error: …` and leaves the database empty. Take another backup; never start a server on a partial restore.

### 4. Check the state hash

```sh
voidforge-replay postgres --database-url "$TARGET_URL" --rules rules/<the universe's rules>.toml --json
```

- It must say `"result": "verified"`. It replays the restored log from its earliest snapshot and checks every later snapshot on the way. Note its `last_seq` (B) and its `end_hash`.
- If the source is still at hand, hash it at the same record:

  ```sh
  voidforge-replay postgres --database-url "$SOURCE_URL" --rules rules/<rules>.toml --to <B> --json
  ```

  Both `end_hash` values must be equal.
- What failure looks like:
  - exit 1, `diverged`, with the first record that doesn't replay: the log was damaged;
  - exit 3: the replay tool is another build (use the server's own, or `--build`);
  - exit 4: it can't read the database.

### 5. Start the server on it

Start the server binary on the restored database, built from the same commit as the replay tool:

```sh
VOIDFORGE_DATABASE_URL="$TARGET_URL" voidforge-server serve --rules rules/<the universe's rules>.toml --bind <address> --issuer <the dex issuer>
```

It must print `ready: listening on …, seq B`: the restored head, recovered from the latest snapshot at or below it. Expect a WARN `recovery replayed records past the newest snapshot; the last stop wrote none` with `snapshot_seq` and `last_seq` (and `replayed` on the `serve` span): a backup taken while serving ends past its newest snapshot, so here it isn't a fault. Outside a restore it means the last stop was unclean. (`just images-up` won't do here: it takes only the scratch databases `voidforge_dev` and `voidforge_e2e_*`.)

- It refuses a database without its epoch (exit 3). That means the restore missed the `universe` table, so it was partial. Its message suggests re-seeding: **don't**, since a seed would replace the universe you're restoring. Restore again from the backup, into an empty database.
- Players log in as before **only if the original dex data and issuer are intact** (the same `dex` database and `--issuer`): the universe's accounts came back, but their logins are dex's, which this backup doesn't hold. If the `dex` database was lost too, registered players can't log in; see the top of this section.

### Rehearsal: `just backup-drill`

It runs steps 1 to 5 against two scratch stacks of its own (projects `voidforge-drill-source` and `voidforge-drill-restore`, ports 5441 and 5442), never the stack's:
- The source is a universe the eight test bots play on. Its backup is taken while they play, after serve's first periodic snapshot.
- The restore is checked by the hash at B and by every table up to B.
- The restored server must recover to B, then the bots play a minute more on it.
- A truncated backup, a tampered record and a restored copy that lost a snapshot must all fail, and serve must refuse a copy without its epoch.

It needs a dex with the password grant (`E2E_ISSUER`; locally a second stack of your own with the CI config, [README](README.md#a-second-stack-of-your-own), since dex now needs a Postgres beside it, D-071). That dex is the same, untouched, before and after the restore, so the drill tests the universe's restore, **not a recovery of dex's logins**. It takes about 8 minutes, and CI runs it on every pull request.

## Registration's invite

`POST /register` is open only while serve has an invite secret (`--register-invite` or `VOIDFORGE_REGISTER_INVITE`; unset, registration is closed). Generate it, for example with `openssl rand -base64 32`. serve checks only its length (32 to 1,024 bytes) and charset (printable ASCII, no spaces), not its entropy, so `a` repeated 32 times would start. Wrong invites don't count toward the registration cap, so the secret's randomness is the only bound on guessing it ([D-073](../docs/decision-log.md#d-073-post-register-the-invite-the-cap-the-username-table-and-the-half-done-states)).

## Which build is running

Every binary knows the build it is ([D-076](../docs/decision-log.md#d-076-version-info-the-build-identity-version-and-the-trace-resource)):
- **build**: `<branch>.<CI run number>`, for example `main.482`; `local` for anything built outside CI (`cargo build`, `just images`);
- **commit**: the full commit that was checked out and built. On a pull request that is the merge commit CI built, not the branch's head. `unknown` when the build had no git and no commit passed in;
- **release**: `VOIDFORGE_RELEASE` at startup, optional. Unset or empty means no release. Anything other than at most 64 letters, digits, `.`, `_`, `+` or `-` refuses to start (exit 2, naming the variable).

Where to read it:
- `GET /version` on the server and on the web, public and never cached. Each reports its own identity:

  ```sh
  curl -s http://localhost:8080/version
  # {"service":"voidforge-server","build":"main.482","commit":"a1b2c3d…","release":null}
  ```
- `--version` on every binary: `voidforge-server main.482 at a1b2c3d (engine 0.1.0+a1b2c3d4e5f6)`. The server and the replay tool also name the engine build their snapshots record ([D-035](../docs/decision-log.md#d-035-snapshot-codec-header-hash-and-engine-build)), which keeps its 12-character commit.
- An image's labels:

  ```sh
  docker inspect -f '{{json .Config.Labels}}' voidforge-server:local
  ```

  `org.opencontainers.image.revision` is the commit `/version` reports, and `org.opencontainers.image.version` is the build.
- Every trace and metric: see [README, Telemetry](README.md#telemetry).

## When serve stops

`voidforge-server serve` exits with a code that says why (`voidforge-server serve --help` lists them): 0 stopped cleanly, 2 a usage error, 3 refused, 4 an input or database error, recovery or the bind, 6 stopped uncleanly (a second signal, a drain or join timeout, the lost lock). It says why in one ERROR line, `serve stopped`, with `exit` (the code's name), `cause` and `error`; in Loki, `{service_name="voidforge-server"} |= "serve stopped"` finds every one, and with telemetry on, `trace_id=<hex>` names its `serve` trace ([D-079](../docs/decision-log.md#d-079-log-hygiene-one-event-one-line-one-field-convention)).

Grafana's **Voidforge: pipeline and serve presence** dashboard (`vf-pipeline`) shows when serve was present, its stops by cause (and its clean stops), an unclean last stop, and whether the collector was up at the time; the rule `vf-serve-absent` fires about 75 to 105 s after serve's last export, and notifies no one ([D-080](../docs/decision-log.md#d-080-dashboards-and-the-absence-rules)).

| `cause` | Exit | What it means | What to do |
|---|---|---|---|
| `usage` | 2 | A setting was refused before anything started (the token checks, dex's address, the invite) | Fix the flag or variable `error` names |
| `rules` | 4 | The rules can't be read or parsed, or the set has ids the API can't yet show (until slice 72 PR 3 the wire knows only Rules v0's ids; the message names the others) | Check `--rules` |
| `database_url` | 4 | `--database-url` isn't a Postgres URL (the URL is never printed) | Fix the URL |
| `no_universe` | 3 | No universe, no recorded epoch, or one outside the window | `voidforge-server seed`, or the right database |
| `database` | 4 | The database refused or failed while opening or locking the universe. `error` says why: Postgres's message and SQLSTATE (`too many clients already (SQLSTATE 53300)`, `password authentication failed … (SQLSTATE 28P01)`, `database "…" does not exist (SQLSTATE 3D000)`), `the database refused the connection: Connection refused (os error 111)`, the OS's refusal of the connect, or `the pool timed out, and a direct connect didn't answer within 5 s` | Fix the database or its settings |
| `lock_held` | 3 | Another serve holds the universe | Stop it, or leave it serving |
| `recovery_refused` | 3 | Recovery refused the universe: another rules version, rules whose hash is not the universe's pin (`the rules changed: … is pinned to <hash>, but <hash> is loaded`: a set's gameplay values were edited), a universe from before the catalog (`predates the catalog`, snapshot format 1), or no snapshot | Use its rules, or the set whose hash it names. A universe from before the catalog can't be read by this build: it must be reset, which deletes it, so only with its owner's say-so: `just seed-reset` drops and reseeds `voidforge_dev` alone ([D-091](../docs/decision-log.md#d-091-the-engine-on-the-catalog-slice-72-pr-2b)). See the replay tool |
| `recovery_failed` | 4 | A record or snapshot recovery can't use | Check it with `voidforge-replay postgres` |
| `start_failed` | 4 | A runtime, the signal handlers, the engine build or the host's thread didn't start | Read `error` |
| `bind_failed` | 4 | The listener couldn't bind | Free the address, or change `--bind` |
| `lock_lost` | 6 | The universe's lock connection failed (terminated by an administrator, or the connection broke) | Restart; recovery replays the log |
| `lock_watch_late` | 6 | The lock watch ran late past its bound (`elapsed_ms`, `bound_ms`): the process was paused (SIGSTOP, a VM pause) or its runtime blocked | Restart; if it repeats, find what froze it |
| `postgres_silent` | 6 | Postgres didn't answer the lock watch within 5 s, though the watch ran on time | Check Postgres (paused, overloaded, the network) |
| `second_signal` | 6 | A second signal during the shutdown: it stopped without waiting | Restart; recovery replays the log |
| `host_failed` | 6 | The host stopped on an error, its thread failed, or it didn't stop in time | Read `error`; restart |
| `unclean_stop` | 6 | The drain cut requests off, the host or server ended on its own, or the final snapshot isn't confirmed | Restart; recovery replays the log |

A signal before serving gives no ERROR: INFO `stopped before serving; nothing was written`, with the `signal` and the `phase` (opening, locking, recovering).

Two rules read these lines ([D-097](../docs/decision-log.md#d-097-alerts-for-dex-serves-restarts-and-a-corruption-at-start-slice-75)); like the rest, they notify no one:

- **`vf-serve-start-corrupt`** (*serve found the universe unusable at its start*) fires on any `serve stopped` with `cause=recovery_failed` in the last 15 minutes, and clears 15 minutes after the last. The stored data is damaged: don't restart serve on it again. `voidforge-replay postgres` checks the log offline and `voidforge-replay inspect` shows the record at the seq the line names. `recovery_refused` (other rules, no snapshot) doesn't fire it: that's a setting, in the table above.
- **`vf-serve-restarts`** (*serve keeps restarting*) fires on 3 or more serve processes that started their host, or 3 or more logged stops, in 15 minutes. Nothing restarts serve on this stack, so that's a person, a script or a supervisor starting it again and again. vf-pipeline's *serve stops* names each stop's cause; fix the one that repeats before starting again. It clears 15 minutes after the last start or stop.

- **Every exit that can send its telemetry is in Grafana** ([D-078](../docs/decision-log.md#d-078-logs-over-otlp-every-exit-in-grafana-and-the-write-fence)). The exceptions send nothing, or only part, so read their stderr: writes not fenced within 1 s after a lost lock, a signal during the send, a collector still down at the bound, and SIGKILL. In Tempo, `{ name = "serve" && status = error }` finds the failed starts and stops, with the error as an event. In Loki, the same ERROR line is under that trace.
- **A dead collector can't hold the exit:** sending the telemetry takes at most `EXIT_BOUND`, 3 s. When the lock is lost, at most `FENCE_BOUND` (1 s) of that waits for the database writes in flight to end. If that fails, serve exits at once without sending (stderr: `writes not fenced within 1 s`). A signal during the send ends it at once.
- **What reaches Loki when the lock watch stops serve** (G2.5): the `serve stopped` line is logged before the fence and the flush, so it reaches Loki whenever the flush does. When the fence gives up (`outcome=writes_not_fenced`), the line may reach stderr only: a batch export can still run during the 1 s wait. After a pause, serve may survive if the lock's reply wins the race when it resumes: then it logs a WARN `the lock watch ran late; the lock still answered` and carries on. In QA's five live pauses (6.3 s to 30 s, idle and under load) it never did; serve exited 6 every time, so expect `lock_watch_late`.
- **A lost lock (exit 6)** means another serve could take the universe. From the ERROR on, this process writes nothing: the INFO `writes fenced: no append or snapshot in flight` says so, and a write it refuses is at most an INFO with `outcome=fenced` (a skipped snapshot, a refused append, an account not created). Those lines come after the exit's telemetry send has started, so they are on stderr only, never in Loki: Grafana shows the `serve stopped` line (`cause=lock_lost`) and `writes fenced` instead ([D-080](../docs/decision-log.md#d-080-dashboards-and-the-absence-rules)). The leaderboard stops at debug. Its API may still answer reads for up to those 3 s. Every request that could write (`POST /commands`, `POST /register`, a new player's first request) gets 503 `unavailable`, "the server is stopping". A registration already in flight at that moment may be cut off when the process exits, which is the same as a crash: retrying it finishes or reclaims it ([D-073](../docs/decision-log.md#d-073-post-register-the-invite-the-cap-the-username-table-and-the-half-done-states)). Restart it: recovery replays the log.

## When players get "catching up"

`vf-world-behind` (*the world is behind; reads are catching up*, [D-082](../docs/decision-log.md#d-082-host-progress-and-timing-and-the-world-behind-rule)) fires when the world is 1,000 ms or more behind what a read needs, held for 10 s. A read waits 1 s for the host, then is refused with 503 `catching_up`, so players are being refused. It counts from when serve starts serving reads (its listener bound) at the earliest: a restart's own catch-up before that is not "behind", however long, so a deploy doesn't fire it; the downtime is `vf-serve-absent`'s. A catch-up still running once serve is ready shows, climbing from 0. On vf-host:

- **world behind (peak):** how far behind, as the peak of the last 20 to 30 s. It stays raised that long after the world catches up, and the rule resolves about 30 s after.
- **current turn's age** rising with it: one turn is held. That is almost always the database: a lock on `log_records` or a slow append. Look at *slow database calls*, and at the `host.turn` span in Tempo once it ends (`{name="host.turn" && duration > 5s}`): its child `host.keys` or `host.append` names which, and the append's own children (`store.acquire`, `store.begin`, `store.insert`, `store.commit`) name the phase ([D-083](../docs/decision-log.md#d-083-database-calls-and-pools)).
- **CPU throttled** near 100%, and *CPU used* at its *limit*: serve is starved of CPU by its container's or scope's quota. Give it more, or find what else shares the cgroup. Where the files aren't readable (a native Mac process, a terminal's scope without a `cpu` controller) these panels have no data, which is not "not throttled".
- Neither: turns are quick but many, or a slow database answers every turn late; the *turn duration* p99 shows it.

Reading the 503s: vf-api's *5xx by status and cause* panel counts `catching_up`. Before serve serves reads (start-up, replay) or with serve gone, the rule reads **No data**, which Grafana's alertmanager holds as an active `DatasourceNoData` alert: route or mute it on purpose. A whole-process stop (SIGSTOP) exports nothing at all; `vf-serve-absent` covers it.

## When the pools are starved

serve holds three database pools ([D-083](../docs/decision-log.md#d-083-database-calls-and-pools)): **log** (the host's one connection: its key lookups, appends and snapshots), **accounts** (the lookup on every authenticated request; `--accounts-connections`, env `VOIDFORGE_ACCOUNTS_CONNECTIONS`, 1 to 100, default 10) and **usernames** (registration; sqlx's 10). Requests are slow and vf-host's Database row shows:

- **waiting for a connection (peak)** above 0 for minutes, *connections by pool* with *used* at its *max*, and the *connection wait* p99 climbing: the pool is starved. Callers wait for a connection, up to 30 s; then the request fails (*connection timeouts*; the request gets 503 `unavailable`, and serve logs `account lookup failed`).
- Find the cause in a slow request's trace before sizing anything: the `api.request`'s `store.account_lookup` shows whether its time is `store.acquire` (the wait: starved) or `store.select` (each call is slow: Postgres is, and more connections won't help). *slow database calls in traces* lists them.
- **Starved, Postgres quick:** more connections. Raise `--accounts-connections` within what Postgres's `max_connections` leaves after the other pools, dex and your tools, and restart serve.
- **Postgres slow:** locks (`pg_stat_activity`'s `wait_event`), the disk, or the network between them. Waiting rises here too, since every connection is held longer.
- **The log pool** never waits more than a turn at a time (one connection, one turn): a long `store.acquire` under `host.append` is its connection's two checks, sqlx's on the previous call's release and ours before handing it out, each one Postgres round trip, so it grows with Postgres's latency as the statements do (about 400 ms at +0.2 s); a long `store.insert` or `store.commit` is the write itself. *current turn's age* shows a held turn.

The waiting count is a peak held 20 to 30 s, so it stays up that long after the wait ends. A pool not used yet reads 0 used and 0 idle. With serve gone the panels read no data: vf-pipeline's *serve present* says which.

## When Postgres is unhealthy, or filling

Postgres's healthcheck ([D-084](../docs/decision-log.md#d-084-postgres-and-dex-in-the-local-stack)) fails at once and goes unhealthy after about a minute of failing. It says why it failed in `docker inspect --format '{{json .State.Health.Log}}' <the postgres container>`; `just status` says only that it's unhealthy. vf-stack shows the same before it fails:

- `disk: … KiB available …, under …`: the filesystem under Postgres's data. On a Docker named volume that is Docker's own disk, shared with images, build cache and every other volume: `docker system df` shows what holds it. Free space first, then let Postgres write again; nothing here deletes data. The threshold is `VOIDFORGE_PG_MIN_FREE_MB` (default 1024): `VOIDFORGE_PG_MIN_FREE_MB=500 just up` sets it, and recreates postgres.
- `disk: … inodes free …`: the same filesystem, out of inodes (many small files, usually not Postgres's).
- `disk: the check failed: …`: `df` couldn't read the filesystem under Postgres's data, or gave no number (its exit code and first error line follow). The check can't see the disk, so it reports unhealthy rather than guess: look at the filesystem itself (`docker compose exec postgres df -Pk "$PGDATA"`), and at the host's kernel log for I/O errors. `… the inode test is skipped` on an otherwise healthy check means the filesystem keeps no inode count (btrfs, for one); free space is still checked.
- **The disk filled completely and Postgres is down** (`just status`: postgres not running; its log ends `PANIC: could not write to file "pg_wal/…": No space left on device`, then `shutting down`): free space, then `just up`: Postgres replays its WAL on start and keeps every committed row (QA restaged it, D-084).
- `connections: every ordinary slot is taken`: every slot a non-superuser role can use is held. dex can't connect, so logins and registrations fail; serve, as `voidforge`, still can. vf-stack's *connections against the limits* shows how long; `select usename, application_name, state, count(*) from pg_stat_activity group by 1, 2, 3` shows who. Usually a tool left open, or serve's `--accounts-connections` sized above what's left.
- `connections: the table is full`: every slot, the reserved ones too. Nothing new connects, serve included.
- `connections: the check failed: …`: Postgres didn't answer within 2 s, or refused the check for another reason (on the line).

**`vf-pg-disk-low`** (*Postgres's disk is nearly full*, [D-086](../docs/decision-log.md#d-086-the-phase-7-repair-round)) fires before the healthcheck does: free space under twice `VOIDFORGE_PG_MIN_FREE_MB`. Free space now. In the gate's fills the panel fell for 60 to 140 s before Postgres crashed, and a disk filled to the end can leave Postgres unable to write the WAL that recovery needs. The rule reads its threshold over the last hour, so it **keeps firing after a full disk has taken Postgres down**; a lowered `VOIDFORGE_PG_MIN_FREE_MB` takes up to an hour to lower its line (the old one holds until then). If the rule reads **No data**, `VOIDFORGE_PG_MIN_FREE_MB` is invalid or the collector hasn't reached Postgres for an hour (`just logs collector`); with Postgres down, look at the free-space panel: a line at or near zero is the crashed-on-a-full-disk case above.

A panel with no data is the collector not reaching Postgres (`just logs collector`), never a 0.

## When dex errors

First, is dex there? vf-stack's *dex answers its discovery URL* says so every 5 s: *answers*, or *not answering* with `timeout` (dex is paused or hung) or `unreachable` (dex is stopped, or its container is gone). Logins and registrations fail while it doesn't answer: the web's logins by outcome and vf-api's `dex_timeout` and `dex_unavailable` show who felt it. dex logs nothing while it's paused, so its error panels stay empty; only this one shows it. **`vf-dex-down`** (*dex isn't answering its discovery URL*, [D-097](../docs/decision-log.md#d-097-alerts-for-dex-serves-restarts-and-a-corruption-at-start-slice-75)) fires once no probe has answered for 30 s and that has held for 30 s more, about 60 to 70 s after dex stops answering, and notifies no one. It reads **No data** when there's no probe at all: the stack's collector is down (`just logs collector`), not dex.

Only dex's ERROR records whose message is on dex's own constant list reach Loki: the message and an `error.type` class, never its error text, so no email or username leaves the host. vf-stack's *dex errors by class*:

| `error.type` | What it means |
|---|---|
| `storage_unreachable` | dex can't reach Postgres at all (refused, no such host) |
| `storage_connection`, `storage_shutdown` | Postgres dropped dex's connection, or is shutting down (SQLSTATE 08, 57) |
| `storage_auth` | dex's role or password is refused (28): `dex-db` never changes an existing role |
| `storage_missing_database` | dex's database is gone (3D) |
| `storage_resources` | Postgres is out of something: connections, disk, memory (53). See above |
| `storage_other`, `timeout`, `unclassified`, `none` | Another Postgres error, a timeout, another error, or no error field |

*dex records not shipped* counts the rest: `level` (INFO and WARN, normal), `unlisted` (an ERROR whose message isn't on the list: after a dex upgrade, regenerate it, see docs/versions.md), `unparsed` (not dex's text form; dex's start-up failure prints a bare line). For any of them, `just logs dex` has dex's full line, on this host only.

## When Grafana has a hole

Which series have the hole says where the break is:

- **otel-lgtm's own series have it too** (vf-pipeline's *collector present: uptime*, and *collector intake* drawing nothing): otel-lgtm itself stalled or stopped. Everything that tried to export in that time is lost, and serve's stderr says `telemetry export failed`. A stop and start also fires `vf-pipeline-absent` for 15 minutes, saying the data has a gap.
- **Only the apps' data has it** (serve present, the host's gauges, the requests), while otel-lgtm's uptime runs on: the path between them broke, or the apps stopped exporting. Check serve's stderr for `telemetry export failed` and whether serve was running at all (`vf-serve-absent`).
- **Only Postgres's or dex's panels have it:** the stack's collector isn't reading them (`just logs collector`).

## When the log behind a snapshot doesn't replay

serve verifies its own log in the background ([D-085](../docs/decision-log.md#d-085-serves-replay-verifier)): every period (`--verify-every-secs`, env `VOIDFORGE_VERIFY_EVERY_SECS`: 0, or 10 to 86400, default 60; **0 turns it off**) it replays one interval between two snapshots, newest first after each new snapshot, then the rest oldest first, in one read-only transaction on its own connection. It never takes the universe's lock and never changes what serve does: it only reports. vf-host's *Replay verification* row shows it. `just serve` exports to the stack's collector by default. The rule is new in P7.6e: Grafana loads it only after `docker compose -f deploy/compose.yaml restart otel-lgtm` (once, keeping the data).

`vf-replay-diverged` (*the log behind a snapshot doesn't replay*) fires when an interval diverged: a record at or before a snapshot no longer reproduces what it recorded, or no longer decodes at all (*finding* kind `malformed`). Recovery never reads that far back (it starts from the newest snapshot), so serve keeps serving correctly from state it verified at start; the damage is in the history, which a restore from an older snapshot or an audit would read.

1. Note vf-host's *finding* (the seq and its kind) and *coverage and the last interval* (from and to).
2. Run the check by hand, from the same checkout (the same build) for what differs (the record's expected and found values, which never go to telemetry): `DATABASE_URL=<serve's database> just replay postgres --rules <serve's rules> --from <from> --to <to>`. For `just serve` that is `postgres://voidforge:voidforge-local-test-password@localhost:5432/voidforge_dev` and `rules/main` (`rules/v0` under `RULES=v0`, `rules/v0-fast` under `RULES=fast`). Exit 1 is the divergence, with its record.
3. Then the recovery guidance in [Backup and restore](#backup-and-restore): restore the newest backup taken before the damage and verify it (step 4), or keep serving and investigate the record, since the live state is not affected. Report only: nothing here repairs a record.

The other states, which this rule doesn't fire on:

| vf-host shows | It means | Do |
|---|---|---|
| verdict **refused** | replay refused an interval it was told was this build's: a record's build or rules version disagrees with its snapshot. Not damage to the world, but the log isn't what serve thinks it is (D-085 says why it doesn't alert) | the same `just replay postgres … --from <from> --to <to>`: it names the record |
| verdict **off** | `--verify-every-secs 0` | nothing, if meant |
| verdict **none yet** | no interval of this build to verify yet: one snapshot by this build is needed (every 1,000 records, or a clean stop). The interval from the previous build's last snapshot to it verifies | nothing; on a lightly used dev checkout that is usually after the first stop. Every commit is a new build, so coverage restarts after each rebuild |
| *runs by result* `error`, last run old | the verifier couldn't finish a run: usually Postgres slow or unreachable (its 25 s read deadline, 30 s per statement). **Errors that recur every cycle** (the rotation moves on after each, so one comes back once per full pass) can be something the read can't get past instead: run the check by hand on the interval *coverage and the last interval* shows for an error run, or over the whole log (`--from` the oldest snapshot) when it shows none | Postgres first: [When the pools are starved](#when-the-pools-are-starved), [When Postgres is unhealthy](#when-postgres-is-unhealthy-or-filling); then `just replay postgres … --from <from> --to <to>` |
| *finding* kind `malformed` (verdict **DIVERGED**) | a stored record of serve's own build no longer decodes: its JSON was changed into something that isn't a record. The hand check calls the same damage an input error, exit 4, and names the record | step 2 above; the exit 4 is expected here |
| *time since its last run* above *stuck above* (five periods), serve present | the verifier is stuck | serve's log for `verifier`; a restart starts it again |

Known limits: the verdict is not sticky across a restart or a rebuild (a restart re-finds a divergence within one full pass on the same build; a rebuild skips the old build's intervals); intervals another build wrote are skipped, never verified, so a per-commit dev checkout has small coverage; the tail after the newest snapshot isn't covered here (recovery replays and checks it at every start).

## When serve answers server errors

`vf-api-5xx` (*serve is answering server errors*, [D-081](../docs/decision-log.md#d-081-api-and-registration-signals-and-the-5xx-rule)) fires at 3 or more 500, 502 or 504 answers in 5 minutes, held for 1 minute. Its summary names the commonest cause, which is the `error_type` on vf-api's *5xx by status and cause* panel and on each request's `api.request` span:

| `error_type` | What it means | What to do |
|---|---|---|
| `dex_timeout` | dex didn't answer a registration's create in time | Check dex. The username stays held until its grace passes; the same person's retry finishes it |
| `create_timeout` | Hashing and dex together passed the 20 s bound: serve itself may be starved | Check serve's CPU, then dex |
| `dex_unknown` | dex answered the create with an error serve doesn't map | vf-stack's *dex's errors beside serve's* shows dex's own message and class at that moment (P7.6d); `just logs dex` has the full line |
| `dex_refused_valid`, `pending_row_gone`, `bad_dex_id`, `usernames_database` | A registration step that shouldn't fail did; the ERROR `registration failed` has the `outcome` and `error` | Read the line; `usernames_database` is Postgres |
| `panic` | A handler panicked; the 500 kept its route | Find the trace: `{ name = "api.request" && span.error.type = "panic" }`, then its logs. The ERROR's `error` is `a handler panicked at <file>:<line>`, and stderr has `thread '…' panicked at <file>:<line> (its message is withheld, D-086)` (with a backtrace under `RUST_BACKTRACE=1`). The panic's message is never logged or exported, since it can quote stored or user text: go to that line in the source |
| `internal` | Any other unexpected failure; the ERROR line under the trace says what | Read the line |

503s aren't in the rule, so read them on the panel: `catching_up` (the world is behind; P7.6b), `fenced` (a stopping serve), `host_stopped`, `keys_unavailable`, `dex_unavailable`, `in_flight` and `busy` are designed backpressure. Under 20 requests in 5 minutes the rule reads **No data**: with no traffic there's nothing to judge, and `vf-serve-absent` says whether serve is there at all. Grafana's alertmanager holds that state as an active `DatasourceNoData` alert for the rule, so whoever routes these rules decides on purpose whether it notifies. After otel-lgtm is recreated or stopped over 5 minutes, the rule also reads No data for up to 5 minutes: old errors are never counted again.

**A player's refused requests:** in vf-api, type the player's UUID (`/players/me` shows it) in `player`. *A player's refused requests* lists their `api.request` spans with an `error.code`, or in Explore: `{ name = "api.request" && span.player = "<uuid>" && span.error.code != nil }`. Requests carry no player when there was no account to resolve: a 401 (no or a bad token), the limiter's 429 (it answers before the lookup), a refused registration, and an account creation refused by the write fence. **So a search by player misses them:** a player whose token was refused (401 `invalid_token`, `missing_token`) shows nothing there. Read vf-api's *refusals by code (top 10)* for that time instead, and match the time.
