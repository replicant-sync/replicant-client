# Changelog

## 0.9.0 - 2026-12-06

- C API 1.2:
  - Each document's JSON has `frozen` (a following publication whose author stopped sharing it) and
    `scopes` (the sync scopes it is in, sorted). Frozen needs replicant-server 0.6.0; older servers
    work, with `frozen` always false.
  - A document's scope-membership change now produces a `DocumentChanged` event.
  - `ReplicantConfig.extra_scope_templates`: scopes to subscribe to besides `own` and
    `collection:curated`, one template per line, with `{user_id}` replaced by the user id on each
    join (e.g. `collection:added:{user_id}`).
  - `replicant_sign_request` returns the four signed headers for a request the host sends itself.
    The path must already be percent-encoded and normalized.
  - `replicant_signed_request` signs and sends the request, and returns the status and body. Native
    builds only (not wasm), and it blocks the calling thread for the round trip. `base_url` must be
    an origin (https, or http for localhost and 127.0.0.1).
  - New result `ErrorNotSignedIn = -17`: no credentials are stored.
- The wire-contract fixture (`v2_frames.json`) is refreshed with the server's `frozen` field.

## 0.8.2 - 2026-12-04

- Android: release assets `replicant-sdk-<version>-android-arm64.tar.gz` and `-android-x86_64.tar.gz`
  with `include/` and the static `lib/libreplicant_client.a`, built for API level 28. WebSocket TLS on
  Android is rustls with the webpki roots; other platforms are unchanged.

## 0.8.1 - 2026-12-04

Packaging release: no API or behaviour change.

- Linux x64: the 0.8.0 library crashed apps linked with Ubuntu 24.04's GNU ld (2.42) on their first
  database open. It was built on Ubuntu 26.04, whose assembler marks a push in the bundled SQLite in a
  way ld 2.42 links as a call. The linux-x64 archive is built on Ubuntu 24.04 again, and the release
  fails if the library has such a push (`scripts/check_linux_relocations.sh`). Other platforms are
  unchanged.

## 0.8.0 - 2026-12-03

- The bundled SQLite is now 3.54.1 (was 3.46.0), via sqlx 0.9 and `libsqlite3-sys` 0.40. This fixes
  CVE-2026-119375. Building from source needs Rust 1.94 or later.
- Dependencies updated to clear the security audit (openssl, rustls, quinn and others).
  `serde_json` is pinned to 1.0.146 because later versions format floats differently, which would
  change the content hashes shared with the server.
- Browser build (`wasm32-wasip1-threads`) for Reflex web apps: release asset
  `replicant-sdk-<version>-web-wasm32.tar.gz` with `include/`, `lib/libreplicant_client_web.a`
  and `js/replicant-ws.js`, the host's WebSocket import module. The store lives in memory.
- C API 1.1: `ReplicantConfig.saved_store` opens a store from saved bytes (web only),
  `replicant_store_snapshot` and `replicant_bytes_free` save it, and `replicant_set_credentials`
  signs in where there is no enrollment flow.

## 0.7.2 - 2026-10-19

- Windows: opening a 0.6 data dir no longer fails with `ErrorMigrationFailed`. The
  backup copy taken before migrating was flushed through a read-only handle, which
  Windows refuses (access denied), so no 0.6 library could be migrated there.

## 0.7.1

Packaging release: no API or behaviour change.

- New release asset `replicant-sdk-v0.7.1-ios-xcframework.tar.gz`: `include/` and a
  static `lib/libreplicant_client.xcframework` with arm64 device and arm64 simulator
  slices, built for iOS 16.0.
- `FetchReplicant.cmake` links the xcframework when `CMAKE_SYSTEM_NAME` is `iOS`
  (needs CMake 3.28+).
- The release workflow runs by hand (`workflow_dispatch`) to build and upload the
  archives without publishing a release.

## 0.7.0 - 2026-10-01

