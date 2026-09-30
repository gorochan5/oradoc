//! Database module for Oracle connectivity, connection descriptor generation, and session pool management.
//!
//! Submodules:
//! - [`descriptor`]: Easy Connect & TNS connect descriptor builder supporting host, port, SID, and service name.
//! - [`pool`]: Safe OCI environment leaking, global singleton `ORACLE_POOL`, semaphore-bounded session acquisition, and connectivity probing.
//!
//! Strict adherence to:
//! - SRS.md §6.2: Global Oracle pool holding `SessionPool<'static>`.
//! - SRS.md §7: Pool bounds and connection requirements.
//! - SRS.md §17: Tokio-based concurrency bounding active session checkout to `pool_max`.
//! - FRD.md §2 UC-02: Oracle connectivity validation via `check_connection()`.
//!
//! 100% Safe Rust: No `unsafe` code.

#![forbid(unsafe_code)]

pub mod descriptor;
pub mod pool;

pub use descriptor::{
    is_easy_connect, is_tns_descriptor, ConnectDescriptorBuilder, DatabaseTarget, DescriptorError,
    DescriptorFormat,
};

pub use pool::{
    acquire_from, acquire_session, check_connection, check_session, create_session_pool, get,
    get_or_init_environment, get_semaphore, init, init_pool, init_semaphore, is_initialized,
    try_get, PoolConfig, PooledSession, ORACLE_POOL,
};
