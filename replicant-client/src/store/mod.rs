//! Protocol v2 local store: every DB effect of the sans-IO core, one SQLite transaction each.

use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqliteOwnedBuf, SqlitePoolOptions};
use sqlx::{ConnectOptions, Connection, Row, Sqlite, SqliteConnection, SqlitePool, Transaction};
use uuid::Uuid;

use docs::{LogOrigin, Writer};

use crate::engine::doc::DocEvent;
use crate::engine::list_merge::ListMergeConfig;
use crate::engine::types::{SCOPE_CURATED, SCOPE_OWN};

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const POOL_SIZE: u32 = 4;
const TOMBSTONE_RETENTION_SECS: i64 = 90 * 24 * 3600;
const RESTAMP_DOCUMENTS_USER_ID: &str = "UPDATE documents SET user_id = ?1 WHERE user_id = ?2";
const ADOPT_USER_CONFIG_IDENTITY: &str =
    "UPDATE user_config SET user_id = ?1, identity_adopted = 1 WHERE user_id = ?2";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Db(#[from] sqlx::Error),
    #[error(transparent)]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Uuid(#[from] uuid::Error),
    #[error("document {0} not found")]
    NotFound(Uuid),
    #[error("document {0} is not writable")]
    NotWritable(Uuid),
    #[error("document {0} already exists or was deleted")]
    AlreadyExists(Uuid),
    #[error("no user_config row")]
    NoUserConfig,
    #[error("corrupt row: {0}")]
    Corrupt(String),
    #[error("server user id must not be nil")]
    NilServerUserId,
    #[error("no field-conflict copy with id {0}")]
    NoFieldConflict(i64),
    #[error("no kept copy with id {0}")]
    NoKeptCopy(i64),
    #[error("document {0} is gone; restore its kept copy as a new document")]
    DocumentGone(Uuid),
    #[error("malformed search query: {0}")]
    BadSearchQuery(String),
    /// Migrating v1 sync data failed; the v1 tables are untouched and a backup sits next to
    /// the database.
    #[error("v1 data migration failed: {0}")]
    MigrationFailed(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

impl StoreError {
    /// A newer build migrated this database: it has a migration this build does not know.
    pub fn is_newer_schema(&self) -> bool {
        matches!(
            self,
            StoreError::Migrate(sqlx::migrate::MigrateError::VersionMissing(_))
        )
    }

    pub fn is_migration_failed(&self) -> bool {
        matches!(self, StoreError::MigrationFailed(_))
    }

    /// SQLITE_BUSY: another connection held the lock past the busy timeout.
    pub fn is_busy(&self) -> bool {
        // sqlx reports the extended code, whose low byte is the primary code.
        matches!(self, StoreError::Db(sqlx::Error::Database(db))
            if db.code().and_then(|code| code.parse::<i32>().ok()).is_some_and(|code| code & 0xFF == 5))
    }
}

/// The kept copy a rule wrote just before its notice (`Store::list_recovered`).
#[derive(Debug, Clone, PartialEq)]
pub struct KeptCopy {
    pub recovered_id: i64,
    /// `conflict`, `field_conflict`, `delete_wins`, `became_publication`, `create_rejected`,
    /// `delete_superseded`, `delete_refused` or `delete_publication`. `unmigratable` copies are
    /// written by the v1 migration without a notice.
    pub reason: String,
}

/// An event a rule asked for (`DocOp::Emit`), for the driver to hand to the host.
#[derive(Debug, Clone, PartialEq)]
pub struct DocNotice {
    pub doc_id: Uuid,
    pub event: DocEvent,
    pub kept: Option<KeptCopy>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum IdentityCheck {
    Matches,
    /// First join: local documents and `user_config` were re-stamped from `previous`.
    Adopted {
        previous: Uuid,
    },
    /// This data dir already adopted `local`; a different server id is fatal.
    Drift {
        local: Uuid,
    },
}

pub struct Store {
    pool: SqlitePool,
    options: SqliteConnectOptions,
    /// An in-memory database lasts as long as a connection to it is open, and the pool may close
    /// any of its own.
    anchor: std::sync::Mutex<Option<SqliteConnection>>,
    instance_id: Uuid,
    /// How the per-document rules merge lists; the engine sets it from its config.
    pub(crate) list_merge: ListMergeConfig,
    /// The JSON Pointer titles are read from (`None`: no titles); the engine sets it from its
    /// config and then calls `apply_title_pointer`.
    pub(crate) title_pointer: Option<String>,
}

impl Store {
    pub async fn open(path: &Path) -> StoreResult<Store> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(BUSY_TIMEOUT);
        let pool = SqlitePoolOptions::new()
            .max_connections(POOL_SIZE)
            .connect_with(options.clone())
            .await?;
        let prepared = async {
            v1_data::back_up_v1_database(&pool, path).await?;
            prepare(&pool).await
        };
        if let Err(error) = prepared.await {
            pool.close().await;
            return Err(error);
        }
        Ok(Store {
            pool,
            options,
            anchor: std::sync::Mutex::new(None),
            instance_id: Uuid::new_v4(),
            list_merge: ListMergeConfig::default(),
            title_pointer: None,
        })
    }

    /// A store with no files. `saved` is what `snapshot` returned, or `None` for a new store.
    /// Every connection opened with its options shares the one database.
    pub async fn open_in_memory(saved: Option<&[u8]>) -> StoreResult<Store> {
        #[cfg(target_os = "wasi")]
        crate::sqlite_web::install_mutexes();
        // memdb shares databases whose name starts with a slash.
        let options = SqliteConnectOptions::new()
            .filename(format!("/replicant-{}", Uuid::new_v4()))
            .vfs("memdb")
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Memory)
            .busy_timeout(BUSY_TIMEOUT);
        let mut anchor = options.connect().await?;
        if let Some(saved) = saved {
            restore(saved, &mut anchor).await?;
        }
        let pool = SqlitePoolOptions::new()
            .max_connections(POOL_SIZE)
            .connect_with(options.clone())
            .await?;
        if let Err(error) = prepare(&pool).await {
            pool.close().await;
            return Err(error);
        }
        Ok(Store {
            pool,
            options,
            anchor: std::sync::Mutex::new(Some(anchor)),
            instance_id: Uuid::new_v4(),
            list_merge: ListMergeConfig::default(),
            title_pointer: None,
        })
    }

    /// The whole database as bytes, for `open_in_memory`.
    pub async fn snapshot(&self) -> StoreResult<Vec<u8>> {
        Ok(self.pool.acquire().await?.serialize(None).await?.to_vec())
    }

    /// Awaits every connection's shutdown.
    pub async fn close(&self) {
        self.pool.close().await;
        let anchor = self.anchor.lock().ok().and_then(|mut anchor| anchor.take());
        if let Some(anchor) = anchor {
            let _ = anchor.close().await;
        }
    }

    /// Identifies this engine's writes in the change log; new on every open.
    pub fn instance_id(&self) -> Uuid {
        self.instance_id
    }

    pub(crate) fn writer(&self, origin: LogOrigin) -> Writer {
        Writer {
            instance_id: self.instance_id,
            origin,
        }
    }

    pub async fn user_id(&self) -> StoreResult<Uuid> {
        read_user_id(&mut *self.pool.acquire().await?).await
    }

    /// Gives a new data dir a provisional identity (the server's id is adopted at the first
    /// join) and returns the data dir's client id.
    pub async fn ensure_user_config(&self, server_url: &str) -> StoreResult<Uuid> {
        let mut tx = self.begin().await?;
        let existing: Option<String> =
            sqlx::query_scalar("SELECT client_id FROM user_config LIMIT 1")
                .fetch_optional(&mut *tx)
                .await?;
        let client_id = match existing {
            Some(client_id) => Uuid::parse_str(&client_id)?,
            None => {
                let client_id = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO user_config (user_id, client_id, server_url, identity_adopted) \
                     VALUES (?, ?, ?, 0)",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(client_id.to_string())
                .bind(server_url)
                .execute(&mut *tx)
                .await?;
                client_id
            }
        };
        tx.commit().await?;
        Ok(client_id)
    }

    /// The title `content` has under this store's title pointer.
    pub fn title_of(&self, content: &Value) -> Option<String> {
        docs::title_of(content, self.title_pointer.as_deref())
    }

    /// When the titles were derived from another pointer (or never recorded), recomputes every
    /// document's title and the search index from `title_pointer`, and records it. Returns
    /// whether it recomputed.
    pub async fn apply_title_pointer(&self) -> StoreResult<bool> {
        let pointer = self.title_pointer.as_deref().unwrap_or("");
        let mut tx = self.begin().await?;
        let recorded: Option<String> =
            sqlx::query_scalar("SELECT title_pointer FROM user_config LIMIT 1")
                .fetch_optional(&mut *tx)
                .await?
                .flatten();
        if recorded.as_deref() == Some(pointer) {
            return Ok(false);
        }
        let rows = sqlx::query("SELECT id, content FROM documents")
            .fetch_all(&mut *tx)
            .await?;
        for row in rows {
            let id: String = row.try_get("id")?;
            let title = serde_json::from_str::<Value>(&row.try_get::<String, _>("content")?)
                .ok()
                .and_then(|content| self.title_of(&content));
            sqlx::query("UPDATE documents SET title = ? WHERE id = ?")
                .bind(title)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        let searchable: i64 = sqlx::query_scalar(reads::HAS_SEARCH_CONFIG)
            .fetch_one(&mut *tx)
            .await?;
        if searchable != 0 {
            sqlx::query("DELETE FROM documents_fts")
                .execute(&mut *tx)
                .await?;
            sqlx::query(reads::REBUILD_FTS_INDEX)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("UPDATE user_config SET title_pointer = ?")
            .bind(pointer)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// The join's user id against this data dir: adopt it if none was ever adopted.
    pub async fn check_identity(&self, server_user_id: Uuid) -> StoreResult<IdentityCheck> {
        if server_user_id.is_nil() {
            return Err(StoreError::NilServerUserId);
        }
        let mut tx = self.begin().await?;
        let row = sqlx::query("SELECT user_id, identity_adopted FROM user_config LIMIT 1")
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NoUserConfig)?;
        let local = Uuid::parse_str(&row.try_get::<String, _>("user_id")?)?;
        let adopted = row.try_get::<i64, _>("identity_adopted")? != 0;
        let check = if local == server_user_id {
            if !adopted {
                sqlx::query(ADOPT_USER_CONFIG_IDENTITY)
                    .bind(server_user_id.to_string())
                    .bind(local.to_string())
                    .execute(&mut *tx)
                    .await?;
            }
            IdentityCheck::Matches
        } else if !adopted {
            sqlx::query(RESTAMP_DOCUMENTS_USER_ID)
                .bind(server_user_id.to_string())
                .bind(local.to_string())
                .execute(&mut *tx)
                .await?;
            sqlx::query(ADOPT_USER_CONFIG_IDENTITY)
                .bind(server_user_id.to_string())
                .bind(local.to_string())
                .execute(&mut *tx)
                .await?;
            IdentityCheck::Adopted { previous: local }
        } else {
            IdentityCheck::Drift { local }
        };
        tx.commit().await?;
        Ok(check)
    }

    /// A write transaction. `IMMEDIATE` takes the write lock up front, so a read-then-write
    /// never fails with `SQLITE_BUSY` when another process committed in between.
    pub(crate) async fn begin(&self) -> StoreResult<Transaction<'static, Sqlite>> {
        Ok(self.pool.begin_with("BEGIN IMMEDIATE").await?)
    }
}

/// Copies a saved database into the shared one open on `to`. `sqlite3_deserialize` on `to` itself
/// would detach it from the other connections.
async fn restore(saved: &[u8], to: &mut SqliteConnection) -> StoreResult<()> {
    let mut from = SqliteConnectOptions::new()
        .filename(":memory:")
        .connect()
        .await?;
    from.deserialize(None, SqliteOwnedBuf::try_from(saved)?, true)
        .await?;
    let result = unsafe {
        use libsqlite3_sys::{
            sqlite3_backup_finish, sqlite3_backup_init, sqlite3_backup_step, sqlite3_errcode,
        };
        let mut from = from.lock_handle().await?;
        let mut to = to.lock_handle().await?;
        let to = to.as_raw_handle().as_ptr();
        let main = b"main\0".as_ptr().cast();
        let backup = sqlite3_backup_init(to, main, from.as_raw_handle().as_ptr(), main);
        if backup.is_null() {
            sqlite3_errcode(to)
        } else {
            sqlite3_backup_step(backup, -1);
            sqlite3_backup_finish(backup)
        }
    };
    from.close().await?;
    if result != libsqlite3_sys::SQLITE_OK {
        return Err(StoreError::Corrupt(format!(
            "saved store (SQLite error {result})"
        )));
    }
    Ok(())
}

async fn prepare(pool: &SqlitePool) -> StoreResult<()> {
    sqlx::migrate!("./migrations").run(pool).await?;
    v1_data::migrate_v1_data(pool).await?;
    sqlx::query("INSERT OR IGNORE INTO subscriptions (scope) VALUES (?), (?)")
        .bind(SCOPE_OWN)
        .bind(SCOPE_CURATED)
        .execute(pool)
        .await?;
    let now = now_unix();
    sqlx::query("DELETE FROM tombstones WHERE deleted_at < ?")
        .bind(now - TOMBSTONE_RETENTION_SECS)
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) fn now_unix() -> i64 {
    chrono::Utc::now().timestamp()
}

/// `documents` timestamps stay RFC 3339: v1 readers parse them.
pub(crate) fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// The data dir's user. Writes read it inside their own transaction: another process's first
/// join may have re-stamped it since this process last looked.
pub(crate) async fn read_user_id(conn: &mut SqliteConnection) -> StoreResult<Uuid> {
    let user_id: Option<String> = sqlx::query_scalar("SELECT user_id FROM user_config LIMIT 1")
        .fetch_optional(&mut *conn)
        .await?;
    Ok(Uuid::parse_str(&user_id.ok_or(StoreError::NoUserConfig)?)?)
}

pub mod change_log;
mod docs;
mod feed;
mod reads;
mod recovered;
mod uploads;
mod v1_data;
mod writes;

pub use docs::is_json_pointer;
pub use reads::{ParkedDocument, StoredDocument};
pub use recovered::RecoveredCopy;

#[cfg(test)]
pub(crate) mod test_support;

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    #[tokio::test]
    async fn ensure_user_config_creates_one_provisional_row_and_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("fresh.sqlite3"))
            .await
            .unwrap();
        let first = store.ensure_user_config("ws://one").await.unwrap();
        let again = store.ensure_user_config("ws://two").await.unwrap();
        assert_eq!(first, again, "one client id per data dir");
        assert_eq!(count(&store, "SELECT COUNT(*) FROM user_config").await, 1);
        assert_eq!(
            count(
                &store,
                "SELECT COUNT(*) FROM user_config WHERE identity_adopted = 0"
            )
            .await,
            1,
            "the server's id is adopted at the first join"
        );
        store.user_id().await.unwrap();
        store.close().await;
    }

    #[tokio::test]
    async fn an_in_memory_store_is_shared_with_its_change_log_reader() {
        let store = Store::open_in_memory(None).await.unwrap();
        store.ensure_user_config("ws://one").await.unwrap();
        let mut reader = change_log::ChangeLogReader::open(&store, now_unix())
            .await
            .unwrap();
        let id = store
            .create_document(None, serde_json::json!({"a": 1}))
            .await
            .unwrap();
        let change_log::LogRead::Docs(changes) = reader.read(now_unix()).await.unwrap() else {
            panic!("the log was not trimmed");
        };
        assert_eq!(
            changes.iter().map(|c| c.doc_id).collect::<Vec<_>>(),
            vec![id]
        );
        reader.close().await.unwrap();
        store.close().await;
    }

    #[tokio::test]
    async fn a_snapshot_reopens_with_the_same_documents_and_user() {
        let store = Store::open_in_memory(None).await.unwrap();
        let client = store.ensure_user_config("ws://one").await.unwrap();
        let user = store.user_id().await.unwrap();
        let id = store
            .create_document(None, serde_json::json!({"a": 1}))
            .await
            .unwrap();
        let saved = store.snapshot().await.unwrap();
        store.close().await;

        let again = Store::open_in_memory(Some(&saved)).await.unwrap();
        assert_eq!(again.user_id().await.unwrap(), user);
        assert_eq!(
            again.ensure_user_config("ws://one").await.unwrap(),
            client,
            "one client id per data dir"
        );
        let document = again.get_document(id).await.unwrap().unwrap();
        assert_eq!(document.content, serde_json::json!({"a": 1}));
        // The restored store is shared and writable like a new one.
        again
            .create_document(None, serde_json::json!({"a": 2}))
            .await
            .unwrap();
        assert_eq!(again.count_documents().await.unwrap(), 2);
        again.close().await;
    }

    #[tokio::test]
    async fn in_memory_stores_are_separate() {
        let one = Store::open_in_memory(None).await.unwrap();
        let two = Store::open_in_memory(None).await.unwrap();
        one.ensure_user_config("ws://one").await.unwrap();
        one.create_document(None, serde_json::json!({}))
            .await
            .unwrap();
        assert_eq!(two.count_documents().await.unwrap(), 0);
        one.close().await;
        two.close().await;
    }

    #[tokio::test]
    async fn damaged_saved_bytes_are_refused() {
        assert!(Store::open_in_memory(Some(b"not a database"))
            .await
            .is_err());
        let store = Store::open_in_memory(None).await.unwrap();
        let mut saved = store.snapshot().await.unwrap();
        store.close().await;
        saved[..16].fill(0);
        assert!(Store::open_in_memory(Some(&saved)).await.is_err());
    }

    #[tokio::test]
    async fn a_database_from_a_newer_build_is_reported_as_newer_schema() {
        let t = temp_store().await;
        exec(
            &t.store,
            "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
             VALUES (99, 'from a newer build', 1, x'00', 0)",
        )
        .await;
        t.store.close().await;
        let error = Store::open(&t.path())
            .await
            .err()
            .expect("a newer schema must not open");
        assert!(error.is_newer_schema(), "{error}");
    }

    #[tokio::test]
    async fn open_applies_the_v2_schema_in_wal_mode() {
        let t = temp_store().await;
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&t.store.pool)
            .await
            .unwrap();
        assert_eq!(mode, "wal");
        for table in [
            "outbox",
            "change_log",
            "change_log_readers",
            "subscriptions",
            "doc_scopes",
            "tombstones",
            "recovered",
        ] {
            let sql = format!(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '{table}'"
            );
            assert_eq!(count(&t.store, &sql).await, 1, "{table}");
        }
        let cursors: Vec<(String, i64)> =
            sqlx::query_as("SELECT scope, cursor FROM subscriptions ORDER BY scope")
                .fetch_all(&t.store.pool)
                .await
                .unwrap();
        assert_eq!(
            cursors,
            vec![
                ("collection:curated".to_string(), 0),
                ("own".to_string(), 0)
            ]
        );
    }

    #[tokio::test]
    async fn first_join_adopts_the_server_identity_then_later_ids_drift() {
        let t = temp_store().await;
        let provisional = Uuid::from_u128(0x1);
        let server = Uuid::from_u128(0x2);
        seed_user(&t.store, provisional, false).await;
        sqlx::query(
            "INSERT INTO documents (id, user_id, content, created_at, updated_at) \
             VALUES (?, ?, '{}', '2026-01-01T00:00:00+00:00', '2026-01-01T00:00:00+00:00')",
        )
        .bind(Uuid::from_u128(0xD0C1).to_string())
        .bind(provisional.to_string())
        .execute(&t.store.pool)
        .await
        .unwrap();

        assert_eq!(
            t.store.check_identity(server).await.unwrap(),
            IdentityCheck::Adopted {
                previous: provisional
            }
        );
        assert_eq!(t.store.user_id().await.unwrap(), server);
        let owned_by_server = format!("SELECT COUNT(*) FROM documents WHERE user_id = '{server}'");
        assert_eq!(count(&t.store, &owned_by_server).await, 1);
        assert_eq!(
            t.store.check_identity(server).await.unwrap(),
            IdentityCheck::Matches
        );
        assert_eq!(
            t.store.check_identity(Uuid::from_u128(0x3)).await.unwrap(),
            IdentityCheck::Drift { local: server }
        );
    }

    #[tokio::test]
    async fn matching_first_join_marks_the_identity_adopted() {
        let t = temp_store().await;
        seed_user(&t.store, ME, false).await;
        assert_eq!(
            t.store.check_identity(ME).await.unwrap(),
            IdentityCheck::Matches
        );
        assert_eq!(
            t.store.check_identity(Uuid::from_u128(0x3)).await.unwrap(),
            IdentityCheck::Drift { local: ME }
        );
    }

    #[tokio::test]
    async fn check_identity_rejects_a_nil_server_user_id() {
        let t = temp_store().await;
        assert!(matches!(
            t.store.check_identity(Uuid::nil()).await,
            Err(StoreError::NilServerUserId)
        ));
    }

    #[tokio::test]
    async fn open_trims_expired_tombstones_but_keeps_recovered_copies() {
        let t = temp_store().await;
        let now = now_unix();
        sqlx::query(
            "INSERT INTO tombstones (doc_id, server_seq, deleted_at) VALUES ('old', 1, ?), ('new', 2, ?)",
        )
        .bind(now - 91 * 24 * 3600)
        .bind(now)
        .execute(&t.store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO recovered (doc_id, content, reason, recovered_at) VALUES ('old', '{}', 'conflict', ?)",
        )
        .bind(now - 31 * 24 * 3600)
        .execute(&t.store.pool)
        .await
        .unwrap();
        t.store.close().await;

        let reopened = Store::open(&t.path()).await.unwrap();
        assert_eq!(count(&reopened, "SELECT COUNT(*) FROM tombstones").await, 1);
        assert_eq!(
            count(&reopened, "SELECT COUNT(*) FROM recovered").await,
            1,
            "a kept copy stays until the user dismisses it"
        );
    }

    #[tokio::test]
    async fn default_subscriptions_come_back_on_open() {
        let t = temp_store().await;
        sqlx::query("DELETE FROM subscriptions WHERE scope = 'collection:curated'")
            .execute(&t.store.pool)
            .await
            .unwrap();
        t.store.close().await;
        let reopened = Store::open(&t.path()).await.unwrap();
        assert_eq!(
            count(&reopened, "SELECT COUNT(*) FROM subscriptions").await,
            2
        );
    }
}