### Breaking: protocol v2 and C API v2 (server 0.5.0 required)
- One engine per data dir per process, shared by every handle; `replicant_create` takes a `ReplicantConfig` and never waits on the network.
- New: `replicant_get_state`, `replicant_reconnect`, `replicant_abi_version` (C API v2 is ABI 1.0: `REPLICANT_ABI_VERSION_MAJOR`/`MINOR`), the C++ wrapper `replicant.hpp`, Kept copies (`replicant_list_recovered`, `replicant_dismiss_recovered`, `replicant_restore_document`, `replicant_restore_fields`), `replicant_list_parked`, `DatabaseChanged`, `IdentityAdopted`, `EventOrigin::OtherProcess`, results `ErrorNewerSchema`, `ErrorMigrationFailed`, `ErrorBusy`, `ErrorWrongThread`, `ErrorNoCallbacks`, `ErrorDocumentGone`, `ErrorBufferTooSmall`, `ErrorTokenRejected`, `ReplicantConfig.list_merge`, `struct_size` on `ReplicantConfig` and `ReplicantState`, error code `Diverged` (and `DeleteRefused` reserved), kept-copy reasons `delete_superseded`, `delete_refused`, `delete_publication` and `unmigratable`.
- Error codes: 1002 `InvalidSignature`, 2001 `ConnectionFailed`, 2002 `Timeout`, 2102 `InvalidTimestamp`, 3001 `MissingParams`, 3002 `TopicUserMismatch` and 5001 `UpdateConflict` are gone (a host that still matches them never sees them). Renamed, same number: 1001 `InvalidApiKey` → `AuthInvalid`, 1003 `CredentialNotEnrolled` → `NotEnrolled`, 2101 `TimestampExpired` → `ClockSkew`.
- Removed from callbacks and reads: `IdentityChanged`, `author_name`, `document_count`, `sync_revision`; `user_id` is now `owner_id` in callbacks and in the document JSON of `replicant_get_document`, `replicant_get_all_documents` and `replicant_search_documents`. C constants of the result, error-code, event and origin enums carry their type name as a prefix.
- Changed: `DocumentChanged` replaces Created/Updated; callbacks carry owner, author, visibility, read-only, document ids and kept copies on errors, and conflict reasons; deletes are conditional (a newer version from another device undoes a delete, reported as `ConflictDetected` `delete_superseded`); `replicant_enroll_claim` takes the data dir, stores the credentials itself and returns only the user id; one callback per kind (registering again replaces it), and callbacks run only on the thread that first registered; `create_document_with_id` refuses an existing or deleted id.
- An engine halted as signed out, or on refused credentials (`AuthInvalid`, `AccountDisabled`, `identity_drift`), re-reads the stored credentials every 3 s, so a sign-in in another process (the standalone app) reaches open plugins within about 3 s. Credentials the server refused are not tried again until they change. A sign-out while halted on a credential or account refusal reports `NotEnrolled`. Stored credentials that can never be read (key file missing, credentials not decryptable) count as signed out: `NotEnrolled`.
- Removed: the v1 client, `replicant-core`, `replicant-seed`, the JUCE wrapper; `replicant_store_credentials`, `replicant_load_credentials` and `REPLICANT_CREDENTIAL_MAX_LEN` (secrets never cross the C API: sign in with `replicant_enroll_claim`, sign out with `replicant_clear_credentials`, and read sign-in status from `replicant_get_state` and `replicant_get_user_id`).
- The first open migrates a v1 database, after copying it to `<database>.v1-backup` (or `<database>.v1-backup-<unix seconds>` when that exists; a backup is never replaced, and a second is written only for a file restored from a backup); rows it cannot read are kept as `unmigratable` copies. After that, older builds cannot open it (`VersionMissing`): upgrade the app and every plugin format together and quit hosts before installing.
- Titles: the library knows no content keys. `ReplicantConfig.title_pointer` (a JSON Pointer, e.g. `"/title"`) names the string that is a document's `title` in reads, callbacks, kept copies and the `title:` search field; without it every title is null. The server's title is no longer used. Every process on a data dir must pass the same pointer: the shared-engine check (`ErrorConfigMismatch`) covers handles in one process only, so a different pointer in another process is not detected. Each launch with a different pointer recomputes every title and the search index, and titles end up mixed while both run (migration 016 records the pointer used).

### Tests and CI
- The interop suite runs against a v2 Phoenix server (pinned at server 0.5.0) through `test/run_phoenix_interop_local.sh`: sync order, two devices, offline edits, merges, numbers, curated documents, auth, identity, two online processes on one data dir, and recovery from a connection that silently stops passing data. The harness uses its own throwaway database (`replicant_interop_v2`, set with `INTEROP_DB_NAME`) and never touches the server's `replicant_server_test`.
- CI: an `interop` job runs this suite against a v2 server. A `release-link` job on Linux, macOS and Windows links a consumer binary with dead-strip and strip, then checks that it still carries `replicant-client-version=<version>` and resolves the bundled `sqlite3_*` symbols. The macOS job also counts the library's threads.
- Removed: `.gitlab-ci.yml`.

