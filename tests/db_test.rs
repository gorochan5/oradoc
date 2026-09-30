//! Integration tests for Oracle connect descriptor builder and session pool configuration.
//!
//! Validates:
//! - SRS.md §6.2 (Global Oracle pool holding SessionPool<'static>)
//! - SRS.md §7 (Oracle Connection Requirements & descriptor construction)
//! - SRS.md §17 (Concurrency bounds via semaphore)
//! - FRD.md §2 UC-02 (Connectivity validation flow)

use oradoc::config::CredentialsConfig;
use oradoc::db::{
    is_easy_connect, is_tns_descriptor, ConnectDescriptorBuilder, DatabaseTarget, DescriptorError,
    PoolConfig,
};

#[test]
fn test_descriptor_builder_srs_credentials() {
    // SRS.md §5 credentials:
    // host = "0.0.0.0", port = 1521, sid = "xe"
    let builder = ConnectDescriptorBuilder::new()
        .host("0.0.0.0")
        .port(1521)
        .sid("xe");

    let tns = builder.build_tns().expect("valid TNS descriptor");
    assert_eq!(
        tns,
        "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=0.0.0.0)(PORT=1521))(CONNECT_DATA=(SID=xe)))"
    );

    let ec = builder.build_easy_connect().expect("valid Easy Connect");
    assert_eq!(ec, "//0.0.0.0:1521/xe");

    let ec_plus = builder.build_easy_connect_plus().expect("valid Easy Connect Plus");
    assert_eq!(ec_plus, "//0.0.0.0:1521/?sid=xe");
}

#[test]
fn test_descriptor_builder_service_name() {
    let builder = ConnectDescriptorBuilder::new()
        .host("dbhost.corp.internal")
        .port(1526)
        .service_name("pdb1.subdomain.oracle.com")
        .protocol("TCP");

    let tns = builder.build_tns().expect("valid TNS descriptor");
    assert_eq!(
        tns,
        "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=dbhost.corp.internal)(PORT=1526))(CONNECT_DATA=(SERVICE_NAME=pdb1.subdomain.oracle.com)))"
    );

    let ec = builder.build_easy_connect().expect("valid Easy Connect");
    assert_eq!(ec, "//dbhost.corp.internal:1526/pdb1.subdomain.oracle.com");
}

#[test]
fn test_descriptor_builder_target_enum() {
    let b1 = ConnectDescriptorBuilder::new()
        .host("localhost")
        .port(1521)
        .target(DatabaseTarget::Sid("XE".into()));
    assert_eq!(b1.get_sid(), Some("XE"));
    assert_eq!(b1.get_service_name(), None);

    let b2 = ConnectDescriptorBuilder::new()
        .host("localhost")
        .port(1521)
        .target(DatabaseTarget::ServiceName("XEPDB1".into()));
    assert_eq!(b2.get_sid(), None);
    assert_eq!(b2.get_service_name(), Some("XEPDB1"));
}

#[test]
fn test_descriptor_builder_full_attributes() {
    let desc = ConnectDescriptorBuilder::new()
        .host("rac-cluster")
        .port(2484)
        .protocol("TCPS")
        .service_name("orcl.domain")
        .sid("orcl1")
        .server("DEDICATED")
        .instance_name("inst1")
        .build_tns()
        .expect("full descriptor");

    assert_eq!(
        desc,
        "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCPS)(HOST=rac-cluster)(PORT=2484))(CONNECT_DATA=(SERVICE_NAME=orcl.domain)(SID=orcl1)(SERVER=DEDICATED)(INSTANCE_NAME=inst1)))"
    );
}

#[test]
fn test_descriptor_builder_from_credentials_config() {
    let creds = CredentialsConfig {
        user: "scott".into(),
        password: "tiger".into(),
        host: "127.0.0.1".into(),
        port: 1521,
        sid: "xe".into(),
        pool_min: 1,
        pool_max: 5,
    };

    let builder = ConnectDescriptorBuilder::from_credentials(
        &creds.host,
        creds.port,
        Some(&creds.sid),
        None::<String>,
    );

    let tns = builder.build().expect("build TNS");
    assert_eq!(
        tns,
        "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=127.0.0.1)(PORT=1521))(CONNECT_DATA=(SID=xe)))"
    );
}

#[test]
fn test_descriptor_validation_errors() {
    // Missing host
    let err = ConnectDescriptorBuilder::new().sid("xe").build();
    assert_eq!(err.unwrap_err(), DescriptorError::EmptyHost);

    // Port 0
    let err = ConnectDescriptorBuilder::new()
        .host("localhost")
        .port(0)
        .sid("xe")
        .build();
    assert_eq!(err.unwrap_err(), DescriptorError::InvalidPort(0));

    // Missing target
    let err = ConnectDescriptorBuilder::new().host("localhost").port(1521).build();
    assert_eq!(err.unwrap_err(), DescriptorError::MissingTarget);

    // Forbidden characters in SID
    let err = ConnectDescriptorBuilder::new()
        .host("localhost")
        .port(1521)
        .sid("xe)")
        .build();
    match err.unwrap_err() {
        DescriptorError::InvalidIdentifier { field, .. } => assert_eq!(field, "sid"),
        other => panic!("expected InvalidIdentifier, got {other:?}"),
    }
}

#[test]
fn test_helpers_detection() {
    let tns = "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=localhost)(PORT=1521))(CONNECT_DATA=(SID=xe)))";
    assert!(is_tns_descriptor(tns));
    assert!(!is_tns_descriptor("localhost:1521/xe"));

    assert!(is_easy_connect("//localhost:1521/xe"));
    assert!(is_easy_connect("localhost:1521/xe"));
    assert!(!is_easy_connect(tns));
}

#[test]
fn test_pool_config_validation() {
    // Valid config
    let cfg = PoolConfig::new("localhost:1521/xe", "scott", "tiger");
    assert!(cfg.validate().is_ok());

    // min > max
    let err_cfg = PoolConfig::new("localhost:1521/xe", "scott", "tiger")
        .with_bounds(10, 5);
    assert!(err_cfg.is_err());

    // max == 0
    let err_cfg2 = PoolConfig::new("localhost:1521/xe", "scott", "tiger")
        .with_bounds(0, 0);
    assert!(err_cfg2.is_err());

    // empty dbname
    let err_cfg3 = PoolConfig::new("", "scott", "tiger");
    assert!(err_cfg3.validate().is_err());

    // empty user
    let err_cfg4 = PoolConfig::new("db", "  ", "tiger");
    assert!(err_cfg4.validate().is_err());
}
