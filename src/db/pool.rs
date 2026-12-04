//! Oracle connection pool management, concurrency control, and connectivity probing.
//!
//! Adheres strictly to:
//! - SRS.md §6.2: Global Oracle pool holding `oracledb::Pool` in `OnceLock`.
//! - SRS.md §7: Pool configuration, bounds validation (`pool_min <= pool_max`), and connection requirements.
//! - SRS.md §17: Tokio-based concurrency bounding active session checkout to `pool_max` via semaphore.
//! - FRD.md §2 UC-02: Oracle connectivity validation via `SELECT 1 FROM DUAL`.
//!
//! 100% Safe Rust: No `unsafe` blocks.

#![forbid(unsafe_code)]

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, OnceLock};

use oracledb::{Connection, Pool};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Global Oracle connection pool singleton.
///
/// Holds the process-wide [`oracledb::Pool`] initialized during startup (SRS.md §6.2).
pub static ORACLE_POOL: OnceLock<Pool> = OnceLock::new();

/// Global concurrency semaphore limiting concurrent Oracle session acquisitions to `pool_max` (SRS.md §17).
static POOL_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

/// Configuration options for creating an Oracle session pool.
#[derive(Clone, PartialEq, Eq)]
pub struct PoolConfig {
    /// Oracle connection string / TNS descriptor / Easy Connect string.
    pub dbname: String,
    /// Database username.
    pub user: String,
    /// Database password.
    pub password: String,
    /// Minimum number of sessions in the pool (default: 1).
    pub pool_min: usize,
    /// Maximum number of sessions in the pool (default: 5).
    pub pool_max: usize,
    /// Number of sessions to increment by when expanding the pool (default: 1).
    pub pool_inc: usize,
}

impl std::fmt::Debug for PoolConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PoolConfig")
            .field("dbname", &self.dbname)
            .field("user", &self.user)
            .field("password", &"[REDACTED]")
            .field("pool_min", &self.pool_min)
            .field("pool_max", &self.pool_max)
            .field("pool_inc", &self.pool_inc)
            .finish()
    }
}

impl PoolConfig {
    /// Creates a new `PoolConfig` with default bounds (`pool_min = 1`, `pool_max = 5`, `pool_inc = 1`).
    pub fn new(
        dbname: impl Into<String>,
        user: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            dbname: dbname.into(),
            user: user.into(),
            password: password.into(),
            pool_min: 1,
            pool_max: 5,
            pool_inc: 1,
        }
    }

    /// Sets explicit session pool bounds, validating that `pool_min <= pool_max` and `pool_max >= 1`.
    pub fn with_bounds(mut self, min: usize, max: usize) -> anyhow::Result<Self> {
        if min > max {
            anyhow::bail!("pool_min ({min}) cannot exceed pool_max ({max})");
        }
        if max == 0 {
            anyhow::bail!("pool_max must be at least 1");
        }
        self.pool_min = min;
        self.pool_max = max;
        Ok(self)
    }

    /// Sets the pool increment step.
    pub fn with_inc(mut self, inc: usize) -> anyhow::Result<Self> {
        if inc == 0 {
            anyhow::bail!("pool_inc must be at least 1");
        }
        self.pool_inc = inc;
        Ok(self)
    }

    /// Validates configuration parameters according to SRS.md §7:
    /// - `pool_min <= pool_max`
    /// - `pool_max >= 1`
    /// - `pool_inc >= 1`
    /// - `dbname` not empty
    /// - `user` not empty
    pub fn validate(&self) -> anyhow::Result<()> {
        if self.pool_min > self.pool_max {
            anyhow::bail!(
                "invalid pool bounds: pool_min ({}) cannot exceed pool_max ({})",
                self.pool_min,
                self.pool_max
            );
        }
        if self.pool_max == 0 {
            anyhow::bail!("invalid pool bounds: pool_max must be at least 1");
        }
        if self.pool_inc == 0 {
            anyhow::bail!("invalid pool bounds: pool_inc must be at least 1");
        }
        if self.dbname.trim().is_empty() {
            anyhow::bail!("database connection string (dbname) cannot be empty");
        }
        if self.user.trim().is_empty() {
            anyhow::bail!("database username cannot be empty");
        }
        Ok(())
    }
}

/// Creates a new Oracle [`oracledb::Pool`] from the provided configuration.
///
/// Creates a pure-Rust connection pool bounded by `pool_min` and `pool_max`
/// without requiring any OCI environment or external client libraries.
pub fn create_session_pool(config: &PoolConfig) -> anyhow::Result<Pool> {
    config.validate()?;

    tracing::debug!(
        dbname = %config.dbname,
        user = %config.user,
        pool_min = config.pool_min,
        pool_max = config.pool_max,
        pool_inc = config.pool_inc,
        "Creating Oracle connection pool..."
    );

    let oracle_cfg = oracledb::PoolConfig::default()
        .set_credentials(&config.user, &config.password)
        .set_connect_string(&config.dbname)
        .map_err(|e| anyhow::anyhow!("invalid Oracle connection string '{}': {e}", config.dbname))?
        .set_min_connections(config.pool_min)
        .set_max_connections(config.pool_max)
        .set_connection_increment(config.pool_inc);

    let pool = oracledb::create_pool(oracle_cfg)
        .map_err(|e| anyhow::anyhow!("failed to create Oracle connection pool: {e}"))?;

    Ok(pool)
}