## 0.6.4

Patch release: no API change. Event timing changes for hosts that relied on the
start-up events (#45).

- ConnectionSucceeded and SyncCompleted are emitted only when they happen.
  `replicant_create` no longer emits them after background init, so an offline
  engine or a local-only engine (no API key, or a database that never adopted an
  identity) reports neither. SyncCompleted comes only from the server's
  `SyncComplete` and is always preceded by SyncStarted, including after a
  reconnect.
- The engine is usable before it announces a connection. Start-up is split into
  connect and start, so documents written by the host during start-up are
  uploaded by the initial sync instead of staying pending until the next
  reconnect.
- A failed initial sync leaves a working client: upload protection is cleared,
  failed sends release their in-flight entry, and the failure is reported as
  SyncError.
- The reconnection monitor stops on shutdown, and a shut-down client stays
  disconnected even when a reconnect handshake completes after `shutdown()`.

## 0.6.3

Patch release: `replicant_destroy` keeps its signature and stays non-blocking,
and the new wait entry point is purely additive, so no API change.

Release with `cargo release 0.6.3`, naming the version explicitly: `cargo release
patch` would produce 0.6.2, and that tag already exists — v0.6.2 points at a CI
commit that carried no version bump, which is also why `Cargo.toml` still reads
0.6.1.

- `replicant_destroy` now actually tears the instance down instead of just
  dropping it, and the teardown closes both sqlite pools and joins the threads
  the handle started (DEV-1118). Previously destroy was a plain drop: the tokio
  runtime went down (cancelling the background init task) and the pools were
  dropped without being closed, leaving sqlx's per-connection worker threads —
  which sqlx spawns detached and never joins — running code inside the caller's
  module. A host that unloaded the module at that point faulted on an unmapped
  image: a `0xC0000005` in Entonal Studio 2's CLAP plugin about one
  clap-validator run in nine, but only in the validator's parallel mode, where
  several processes contend on one database and SQLITE_BUSY keeps a worker alive
  past the instance that started it.

  The teardown waits for the background init task (rather than cancelling it
  mid-connect), awaits `Pool::close()` on both pools, and drops the runtime so
  its workers are joined. It runs on a dedicated `replicant-shutdown` thread and
  is deliberately unbounded, because every bound would mean abandoning a pool
  mid-close — the very thing it exists to prevent.

  `replicant_destroy` keeps its signature and stays non-blocking: it starts that
  teardown and returns at once, so a plugin host can call it on a UI thread
  during a scan or project close without being stalled by another process's lock.
  A `replicant_create` that fails now also closes the pool it opened, since no
  handle comes back for anyone to destroy.

- New `bool replicant_destroy_and_wait(handle, timeout_ms)`: same teardown, but
  waits up to `timeout_ms` for it and returns whether it finished — `true` means
  no Replicant thread is left and unloading the module is safe. `0` does not wait
  at all; `UINT32_MAX` waits in effect indefinitely. Additive; for standalone
  apps and tests. Plugins should keep using `replicant_destroy`.

- Because `replicant_destroy` is fire-and-forget, Replicant-owned threads can
  briefly outlive it, so a caller that a host can unload MUST pin its own module:
  Windows `GetModuleHandleExW` with `GET_MODULE_HANDLE_EX_FLAG_PIN`, POSIX
  `dlopen(RTLD_NOLOAD | RTLD_NODELETE)` on its own image. That is now the
  documented primary defence (see `replicant.h`), not a workaround — the pools
  being closed and joined shrinks the window from seconds to microseconds, it
  does not remove it, because sqlx exposes no way to join its worker threads.

- **Upgrading without pinning is a regression.** 0.6.2's destroy dropped the
  handle, which joined the tokio runtime's threads before returning and left only
  sqlx's workers running — forever. This one returns with the background init,
  both pools, the runtime's threads and the sqlx workers all still live, and then
  closes and joins them. Total hazard duration goes down; exposure at the moment
  destroy returns goes up. The pin is what covers it.

- `replicant_destroy` returning early means the outgoing instance may still be
  writing to the database for a moment, so a host that re-instantiates
  immediately can meet sqlite contention, and `replicant_create` returns NULL if
  that outlasts the 5s busy timeout. `replicant_destroy_and_wait` avoids the
  overlap. Documented on both calls in `replicant.h`.

- `Client::shutdown` closes its pool before touching the socket. The `ws_client`
  guard is held across un-timed network sends by live background tasks, so making
  it a precondition would let a half-open socket keep every sqlx worker thread
  alive for the life of the process — the failure this change exists to remove.
  The socket is now released best-effort with a 500ms bound.

- sqlite worker threads are now named `replicant-sqlite-N` and counted, so the
  next crash dump says whose threads they are.

- The destruction contract is documented where integrators actually read it:
  `replicant.hpp`'s `Client`, whose `unique_ptr` deleter is what calls
  `replicant_destroy`, not only the generated `replicant.h`.

- A `Client` whose construction fails now closes the pool it opened instead of
  dropping it un-closed, which left one unjoined sqlite worker thread per
  connection running for the life of the process. Same fix as for a failed
  `replicant_create`, on the background path — and this is the failure mode the
  crash was reported against: parallel instances whose migrations outlast
  sqlite's busy timeout.

## 0.6.2 - 2026-09-13

- CI publishes a linux-arm64 SDK asset. No library changes; the tag carried no
  version bump, so `Cargo.toml` remained at 0.6.1.

## 0.6.1 - 2026-09-02

- Release macOS libs now pin `MACOSX_DEPLOYMENT_TARGET` per architecture
  (10.15 for x86_64, 11.0 for arm64) so the universal `libreplicant_client.a`
  no longer triggers "was built for newer macOS version" link warnings in
  hosts targeting older deployment targets (DEV-1079).

## 0.6.0 - 2026-09-01

Document events carry an origin flag (#44). All workspace crates move to 0.6.0 together.

### Breaking

- Document events now carry their origin. `DocumentEventCallback` in
  `replicant.h` takes a new `ReplicantEventOrigin origin` argument before
  `context`, so every C/C++ callback must be updated; the JUCE wrapper's
  `onDocumentCreated`/`onDocumentUpdated`/`onDocumentDeleted` gained the same
  trailing parameter. In Rust, `SyncEvent::Document{Created,Updated,Deleted}`
  gained an `origin: EventOrigin` field, and
  `emit_document_{created,updated}_with_attribution` / `emit_document_deleted`
  take it explicitly.
- `origin` is `Local` when this client wrote the document itself and `Remote`
  when the change was applied from the server (a broadcast from another client
  or instance, or a sync pass). Events for a client's own writes are still
  emitted — separate clients over one database depend on them — so a consumer
  that only cares about changes made elsewhere must check `origin` rather than
  comparing content. (#44)

## 0.5.0 - 2026-08-28

Sync-base verification (DEV-1037). All workspace crates move to 0.5.0 together.

### Breaking

- `DocumentUpdated` payload handling changed. `ServerMessage::DocumentUpdatedResponse`
  now carries `reason`, `current_revision`, `current_content` and `current_hash`, and
  `update_document` returns the structured rejection instead of a stringified error.
  Consumers that matched on the old error string must move to the typed fields.
- New C-ABI error code `UpdateConflict = 5001` (`replicant.h`). A `hash_mismatch`
  that cannot be rebased is now surfaced to the host as this code, where it
  previously appeared as a generic error. `5xxx` means unresolved divergence:
  show it to the user and do not retry.

### Fixed

- Broadcast apply is guarded and idempotent, checks revision continuity, and
  verifies the content hash after applying.
- Targeted resync via the server's `get_document` op (own and public documents)
  with bounded retries, replacing full-sync fallbacks on a revision gap.
- An upload rejected with `hash_mismatch` rebases the queued patch and resends,
  capped at three attempts per document per session; beyond that the document
  enters a durable `Conflict` state whose content keeps following the server
  until the next local edit.
- The offline queue holds a single row per document carrying the cumulative diff
  against the stored base, so a batch of offline edits flushes as one patch
  against the revision the server actually holds.
- Server echoes of a client's own broadcasts are deferred while that document
  has an upload in flight.
- Adopting writes clear the sync queue in the same transaction as the
  compare-and-swap, so a crash cannot leave a document written but still queued.

### Testing

- `three_client_convergence_torture`: three replicas of one user run 30 seeded,
  randomized, interleaved operations with one replica toggling offline twice,
  then must converge bit-identically with the server. Set `TORTURE_SEED` to
  replay or explore an interleaving.
- The Phoenix interop harness now pins `replicant-server` at `dad45e5` by default.
