# Plan 6 research: traces in TimescaleDB, and the OTLP receiver

Private note (2026-12-21). Never linked from `docs/`. Written for plan 6
after the owner's decision of 2026-12-21: "Sekisho stores traces in
TimescaleDB", in the same PostgreSQL as everything else. Audit records stay
in Sekisho's own monthly-partitioned tables (settled); traces are extra
detail joined by request ID. Sekisho was read at `c6b8aad`; agentgateway at
`v1.8.1` with `git show` (checkout untouched). Nothing was built or run.
Tracing facts already in `plan-6-agentgateway-and-codebase.md` (A1, A3) are
referred to, not redone.

Legend: **[src]** read in source at the named ref; **[docs]** vendor
documentation fetched today; **[search]** only from a search-engine summary,
not fetched page by page; **[est]** my estimate; **[exp]** needs an
experiment.

---

## 1. PostgreSQL 19 support

**PostgreSQL 19** was released on **2026-11-19**; the current minor is
19.0; supported until 2031-11-19 (postgresql.org versioning page, fetched
2026-12-21) **[docs]**. RC1 was 2026-10-15, RC2 2026-11-12; the GA moved
from 2026-10-29 **[search]**.

**TimescaleDB, latest release 2.32.3 (2026-12-10)** supports **PostgreSQL
16, 17 and 18** only:

- CHANGELOG on `main`: 2.29.0 (2026-07-28) removed PostgreSQL 15; "This
  release supports PostgreSQL 16, 17, and 18" **[src]**. 2.32.1
  (2026-11-19) needs it for 18.7/17.12/16.16; older 2.32 patches break the
  job scheduler on those minors **[docs]**.
- No 2.32.x release and no Docker image supports 19: Docker Hub has 0 tags
  matching `pg19` for `timescale/timescaledb` and `timescale/timescaledb-ha`
  (queried 2026-12-21; newest are `2.32.3-pg18`, `pg18.7-ts2.32.3`)
  **[docs]**. 2.32.3's `CMakeLists.txt` still refuses majors above 18 unless
  built with `-DEXPERIMENTAL` (it even says "15, 16, 17 and 18", a stale
  message) **[src]**.