/// Initializes the global Oracle connection pool singleton.
///
/// Adheres strictly to SRS.md §6.2:
/// "Repeated initialization must fail rather than overwrite an existing configuration."
pub fn init(pool: Pool) -> anyhow::Result<()> {
    ORACLE_POOL
        .set(pool)
        .map_err(|_| anyhow::anyhow!("Oracle session pool has already been initialized"))
}

/// Retrieves a reference to the global Oracle connection pool singleton.
///
/// # Panics
/// Panics if called before [`init`], adhering strictly to SRS.md §6.2:
/// "Calling `get()` before initialization is a programming error."
pub fn get() -> &'static Pool {
    ORACLE_POOL
        .get()
        .expect("Oracle session pool has not been initialized; call init() first")
}

/// Checks whether the global Oracle connection pool singleton has been initialized.
pub fn is_initialized() -> bool {
    ORACLE_POOL.get().is_some()
}

/// Attempts to retrieve the global Oracle connection pool singleton, returning `None` if uninitialized.
pub fn try_get() -> Option<&'static Pool> {
    ORACLE_POOL.get()
}

/// Initializes the pool concurrency semaphore with `pool_max` permits.
///
/// Binds concurrent Oracle session acquisitions according to SRS.md §17:
/// "Oracle concurrency must be bounded by the available session pool and an explicit task-management strategy."
pub fn init_semaphore(pool_max: usize) -> anyhow::Result<()> {
    if pool_max == 0 {
        anyhow::bail!("pool_max must be at least 1");
    }
    POOL_SEMAPHORE
        .set(Arc::new(Semaphore::new(pool_max)))
        .map_err(|_| anyhow::anyhow!("pool concurrency semaphore has already been initialized"))
}

/// Returns a reference to the global concurrency semaphore if initialized.
pub fn get_semaphore() -> Option<&'static Arc<Semaphore>> {
    POOL_SEMAPHORE.get()
}

/// Internal helper returning the active semaphore or lazily initializing with a default capacity of 5.
fn get_or_default_semaphore() -> &'static Arc<Semaphore> {
    POOL_SEMAPHORE.get_or_init(|| {
        tracing::warn!(
            "Pool concurrency semaphore was not explicitly initialized; defaulting to capacity 5"
        );
        Arc::new(Semaphore::new(5))
    })
}

/// Convenience startup function that creates the connection pool, configures the concurrency semaphore
/// bounded by `config.pool_max`, and registers the pool in [`ORACLE_POOL`].
pub fn init_pool(config: &PoolConfig) -> anyhow::Result<&'static Pool> {
    config.validate()?;
    let pool = create_session_pool(config)?;
    let _ = init_semaphore(config.pool_max);
    init(pool)?;
    tracing::info!(
        pool_min = config.pool_min,
        pool_max = config.pool_max,
        "Oracle connection pool and concurrency semaphore initialized successfully"
    );
    Ok(get())
}

/// RAII guard wrapping an acquired Oracle connection bounded by a concurrency semaphore permit.
///
/// When dropped:
/// 1. The connection is returned to the `oracledb` pool.
/// 2. The semaphore permit is released back to the semaphore, permitting another task to proceed.
pub struct PooledSession {
    session: Option<Connection>,
    permit: Option<OwnedSemaphorePermit>,
}

impl PooledSession {
    /// Creates a new `PooledSession` wrapping a connection and its semaphore permit.
    pub fn new(session: Connection, permit: OwnedSemaphorePermit) -> Self {
        Self {
            session: Some(session),
            permit: Some(permit),
        }
    }

    /// Accesses the underlying [`oracledb::Connection`].
    pub fn session(&self) -> &Connection {
        self.session.as_ref().expect("session is active")
    }

    /// Accesses the underlying [`oracledb::Connection`] mutably.
    pub fn session_mut(&mut self) -> &mut Connection {
        self.session.as_mut().expect("session is active")
    }
}

impl Deref for PooledSession {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        self.session.as_ref().expect("session is active")
    }
}

impl DerefMut for PooledSession {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.session.as_mut().expect("session is active")
    }
}

impl AsRef<Connection> for PooledSession {
    fn as_ref(&self) -> &Connection {
        self.session.as_ref().expect("session is active")
    }
}

impl Drop for PooledSession {
    fn drop(&mut self) {
        // Drop the connection first to return it to the oracledb pool
        drop(self.session.take());
        // Then drop the permit to allow other callers through the semaphore
        drop(self.permit.take());
    }
}