- **On `main` (version.config `2.33.0-dev`, head `dc8715d793`,
  2026-12-10), PostgreSQL 19 is supported:** the build gate is
  "TimescaleDB only supports PostgreSQL 16, 17, 18 and 19" **[src]**. PG19
  work has been merged since July (PRs #10206, #10220, #10229, #10234,
  #10395, #10675 "Adjust PG19 code for PG19beta4", #10882 "Switch PG19 tests
  to 19rc1", #11147, #11159, #11168, #11200, #11227, all closed 2026-07 to
  2026-11) **[src]**, and some PG19 fixes were backported to 2.32.x
  (#11175). There is **no `.unreleased` entry announcing PG19 support and no
  published date or roadmap** I could find.
- History of the lag from a PostgreSQL GA to the TimescaleDB release that
  supports it (CHANGELOG **[src]**): 16 → 2.13.0, 75 days; 17 → 2.17.0, 12
  days; 18 → 2.23.0, 34 days. 19 is at 32 days today. Minor releases have
  come about monthly (2.29 07-28, 2.30 09-08, 2.31 10-20, 2.32 11-11), so a
  2.33.0 with PG19 in January 2027 is plausible, **but not announced**.
- Managed services lag further: none lists TimescaleDB on 19 today (section
  3). Third-party trackers say the same (PGDG has no
  `postgresql-19-timescaledb` package; CNPG extension collections have no
  PG19 target) **[search]**.

**Options while 19 is unsupported:**

1. Move Sekisho's PostgreSQL pin from 19 to 18 for the whole database (one
   database, so the trace store can't be on another major). This undoes the
   PG19 pin; I did not check whether any migration already relies on a
   PG19-only feature.
2. Store traces with **native range partitioning** on 19, with a schema a
   hypertable could later take over (section 4, option c).
3. Wait for 2.33.0 (or whichever release adds 19), then also wait for it to
   reach the images and the managed services Sekisho's users run.

## 2. Licensing

TimescaleDB ships two parts **[src, `LICENSE` and `tsl/LICENSE-TIMESCALE`
on `main`]**: code outside `tsl/` is Apache-2.0; code in `tsl/` is under
the **Timescale License (TSL)** ("Posted Date: September 24, 2020"; Tiger
Data's docs now call it the "Tiger Data License"), built into separate
`-tsl` shared objects. `timescaledb.license` is `timescale` by default, or
`apache` in an `APACHE_ONLY` build (`src/license_guc.h`, 2.32.3) **[src]**;
the `-oss` image tags and PGDG's `+dfsg` packages are Apache-only.

**Which feature is where** (Tiger Data's editions page, fetched 2026-12-21,
undated) **[docs]**:

| Feature | Apache-2.0 | TSL ("Community") |
|---|---|---|
| `create_hypertable`, chunks, chunk exclusion, `show_chunks`, `set_chunk_time_interval`, `add_dimension`, size functions | yes | yes |
| **`drop_chunks`** (manual retention) | **yes** | yes |
| `time_bucket`, `first`, `last`, `histogram`, `approximate_row_count` | yes | yes |
| Informational views (`timescaledb_information.*`) | yes | yes |
| `add_retention_policy` (automatic retention) | no | yes |
| `add_job`, `alter_job`, `run_job` (its scheduler) | no | yes |
| Compression / columnstore ("Hypercore"), `add_columnstore_policy` | no | yes |
| Continuous aggregates and their policies | no | yes |
| `reorder_chunk`, `move_chunk`, `split_chunk`, SkipScan | no | yes |
| `time_bucket_gapfill`, `locf`, percentiles, `time_weight` | no | yes |
| Tiered storage (object storage) | not in the table; a Tiger Cloud feature, not in the self-hosted extension | |

**What the TSL forbids** (§2.2): using TSL software "to provide
time-sharing services or database-as-a-service services, or … any form of
software-as-a-service … in which the TSL Licensed Software is offered or
made available to third parties to provide time-series database functions
or operations, other than as part of Your Value Added Products or
Services". Free uses: **internal use** (§2.1(a): no exposure of its DDL or
DML interfaces to anyone outside the licensee), and **"Value Added Products
or Services"** (§2.1(b), §3.10): a product that is not primarily a database,
adds substantial value of a different nature, and whose users are
"prohibited, either contractually or technically, from defining,
redefining, or modifying the database schema". Distributing TSL binaries
inside such a product requires telling customers the TSL applies and giving
them the TSL text or its URL (§2.1(b)(1)). Derivative works of TSL code may
not be distributed except in binary form inside a value-added product.

**Can an Apache-2.0 product require or recommend the TSL edition?**
Sekisho doesn't include or link TimescaleDB code; it would only send SQL to
a server the operator installs. That doesn't change Sekisho's own licence.
But:

- **Requiring** TSL features makes Sekisho, as shipped, unusable on
  everything that offers only the Apache edition (Azure, Neon, Aiven, Crunchy
  PGO, CNPG's official image; section 3) and pushes every user into a
  non-open-source licence. That conflicts with "open-source control plane"
  and with CNCF-style packaging (CNPG declines TSL images for that reason
  **[search]**).
- **Recommending** it is fine for self-hosters' internal use. An operator
  who runs Sekisho **as a service for other organizations** is likely a
  "Value Added Service" (Sekisho isn't a database and its users can't run
  DDL), but that is a legal reading, not mine to make: the docs must tell
  them to check it.
- **What the docs must say** if TimescaleDB is used at all: which features
  Sekisho calls and that they are all in the Apache-2.0 edition (or, if any
  aren't, that they need the TSL edition, which is not open source); that
  the TSL forbids offering TimescaleDB to third parties as a database
  service; that the try-it Compose file uses the `-oss` image (or, if it uses
  the default image, that its TSL part is under the TSL); and to set
  **`timescaledb.telemetry_level = off`**: TimescaleDB sends telemetry to
  `telemetry.timescale.com` by default (`SEND_TELEMETRY_DEFAULT ON`, level
  `basic`, 2.32.3 `CMakeLists.txt`, `src/telemetry/telemetry.h`) **[src]**.
  Sekisho's privacy stance means its own Compose file should set it off.

**Inside the Apache-only build, Sekisho could use:** hypertables,
`drop_chunks` called by Sekisho's own retention loop, `time_bucket`, chunk
exclusion. Not compression, continuous aggregates or the job scheduler. In
practice that is what native partitioning with Sekisho's own partition
maintenance already gives (section 4).

## 3. Availability

| Where | TimescaleDB? | Edition | Highest PG with it | Source |
|---|---|---|---|---|
| Amazon RDS for PostgreSQL | no (not in the extension tables for 15–19) | | | AWS extension list, fetched 2026-12-21 **[docs]** (the page is long; tables for 14 and older weren't read) |
| Aurora PostgreSQL | no | | | **[search]**, not checked page by page |
| Google Cloud SQL | no (pg_partman is) | | page covers 9.6–18 | Cloud SQL extensions page, fetched 2026-12-21 **[docs]** |
| AlloyDB | no | | | **[search]** |
| Azure Database for PostgreSQL flexible server | yes, preload required | Apache-2.0 | 18 (2.24.0); **19: "Not supported"** | Microsoft Learn, updated 2026-07-13, fetched 2026-12-21 **[docs]** |
| Supabase | deprecated: PG15 projects only, must be dropped before PG17 | Apache-2.0 | 15 | Supabase docs **[search]** |
| Neon | yes | Apache-2.0 ("Compression is not supported") | 18 (2.31.0); "isn't available on Postgres 19 yet" | Neon docs, last updated 2026-11-25 **[docs]** |
| Aiven | yes | Apache-2.0 (TSL calls fail with `not supported under the current license "ApacheOnly"`) | 18 (2.30.2 default) | Aiven docs **[search]** |
| Tiger Cloud (Timescale Cloud) | yes | full | 18 (its compatibility table) | **[search]**; its default PG for new services not confirmed |
| Crunchy PGO (5.8.10, 6.0.4) | yes, in `crunchy-postgres` | Apache-2.0 | 18 (2.31.0) | Crunchy components page **[search]** |
| CloudNativePG | official extension image `timescaledb-oss` (image volume, needs PG18's `extension_control_path`, CNPG ≥ 1.27) | Apache-2.0 | 18 only (2.32.0) | `cloudnative-pg/postgres-extensions-containers` `timescaledb-oss/metadata.hcl` at `e3740a200e` (2026-12-16) **[src]**; TSL builds are third-party images **[search]** |
| `timescale/timescaledb` | yes | `-oss` tags Apache, others TSL | pg18 | Docker Hub, 2026-12-21 **[docs]** |
| `timescale/timescaledb-ha` | yes (Patroni, toolkit) | `-oss` tags Apache, others TSL | pg18 | Docker Hub, 2026-12-21 **[docs]** |

Everywhere, TimescaleDB must be in `shared_preload_libraries` (a server
restart). Without it, `CREATE EXTENSION timescaledb` ends the session with
**FATAL** "extension "timescaledb" must be preloaded" (2.32.3
`src/extension_utils.c`) **[src]**. The extension is **`trusted = true`**
(`timescaledb.control.in`) **[src]**, so a non-superuser with `CREATE` on
the database can create it once it is preloaded.

**What this means for Sekisho's deployments (design 9.13):**

- **Try it (Docker Compose):** Sekisho chooses the image, so it could switch
  `postgres:19` to `timescale/timescaledb:<v>-pg18-oss`, but only by leaving
  PostgreSQL 19 (no pg19 image exists).
- **Helm with an external PostgreSQL:** the operator's database decides. The
  three largest managed services (RDS/Aurora, Cloud SQL/AlloyDB) have no
  TimescaleDB at all; Azure, Neon, Aiven, Crunchy and CNPG have only the
  Apache edition, and none on 19 today.

## 4. Design options

Common facts for all three:

- Migrations are `sqlx::migrate!("./migrations")` run by `Store::migrate`
  on one connection with `lock_timeout = 0`, numbered `0001`–`0025`
  (`crates/sekisho-store/src/lib.rs:144-166`) **[src]**. sqlx runs each file
  in a transaction and checksums the file, not its outcome. No migration
  creates an extension today (none uses `CREATE EXTENSION`) **[src]**.
- Tests: `sekisho-testkit::store()` starts `GenericImage::new("postgres",
  "19")` with `fsync=off` (`crates/sekisho-testkit/src/lib.rs:100-140`);
  `e2e/docker-compose.yml` and the `Makefile` also use `postgres:19`
  **[src]**.
- Retention: whichever store, **Sekisho must run its own retention loop**:
  `add_retention_policy` and `add_job` are TSL-only, and the audit's
  monthly partitions (settled) already need a partition-maintenance job.
- The 14-day rule (`.cargo/config.toml`) covers crates. A Docker image is not
  a crate, but the same caution applies: a TimescaleDB release that adds PG19
  should be at least 14 days old before Sekisho pins it (agentgateway v1.8.1
  was the one exception, D246, D288).

### (a) Require TimescaleDB

- Migrations: a new migration runs `CREATE EXTENSION IF NOT EXISTS
  timescaledb` (fails FATAL without preload, which kills the migration
  connection) and `create_hypertable`. Every install must preload it.
- Retention: `drop_chunks('trace_spans', older_than => …)` from Sekisho's
  loop (Apache) or `add_retention_policy` (TSL only).
- Testing: testkit would need a TimescaleDB image; none exists for 19.
- Compose: switch to a TimescaleDB image, today only on 18.
- Helm: rules out RDS, Aurora, Cloud SQL, AlloyDB and Supabase, and every
  service on 19.
- **Not possible on PostgreSQL 19 today.** Only workable by moving the pin
  to 18.

### (b) Use it when present, native partitions otherwise

- Migrations: static SQL can't depend on a runtime test, so the migration
  that creates the table must branch in a `DO` block: if `timescaledb` is in
  `pg_extension` (the operator created it) → plain table +
  `create_hypertable`; else → `PARTITION BY RANGE (start_time)`. The two
  tables are created differently, so the choice is fixed when that
  migration first runs; switching later is a data migration (new table,
  copy, swap). Sekisho must **never** run `CREATE EXTENSION` itself (FATAL
  without preload) and can't read `shared_preload_libraries` as a
  non-superuser (`GUC_SUPERUSER_ONLY`, PG 19 `guc_parameters.dat`)
  **[src]**: it should only detect an extension that the operator created,
  plus a setting (`SEKISHO_TRACE_STORE=auto|timescaledb|postgres`) and a
  startup check that refuses to start on a mismatch.
- Unique keys: both need the time column in every unique index (true for
  partitioned tables and for hypertables), so one schema fits both.
- Retention: two code paths, `drop_chunks` vs detach-and-drop partitions;
  the partition path also needs "create next partitions ahead".
- Testing: both paths must be tested, and the TimescaleDB path only on a
  pg18 image: a second database image and suite outside the PG19 pin.
- Compose: either path. Helm: works everywhere.
- What it buys with the Apache edition: automatic chunk creation (no
  partition precreation) and nothing else Sekisho needs. Compression and
  continuous aggregates only with the TSL edition, self-hosted, today on 18.

### (c) Native partitions only

- Migrations: one ordinary migration (`PARTITION BY RANGE (start_time)`,
  daily partitions). No extension, no preload, no superuser step, nothing
  for operators to do.
- Retention: the same partition-maintenance job the audit tables need
  (create partitions a few days ahead; `DETACH PARTITION … CONCURRENTLY`,
  then `DROP TABLE`), so one mechanism for audit and traces.
- Testing: `postgres:19` as today. Compose and Helm unchanged; works on
  every managed PostgreSQL.
- No new image to pin.
- Lost against TimescaleDB TSL: compression (smaller disk) and continuous
  aggregates (fast dashboards). For a table kept 30 days and read by request
  ID, neither matters much; daily totals already come from the spend tables.

### Recommendation

**(c) for plan 6, with the schema kept hypertable-compatible, so (b) can be
added later without changing queries.** Reasons:

1. The decision as stated (TimescaleDB in the same PostgreSQL) **can't run
   on PostgreSQL 19 today**: no release, image or managed service supports
   19, and no date is announced. (a) means giving up the PG19 pin.
2. Where TimescaleDB is available at all, it is mostly the Apache edition,
   which adds nothing over native partitions for Sekisho: retention,
   compression and aggregates are TSL. Sekisho has to write its own
   retention loop either way.
3. Requiring or defaulting to TSL features would tie an Apache-2.0 product
   to a non-open-source licence and exclude the biggest managed services.
4. (b) doubles the migration, retention and test paths for automatic chunk
   creation only.

So "store traces in a time-series layout in the same PostgreSQL" is kept;
"TimescaleDB" becomes an optional backend for later (when a release on 19
is at least 14 days old and someone wants TSL compression). This
changes the owner's decision, so it needs the owner's word (rule 6) and a
D-number (rule 5).

To keep (b) open: every unique index includes `start_time`; no foreign keys
into the trace table; all queries filter on a time range; retention behind
one trait with `drop_partitions` now and `drop_chunks` later.

## 5. Trace schema and the OTLP receiver

### What to keep

agentgateway emits one `Server` span per request at its end, plus child
spans (MCP upstream calls, outbound policy calls) flushed with it
(earlier note A1). Sekisho needs only the request span. Keep a span only if
it has no parent from the gateway's own trace **or** carries
`sekisho.request_id`; drop the rest and count them. The D309 MCP hop gives
two request spans (public and inner route): keep both, with `route`, and
let the join show both **[exp]**: check whether the inner route sees
`extproc.sekisho_request`.

The gateway adds the join key with CEL in `frontendPolicies.tracing.attributes`:
`sekisho.request_id: extproc.sekisho_request`. Sampling must be
`randomSampling: true` and `parentNotSampled: true` (earlier note A1);
even then the BatchSpanProcessor drops when its queue is full and the gRPC
exporter never retries, so traces are best-effort enrichment.

### Schema (PostgreSQL 19, native partitions)

```sql
CREATE TABLE trace_spans (
    start_time      timestamptz NOT NULL,          -- span start, partition key
    duration_us     bigint      NOT NULL CHECK (duration_us >= 0),
    trace_id        bytea       NOT NULL CHECK (length(trace_id) = 16),
    span_id         bytea       NOT NULL CHECK (length(span_id) = 8),
    parent_span_id  bytea                CHECK (length(parent_span_id) = 8),
    request_id      text,                           -- sekisho.request_id, the join key
    name            text        NOT NULL CHECK (length(name) <= 128),
    kind            smallint    NOT NULL,           -- OTLP SpanKind
    status_code     smallint    NOT NULL,           -- 0 unset, 1 ok, 2 error
    error_type      text        CHECK (length(error_type) <= 64),
    route           text        CHECK (length(route) <= 128),
    http_status     smallint,
    protocol        text        CHECK (length(protocol) <= 16),   -- llm, mcp, a2a, http
    retry_attempt   smallint,
    response_model  text        CHECK (length(response_model) <= 128),
    finish_reasons  text[]      CHECK (cardinality(finish_reasons) <= 8),
    ttft_ms         integer,                        -- agw.ai.time_to_first_token
    tpot_us         integer,                        -- agw.ai.time_per_output_token
    attrs           jsonb       CHECK (pg_column_size(attrs) <= 2048),
    received_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (start_time, trace_id, span_id)
) PARTITION BY RANGE (start_time);

CREATE INDEX ON trace_spans (request_id, start_time) WHERE request_id IS NOT NULL;
CREATE INDEX ON trace_spans USING brin (start_time);
```

- `attrs` holds only **allow-listed** attributes that have no column
  (e.g. `gen_ai.operation.name`, `gen_ai.provider.name`, `mcp.method.name`,
  `gen_ai.tool.name`, `a2a.method`, `a2a.task.state`, `mcp.error.code`),
  each string cut to 256 characters; everything else is dropped and
  counted. Not stored: token counts and cost (Sekisho's own are in the
  audit; the gateway's cost is catalog cost), `jwt.sub`, `src.addr`,
  `http.path` query strings, headers, any body or message attribute.
- The primary key makes OTLP's duplicate deliveries harmless
  (`ON CONFLICT DO NOTHING`; OTLP spec "Duplicate Data").
- Spans with `start_time` older than the retention window or more than 5
  minutes in the future are rejected (no partition to hold them).
- Daily partitions, created 3 days ahead.

**Volume [est]:** one kept row per gateway request, about 400–600 bytes of
heap with the indexes (fixed columns ~150 B, text ~100 B, `attrs` ~200 B
typical). 100,000 requests a day ≈ 50–60 MB a day; 1,000,000 ≈ 0.5–0.6 GB a
day. Inbound, before filtering, a span is a few KB with ~60 attributes, and
a batch is up to 512 spans (≈1–2 MB uncompressed).

**Retention (our call):** traces in the **Usage** class's window but with
their own, shorter default: **30 days, range 1–90 days, never longer than
the Usage class** (plan-6-standards.md's three classes: Security 365,
Usage 90, Spend 400). The legal hold pauses it like the others.

### What the receiver must do (OTLP spec, opentelemetry-proto v1.12.0, 2026-12-04; trace signal Stable)

Both transports **[docs: `docs/specification.md` at the release]**:

- Support no compression and **gzip** ("All server components MUST
  support"). agentgateway v1.8.1 doesn't compress: its `opentelemetry-otlp`
  is built without `gzip-*` features, and its own gRPC exporter never calls
  `send_compressed` **[src]**. Gzip is still required by the spec.
- **Limit the request size after decompression**: the spec recommends a
  64 MiB default, configurable. Sekisho's only sender batches ≤512 spans,
  so **8 MiB, configurable**, is enough. Over it: HTTP **413**; gRPC
  `RESOURCE_EXHAUSTED`, non-retryable.
- An empty request → success.
- **Full success:** `ExportTraceServiceResponse` with `partial_success`
  unset. **Partial success:** set `partial_success.rejected_spans` and an
  English `error_message` (e.g. "12 spans rejected: start time outside the
  retention window"). The client must not retry it. Spans Sekisho drops on
  purpose (child spans, attributes outside the allow-list) are accepted, not
  rejected; count them in Sekisho's own metrics, and optionally say so in
  `error_message` with `rejected_spans = 0`.
- **Throttling/overload:** HTTP **429** (per-sender limit) or **503**
  (insert queue full / database down) with **`Retry-After`** in seconds;
  gRPC `UNAVAILABLE` (optionally `RetryInfo`). Retryable codes for
  clients: 408, 429, 502, 503, 504. agentgateway's gRPC exporter doesn't
  retry, so throttled batches are lost: acceptable for enrichment.
- **Bad data:** HTTP **400** with a protobuf `google.rpc.Status` body;
  gRPC `INVALID_ARGUMENT`. Every 4xx/5xx HTTP body is a protobuf `Status`.
- Response size ≤ 4 MiB (trivial here).

OTLP/HTTP specifics: `POST /v1/traces`; `Content-Type:
application/x-protobuf` on request and answer (the answer uses the
request's type). JSON (`application/json`) is a SHOULD; agentgateway
sends only protobuf, so answer **415** to JSON in release 1 and say so.
HTTP/1.1 and HTTP/2 both allowed. Default port 4318 (gRPC 4317), but
Sekisho can use its own listeners.

OTLP/gRPC specifics: service
`opentelemetry.proto.collector.trace.v1.TraceService/Export`; set tonic's
`max_decoding_message_size` to the same 8 MiB and accept gzip.

**Where to listen:** gRPC on the existing gRPC hooks listener (9081),
agentgateway's default protocol (`grpc`); HTTP `/v1/traces` on the
services listener (9082) if `protocol: http` is wanted. Both of
agentgateway's exporters go through its policy client, so backend
`backendAuth` and `backendTLS` apply (`trc.rs` `PolicyGrpcSpanExporter`,
`PolicyOtelHttpClient`) **[src]**.

### Rust crates

`Cargo.lock` has `tonic` 0.14.6, `tonic-prost` 0.14.6, `tonic-prost-build`
0.14.6, `prost` 0.14.4, `prost-types` 0.14.4, `protox` 0.10.0, `axum`
0.8.9, `tower-http` 0.6.11, `hyper` 1.12.0. There is **no
`opentelemetry-*` crate and no compression crate** (`flate2`,
`miniz_oxide`, `crc32fast`, `async-compression`) **[src]**.

- **Protos: vendor them into `sekisho-proto`**, as the Envoy and Dex protos
  are (`build.rs`: `protox::compile` + `tonic_prost_build`, server only):
  from opentelemetry-proto **v1.11.1** (2026-09-29, older than 14 days; or
  v1.12.0, 2026-12-04, also over 14 days today) `collector/trace/v1/trace_service.proto`,
  `trace/v1/trace.proto`, `common/v1/common.proto`,
  `resource/v1/resource.proto` (Apache-2.0), plus googleapis
  `google/rpc/status.proto` for HTTP error bodies (`any.proto` is already
  vendored). The crate `opentelemetry-proto` 0.33.1 (2026-10-09) would work
  with tonic/prost 0.14 but always pulls `opentelemetry` and
  `opentelemetry_sdk` (non-optional dependencies on crates.io) **[docs]**:
  not worth it.
- **Gzip:** tonic's `gzip` feature (uses `flate2`); for HTTP, read the
  body with a cap on compressed bytes, then `flate2::read::GzDecoder` with
  `take(limit + 1)` so the decompressed size is bounded (413 past it).
  New indirect crates: `flate2` 1.1.11 (2026-11-06), `miniz_oxide` 0.9.1
  (2026-03-13), `adler2` 2.0.1, `crc32fast` 1.5.6 (2026-11-24); all are
  over 14 days old today **[docs: crates.io API]**. Run
  `pin-versions.sh --lock --since HEAD` after the lockfile changes.
  `tower-http`'s `decompression-gzip` would add `async-compression` too,
  and doesn't bound the inflated size by itself: not recommended.

## 6. Security of the receiver

- **Who may send:** today the hook listeners are protected only by the
  network, and the services listener by two secrets made on first start
  and sealed in the database (`docs/running.md`). The receiver writes
  data admins will read, so it needs more than the network: **a bearer
  secret** made the same way and rendered into the gateway's config as
  `frontendPolicies.tracing.policies.backendAuth.key` (a file reference,
  so rotation reloads it, per the schema's description) **[src: schema]**;
  compared in constant time; 401 / `UNAUTHENTICATED` otherwise. mTLS
  through `backendTLS` once Sekisho's listeners speak TLS (plan 8). Whether
  `backendAuth` is really applied on the trace channel is **[exp]**.
- **Per-sender limits:** a token bucket per authenticated sender (e.g.
  2,000 spans/s, burst 10,000), a bounded insert queue (e.g. 10,000 rows),
  batched inserts; 429 or 503 with `Retry-After` when full. Max 10,000
  spans per request.
- **Cardinality and attribute abuse:** fixed columns plus an allow-list;
  unknown keys dropped; strings cut to 256 characters; at most 32
  attributes kept in `attrs`, ≤ 2 KiB; `name`, `route` and model names
  bounded; no column built from a free attribute key, so no unbounded
  indexes. Times outside the window rejected.
- **Nothing secret or personal stored:** no prompts, completions, bodies,
  headers, tokens, keys, `jwt.sub` or client addresses (the allow-list
  enforces it even if someone adds a CEL attribute on the gateway). Who did
  what is in the audit row, joined by `request_id`.
- **What an admin sees:** on an audit row, a "gateway detail" panel:
  gateway duration, time to first token, time per output token, retry
  attempt, response model, finish reasons, status and error type, route;
  or "no trace" (sampling, drops or old). A receiver health line: spans
  accepted, dropped on purpose, rejected, throttled, last batch time, per
  sender. Reading traces is an audit read (Security class, as
  plan-6-standards.md says for audit reads). Users see the same detail on
  their own requests only.

## What I could not verify

- A date or plan for TimescaleDB's first release with PG19 (none published).
- Aurora, AlloyDB, Supabase, Aiven, Tiger Cloud and Crunchy were read from
  search summaries, not their pages; RDS tables for 14 and older weren't
  read.
- Whether any Sekisho migration already needs PG19 (relevant only if the
  pin moves to 18).
- agentgateway: that `backendAuth` reaches the trace channel; that the inner
  MCP route carries `extproc.sekisho_request`; the HTTP exporter's retry
  behaviour.
- The size and volume figures are estimates, not measurements.
- The TSL reading for operators offering Sekisho as a service is a reading
  of the text, not legal advice.

## Sources (fetched 2026-12-21)

- PostgreSQL versioning policy, postgresql.org/support/versioning (19.0,
  2026-11-19).
- timescale/timescaledb: releases page; tags 2.32.1, 2.32.3; `main` at
  `dc8715d793` (`CMakeLists.txt`, `version.config`, `CHANGELOG.md`,
  `.unreleased/`); 2.32.3 `timescaledb.control.in`, `src/license_guc.h`,
  `src/extension_utils.c`, `src/guc.c`, `src/telemetry/telemetry.h`;
  `tsl/LICENSE-TIMESCALE` (posted 2020-09-24); `LICENSE`; GitHub search of
  PRs and issues for "PG19".
- Docker Hub tags API for `timescale/timescaledb` and
  `timescale/timescaledb-ha`.
- Tiger Data, "Compare TimescaleDB editions" (undated).
- AWS RDS PostgreSQL extensions list; Google Cloud SQL extensions page;
  Microsoft Learn extension versions (updated 2026-07-13); Neon timescaledb
  page (updated 2026-11-25); search summaries for Supabase, Aiven, Tiger
  Cloud, Crunchy PGO, AlloyDB, Aurora.
- cloudnative-pg/postgres-extensions-containers at `e3740a200e`
  (2026-12-16), `timescaledb-oss/metadata.hcl`.
- PostgreSQL `REL_19_STABLE` `src/backend/utils/misc/guc_parameters.dat`.
- open-telemetry/opentelemetry-proto `docs/specification.md` at v1.12.0
  (2026-12-04); release list.
- crates.io API: `flate2`, `miniz_oxide`, `crc32fast`, `adler2`,
  `opentelemetry-proto`, `async-compression`.
- agentgateway `v1.8.1`: `Cargo.toml`, `crates/agentgateway/src/telemetry/trc.rs`,
  `schema/config.json`.
- Sekisho `c6b8aad`: `Cargo.lock`, `crates/sekisho-store/src/lib.rs`,
  `crates/sekisho-testkit/src/lib.rs`, `crates/sekisho-proto/build.rs`,
  `e2e/docker-compose.yml`, `docs/running.md`, design 9.11 and 9.13,
  `.private/research/plan-6-agentgateway-and-codebase.md`,
  `.private/research/plan-6-standards.md`.