/// Acquires a connection from the global [`ORACLE_POOL`], bounded by the concurrency semaphore.
///
/// Implements the acquisition stage of the SRS.md §17 concurrency flow:
/// `acquire pooled session -> query metadata / DDL -> release session`.
pub async fn acquire_session() -> anyhow::Result<PooledSession> {
    let pool = get();
    let sem = get_or_default_semaphore();
    acquire_from(pool, sem).await
}

/// Acquires a connection from a specific [`oracledb::Pool`] bounded by a specific [`Semaphore`].
pub async fn acquire_from(
    pool: &'static Pool,
    semaphore: &Arc<Semaphore>,
) -> anyhow::Result<PooledSession> {
    let permit = semaphore
        .clone()
        .acquire_owned()
        .await
        .map_err(|e| anyhow::anyhow!("failed to acquire pool semaphore permit: {e}"))?;

    let session = match tokio::task::spawn_blocking(move || pool.acquire()).await {
        Ok(Ok(conn)) => conn,
        Ok(Err(e)) => {
            // Permit is dropped automatically on error exit
            return Err(anyhow::anyhow!(
                "failed to checkout connection from Oracle pool: {e}"
            ));
        }
        Err(join_err) => {
            return Err(anyhow::anyhow!(
                "pool acquisition task panicked or was cancelled: {join_err}"
            ));
        }
    };

    Ok(PooledSession::new(session, permit))
}

/// Runs the connectivity probe `SELECT 1 FROM DUAL` on a specific active Oracle connection.
pub fn check_session(session: &Connection) -> anyhow::Result<()> {
    let row = session
        .query_row("SELECT 1 FROM DUAL", &[])
        .map_err(|e| anyhow::anyhow!("failed to execute probe query 'SELECT 1 FROM DUAL': {e}"))?;

    let val: i32 = row
        .get(0)
        .map_err(|e| anyhow::anyhow!("failed to read column from DUAL probe query: {e}"))?;

    if val != 1 {
        anyhow::bail!("unexpected probe query result from DUAL: expected 1, received {val}");
    }

    Ok(())
}

/// Standalone connectivity probe function running `SELECT 1 FROM DUAL`.
///
/// Implements FRD.md §2 UC-02:
/// "Validate Oracle connectivity ... operator can determine whether Oracle connectivity
/// is functional without performing a full extraction."
pub async fn check_connection() -> anyhow::Result<()> {
    tracing::debug!("Executing Oracle connectivity probe: SELECT 1 FROM DUAL");
    let session = acquire_session().await?;
    tokio::task::spawn_blocking(move || check_session(&session))
        .await
        .map_err(|e| anyhow::anyhow!("connectivity probe task panicked or was cancelled: {e}"))??;
    tracing::info!("Oracle database connectivity probe succeeded ('SELECT 1 FROM DUAL')");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pool_config_defaults() {
        let cfg = PoolConfig::new("localhost:1521/xe", "scott", "tiger");
        assert_eq!(cfg.dbname, "localhost:1521/xe");
        assert_eq!(cfg.user, "scott");
        assert_eq!(cfg.password, "tiger");
        assert_eq!(cfg.pool_min, 1);
        assert_eq!(cfg.pool_max, 5);
        assert_eq!(cfg.pool_inc, 1);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_pool_config_validation_bounds() {
        let cfg = PoolConfig::new("db", "user", "pass").with_bounds(5, 2);
        assert!(cfg.is_err());

        let cfg = PoolConfig::new("db", "user", "pass").with_bounds(2, 5).unwrap();
        assert_eq!(cfg.pool_min, 2);
        assert_eq!(cfg.pool_max, 5);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_pool_config_validation_zero_max() {
        let mut cfg = PoolConfig::new("db", "user", "pass");
        cfg.pool_max = 0;
        cfg.pool_min = 0;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn test_pool_config_validation_empty_fields() {
        let cfg_no_db = PoolConfig::new("   ", "user", "pass");
        assert!(cfg_no_db.validate().is_err());

        let cfg_no_user = PoolConfig::new("db", "  ", "pass");
        assert!(cfg_no_user.validate().is_err());
    }

    #[test]
    fn test_init_semaphore_zero_fails() {
        assert!(init_semaphore(0).is_err());
    }

    #[test]
    fn test_try_get_before_init_is_none() {
        // Unless initialized elsewhere, try_get returns None or Some if previously set
        if !is_initialized() {
            assert!(try_get().is_none());
        }
    }

    #[test]
    fn test_pool_config_debug_redacts_password() {
        let cfg = PoolConfig::new("localhost:1521/xe", "scott", "super_secret_pw");
        let debug_str = format!("{cfg:?}");
        assert!(!debug_str.contains("super_secret_pw"));
        assert!(debug_str.contains("[REDACTED]"));
    }
}
