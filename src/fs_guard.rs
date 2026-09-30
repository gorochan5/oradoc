//! Filesystem protection, traversal guard, and deterministic path sanitization.
//!
//! Conforms to:
//! - SRS.md §20 (Security Requirements: Restrict filesystem writes to the configured output area)
//! - SRS.md §21 (Determinism Requirements: Stable logical content & paths)
//! - FRD.md §7 (Filesystem Naming: Traversal prevention, case policy, collision detection)
//! - FRD.md §18 (Renderer Tests: deterministic paths, escaping, collision detection)
//! - FRD.md §19 (Example Output Layout)
//!
//! Responsibilities:
//! 1. Deterministic path sanitization with reversible, bijective percent-encoding.
//! 2. Path traversal prevention (`..`, `.`, `/`, `\`, drive letters, UNC, ADS streams).
//! 3. Windows & POSIX illegal character handling (`<>:"/\|?*`, control characters).
//! 4. Windows reserved device name protection (`CON`, `PRN`, `AUX`, `NUL`, `COM1-9`, `LPT1-9`).
//! 5. Case collision detection: detects when two distinct Oracle identifiers would map
//!    to identical filesystem paths on case-insensitive filesystems.
//! 6. Canonical root containment check: verifies that all output paths stay strictly
//!    inside the designated output directory, preventing symlink traversal attacks.

use std::collections::HashMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

/// Errors that can occur during filesystem guard validation and path operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsGuardError {
    /// An identifier string is empty or blank.
    EmptyIdentifier,
    /// A path traversal attempt was detected.
    PathTraversal {
        path: PathBuf,
        reason: String,
    },
    /// An illegal character was detected.
    IllegalCharacter {
        character: char,
        path_or_identifier: String,
    },
    /// Path component matches a Windows reserved device name.
    ReservedName {
        name: String,
    },
    /// Case collision detected: two distinct Oracle identifiers map to identical
    /// paths on case-insensitive filesystems.
    CaseCollision {
        original_identifier: String,
        conflicting_identifier: String,
        existing_path: PathBuf,
        candidate_path: PathBuf,
    },
    /// Exact path collision detected: two distinct Oracle identifiers map to the exact same path.
    ExactCollision {
        original_identifier: String,
        conflicting_identifier: String,
        path: PathBuf,
    },
    /// Target path escapes the designated root output directory.
    ContainmentViolation {
        target: PathBuf,
        root: PathBuf,
        reason: String,
    },
    /// An I/O error occurred during canonicalization or path verification.
    IoError(String),
}

impl fmt::Display for FsGuardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyIdentifier => {
                write!(f, "Identifier cannot be empty")
            }
            Self::PathTraversal { path, reason } => {
                write!(f, "Path traversal attempt detected in '{}': {}", path.display(), reason)
            }
            Self::IllegalCharacter { character, path_or_identifier } => {
                write!(
                    f,
                    "Illegal character '{character}' in path or identifier '{path_or_identifier}'"
                )
            }
            Self::ReservedName { name } => {
                write!(f, "Component '{name}' is a Windows reserved device name")
            }
            Self::CaseCollision {
                original_identifier,
                conflicting_identifier,
                existing_path,
                candidate_path,
            } => {
                write!(
                    f,
                    "Case collision detected on case-insensitive filesystem: Oracle identifier '{conflicting_identifier}' (path: '{}') conflicts with existing identifier '{original_identifier}' (path: '{}')",
                    candidate_path.display(),
                    existing_path.display()
                )
            }
            Self::ExactCollision {
                original_identifier,
                conflicting_identifier,
                path,
            } => {
                write!(
                    f,
                    "Path collision detected: distinct Oracle identifiers '{conflicting_identifier}' and '{original_identifier}' map to the exact same path '{}'",
                    path.display()
                )
            }
            Self::ContainmentViolation { target, root, reason } => {
                write!(
                    f,
                    "Filesystem containment violation: target '{}' escapes designated root directory '{}': {reason}",
                    target.display(),
                    root.display()
                )
            }
            Self::IoError(msg) => {
                write!(f, "I/O error during filesystem guard check: {msg}")
            }
        }
    }
}

impl std::error::Error for FsGuardError {}

/// Tracks registered filesystem paths and detects collisions across case-insensitive filesystems.
#[derive(Debug, Default)]
pub struct CaseCollisionDetector {
    /// Maps lowercased, normalized path strings to the originating metadata.
    registry: HashMap<String, RegisteredPathEntry>,
}

/// Metadata stored for a registered output path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredPathEntry {
    /// The canonical Oracle identifier (e.g. `SCOTT.EMP`, `HR."employees"`).
    pub oracle_identifier: String,
    /// The sanitized relative path as recorded.
    pub sanitized_path: PathBuf,
}

impl CaseCollisionDetector {
    /// Creates a new empty collision detector.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a sanitized relative path for an Oracle identifier.
    ///
    /// Returns:
    /// - `Ok(())` if registration succeeded or if the identical `oracle_id` re-registered the path.
    /// - `Err(FsGuardError::ExactCollision)` if a *different* Oracle identifier mapped to the exact same path.
    /// - `Err(FsGuardError::CaseCollision)` if a *different* Oracle identifier mapped to a path that
    ///   collides on case-insensitive filesystems.
    pub fn register(&mut self, oracle_id: &str, sanitized_path: &Path) -> Result<(), FsGuardError> {
        let key = normalize_case_folded_key(sanitized_path);
        if let Some(existing) = self.registry.get(&key) {
            if existing.oracle_identifier != oracle_id {
                if existing.sanitized_path == sanitized_path {
                    return Err(FsGuardError::ExactCollision {
                        original_identifier: existing.oracle_identifier.clone(),
                        conflicting_identifier: oracle_id.to_string(),
                        path: sanitized_path.to_path_buf(),
                    });
                } else {
                    return Err(FsGuardError::CaseCollision {
                        original_identifier: existing.oracle_identifier.clone(),
                        conflicting_identifier: oracle_id.to_string(),
                        existing_path: existing.sanitized_path.clone(),
                        candidate_path: sanitized_path.to_path_buf(),
                    });
                }
            }
            // Same Oracle identifier asserting the same path is allowed (idempotent)
            Ok(())
        } else {
            self.registry.insert(
                key,
                RegisteredPathEntry {
                    oracle_identifier: oracle_id.to_string(),
                    sanitized_path: sanitized_path.to_path_buf(),
                },
            );
            Ok(())
        }
    }

    /// Returns `true` if a path with the same case-folded key is already registered.
    pub fn is_registered(&self, sanitized_path: &Path) -> bool {
        let key = normalize_case_folded_key(sanitized_path);
        self.registry.contains_key(&key)
    }

    /// Returns the number of registered paths.
    pub fn len(&self) -> usize {
        self.registry.len()
    }

    /// Returns `true` if no paths are registered.
    pub fn is_empty(&self) -> bool {
        self.registry.is_empty()
    }

    /// Clears all registered paths.
    pub fn clear(&mut self) {
        self.registry.clear();
    }
}

/// Filesystem Guard providing path sanitization, traversal defense, collision detection,
/// and canonical containment verification.
#[derive(Debug)]
pub struct FsGuard {
    root_dir: PathBuf,
    detector: Mutex<CaseCollisionDetector>,
}

impl FsGuard {
    /// Creates a new `FsGuard` rooted at the designated output directory.
    pub fn new(root_dir: impl Into<PathBuf>) -> Self {
        Self {
            root_dir: root_dir.into(),
            detector: Mutex::new(CaseCollisionDetector::new()),
        }
    }

    /// Returns a reference to the configured root directory.
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Deterministically sanitizes an Oracle identifier for safe filesystem usage.
    ///
    /// Rules:
    /// - Strips outer quotes if present (e.g. `"EMP"` -> `EMP`).
    /// - Replaces illegal Windows/POSIX characters (`<>:"/\|?*`) with uppercase hex percent-encoding (`%XX`).
    /// - Replaces ASCII control characters (`0x00..=0x1F`, `0x7F`) with `%XX`.
    /// - Replaces `%` with `%25` to guarantee bijective, deterministic escaping.
    /// - Replaces `.` with `%2E` to prevent directory traversal (`.`, `..`), trailing dots, or file extension confusion.
    /// - Replaces spaces with `%20`.
    /// - Escapes the first character of Windows reserved names (`CON`, `PRN`, `AUX`, `NUL`, `COM1-9`, `LPT1-9`).
    /// - Preserves standard safe characters: `A-Z`, `a-z`, `0-9`, `_`, `-`, `$`, `#`, `@`.
    pub fn sanitize_identifier(raw: &str) -> Result<String, FsGuardError> {
        let trimmed = raw.trim();
        let unquoted = strip_outer_quotes(trimmed);

        if unquoted.is_empty() {
            return Err(FsGuardError::EmptyIdentifier);
        }

        // Handle exact '.' and '..'
        if unquoted == "." {
            return Ok("%2E".to_string());
        }
        if unquoted == ".." {
            return Ok("%2E%2E".to_string());
        }

        let mut sanitized = String::with_capacity(unquoted.len());
        for ch in unquoted.chars() {
            match ch {
                // Windows & POSIX illegal characters
                '<' => sanitized.push_str("%3C"),
                '>' => sanitized.push_str("%3E"),
                ':' => sanitized.push_str("%3A"),
                '"' => sanitized.push_str("%22"),
                '/' => sanitized.push_str("%2F"),
                '\\' => sanitized.push_str("%5C"),
                '|' => sanitized.push_str("%7C"),
                '?' => sanitized.push_str("%3F"),
                '*' => sanitized.push_str("%2A"),
                // Prevent traversal & extension clashes
                '.' => sanitized.push_str("%2E"),
                ' ' => sanitized.push_str("%20"),
                // Reversible escaping
                '%' => sanitized.push_str("%25"),
                // Control characters
                c if (c as u32) <= 0x1F || (c as u32) == 0x7F => {
                    let hex = format!("%{:02X}", c as u32);
                    sanitized.push_str(&hex);
                }
                // Safe standard characters
                safe => sanitized.push(safe),
            }
        }

        // Neutralize Windows reserved device names
        if is_windows_reserved_name(&sanitized) {
            let mut chars = sanitized.chars();
            if let Some(first) = chars.next() {
                let escaped_first = format!("%{:02X}", first as u32);
                let rest: String = chars.collect();
                sanitized = format!("{escaped_first}{rest}");
            }
        }

        Ok(sanitized)
    }

    /// Validates that an arbitrary relative path does not perform path traversal,
    /// reference Windows reserved devices, or contain illegal characters.
    pub fn validate_relative_path(path: &Path) -> Result<(), FsGuardError> {
        if path.is_absolute() {
            return Err(FsGuardError::PathTraversal {
                path: path.to_path_buf(),
                reason: "Absolute paths are prohibited".to_string(),
            });
        }

        for comp in path.components() {
            match comp {
                Component::ParentDir => {
                    return Err(FsGuardError::PathTraversal {
                        path: path.to_path_buf(),
                        reason: "Parent directory traversal '..' is prohibited".to_string(),
                    });
                }
                Component::RootDir => {
                    return Err(FsGuardError::PathTraversal {
                        path: path.to_path_buf(),
                        reason: "Root directory component is prohibited in relative path".to_string(),
                    });
                }
                Component::Prefix(_) => {
                    return Err(FsGuardError::PathTraversal {
                        path: path.to_path_buf(),
                        reason: "Drive/UNC prefix is prohibited in relative path".to_string(),
                    });
                }
                Component::CurDir => {}
                Component::Normal(c) => {
                    let s = c.to_string_lossy();

                    // Check illegal characters
                    for ch in s.chars() {
                        if matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*') || (ch as u32) <= 0x1F {
                            return Err(FsGuardError::IllegalCharacter {
                                character: ch,
                                path_or_identifier: s.to_string(),
                            });
                        }
                    }

                    // Check Windows reserved names
                    if is_windows_reserved_name(&s) {
                        return Err(FsGuardError::ReservedName {
                            name: s.to_string(),
                        });
                    }

                    // Check trailing dot or space (Windows filesystem hazard)
                    if s.ends_with('.') || s.ends_with(' ') {
                        return Err(FsGuardError::PathTraversal {
                            path: path.to_path_buf(),
                            reason: format!("Component '{s}' must not end with dot or space"),
                        });
                    }
                }
            }
        }

        Ok(())
    }

    /// Registers an Oracle object by schema and object name, checking for case collision.
    /// Returns the sanitized object name.
    pub fn register_object(&self, schema: &str, object_name: &str) -> Result<String, FsGuardError> {
        let san_schema = Self::sanitize_identifier(schema)?;
        let san_object = Self::sanitize_identifier(object_name)?;

        let oracle_id = format!("{schema}.{object_name}");
        let relative_path = PathBuf::from(format!("{san_schema}/{san_object}"));

        let mut detector = self
            .detector
            .lock()
            .map_err(|e| FsGuardError::IoError(format!("Lock poisoned: {e}")))?;
        detector.register(&oracle_id, &relative_path)?;

        Ok(san_object)
    }

    /// Registers a relative path for an Oracle identifier, checking for collision.
    pub fn register_path(&self, oracle_id: &str, rel_path: &Path) -> Result<(), FsGuardError> {
        Self::validate_relative_path(rel_path)?;

        let mut detector = self
            .detector
            .lock()
            .map_err(|e| FsGuardError::IoError(format!("Lock poisoned: {e}")))?;
        detector.register(oracle_id, rel_path)
    }

    /// Resolves and guarantees that the target path stays strictly contained within
    /// the designated root output directory.
    ///
    /// Prevents:
    /// - Path traversal via `..`
    /// - Absolute path override
    /// - Symlink escape outside the canonical root
    pub fn resolve_contained_path(&self, rel_path: &Path) -> Result<PathBuf, FsGuardError> {
        Self::validate_relative_path(rel_path)?;

        let normalized_root = normalize_path(&self.root_dir);
        let candidate = normalized_root.join(rel_path);
        let normalized_candidate = normalize_path(&candidate);

        // Syntactic containment check
        if !normalized_candidate.starts_with(&normalized_root) {
            return Err(FsGuardError::ContainmentViolation {
                target: candidate,
                root: self.root_dir.clone(),
                reason: "Target path escapes designated root directory via relative navigation"
                    .to_string(),
            });
        }

        // Canonical containment check (guards against symlink escape if paths exist)
        if self.root_dir.exists() {
            let canonical_root = self.root_dir.canonicalize().map_err(|e| {
                FsGuardError::IoError(format!("Failed to canonicalize root directory: {e}"))
            })?;

            // Find deepest existing ancestor of candidate path
            let mut curr = candidate.as_path();
            while !curr.exists() {
                if let Some(parent) = curr.parent() {
                    curr = parent;
                } else {
                    break;
                }
            }

            if curr.exists() {
                let canonical_existing = curr.canonicalize().map_err(|e| {
                    FsGuardError::IoError(format!(
                        "Failed to canonicalize path ancestor '{}': {e}",
                        curr.display()
                    ))
                })?;

                let clean_root = strip_verbatim_prefix(&canonical_root);
                let clean_existing = strip_verbatim_prefix(&canonical_existing);

                if !clean_existing.starts_with(&clean_root) {
                    return Err(FsGuardError::ContainmentViolation {
                        target: candidate,
                        root: self.root_dir.clone(),
                        reason: "Symlink traversal resolves outside the canonical root directory"
                            .to_string(),
                    });
                }
            }
        }

        Ok(candidate)
    }

    /// Combines path validation, collision registration, and canonical containment verification.
    ///
    /// Returns the verified safe target `PathBuf`.
    pub fn safe_target_path(&self, oracle_id: &str, rel_path: &Path) -> Result<PathBuf, FsGuardError> {
        self.register_path(oracle_id, rel_path)?;
        self.resolve_contained_path(rel_path)
    }

    /// Generates a verified safe output path adhering to SRS.md §13 & FRD.md §19 layout:
    /// `<family>/<sanitized_object_name>/<file_name>`
    pub fn safe_object_path(
        &self,
        schema: &str,
        family: &str,
        object_name: &str,
        file_name: &str,
    ) -> Result<PathBuf, FsGuardError> {
        let san_family = Self::sanitize_identifier(family)?;
        let san_object = Self::sanitize_identifier(object_name)?;

        // Ensure file_name is valid (e.g. "table.sql", "view.md")
        Self::validate_relative_path(Path::new(file_name))?;

        let rel_path = PathBuf::from(san_family)
            .join(san_object)
            .join(file_name);

        let oracle_id = format!("{schema}.{object_name}");
        self.safe_target_path(&oracle_id, &rel_path)
    }
}

// =========================================================================
// Helpers
// =========================================================================

/// Normalizes a path syntactically, resolving `.` and `..` without filesystem I/O.
fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(c) => normalized.push(c),
        }
    }
    normalized
}

/// Normalizes a path into a forward-slash separated, lowercased string for collision detection.
fn normalize_case_folded_key(path: &Path) -> String {
    let mut parts = Vec::new();
    for comp in path.components() {
        if let Component::Normal(c) = comp {
            parts.push(c.to_string_lossy().to_lowercase());
        }
    }
    parts.join("/")
}

/// Checks if a string (or its base name before extension) matches a Windows reserved device name.
fn is_windows_reserved_name(name: &str) -> bool {
    let base = match name.find('.') {
        Some(idx) => &name[..idx],
        None => name,
    };

    let upper = base.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Strips outer quotes from an identifier and unescapes internal double-quotes.
fn strip_outer_quotes(s: &str) -> String {
    if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
        s[1..s.len() - 1].replace("\"\"", "\"")
    } else {
        s.to_string()
    }
}

/// Strips Windows verbatim prefix (`\\?\` or `\\?\UNC\`) for consistent path prefix comparison.
fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let path_str = path.to_string_lossy();
        if let Some(stripped) = path_str.strip_prefix(r"\\?\UNC\") {
            PathBuf::from(format!(r"\\{stripped}"))
        } else if let Some(stripped) = path_str.strip_prefix(r"\\?\") {
            PathBuf::from(stripped)
        } else {
            path.to_path_buf()
        }
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

// =========================================================================
// Unit Tests
// =========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_sanitize_standard_oracle_identifiers() {
        assert_eq!(
            FsGuard::sanitize_identifier("INVENTORY_LEDGER").unwrap(),
            "INVENTORY_LEDGER"
        );
        assert_eq!(
            FsGuard::sanitize_identifier("V$SESSION").unwrap(),
            "V$SESSION"
        );
        assert_eq!(
            FsGuard::sanitize_identifier("SYS_C00123#").unwrap(),
            "SYS_C00123#"
        );
        assert_eq!(
            FsGuard::sanitize_identifier("ORDER-ITEMS").unwrap(),
            "ORDER-ITEMS"
        );
        assert_eq!(
            FsGuard::sanitize_identifier("EMP@DBLINK").unwrap(),
            "EMP@DBLINK"
        );
    }

    #[test]
    fn test_sanitize_quoted_identifiers() {
        // Enclosing quotes are stripped
        assert_eq!(
            FsGuard::sanitize_identifier(r#""INVENTORY_LEDGER""#).unwrap(),
            "INVENTORY_LEDGER"
        );
        assert_eq!(
            FsGuard::sanitize_identifier(r#""mixed_case""#).unwrap(),
            "mixed_case"
        );
        // Escaped quotes inside
        assert_eq!(
            FsGuard::sanitize_identifier(r#""has""quote""#).unwrap(),
            "has%22quote"
        );
    }

    #[test]
    fn test_sanitize_illegal_characters() {
        assert_eq!(
            FsGuard::sanitize_identifier("slash/name").unwrap(),
            "slash%2Fname"
        );
        assert_eq!(
            FsGuard::sanitize_identifier(r"back\slash").unwrap(),
            "back%5Cslash"
        );
        assert_eq!(
            FsGuard::sanitize_identifier("colon:test").unwrap(),
            "colon%3Atest"
        );
        assert_eq!(
            FsGuard::sanitize_identifier("star*test").unwrap(),
            "star%2Atest"
        );
        assert_eq!(
            FsGuard::sanitize_identifier("question?test").unwrap(),
            "question%3Ftest"
        );
        assert_eq!(
            FsGuard::sanitize_identifier("<brackets>").unwrap(),
            "%3Cbrackets%3E"
        );
        assert_eq!(
            FsGuard::sanitize_identifier("pipe|name").unwrap(),
            "pipe%7Cname"
        );
        assert_eq!(
            FsGuard::sanitize_identifier("pct%val").unwrap(),
            "pct%25val"
        );
    }

    #[test]
    fn test_sanitize_traversal_and_dots() {
        assert_eq!(FsGuard::sanitize_identifier("..").unwrap(), "%2E%2E");
        assert_eq!(FsGuard::sanitize_identifier(".").unwrap(), "%2E");
        assert_eq!(
            FsGuard::sanitize_identifier("../evil").unwrap(),
            "%2E%2E%2Fevil"
        );
        assert_eq!(
            FsGuard::sanitize_identifier("trailing.").unwrap(),
            "trailing%2E"
        );
    }

    #[test]
    fn test_sanitize_windows_reserved_names() {
        // CON -> %43ON
        assert_eq!(FsGuard::sanitize_identifier("CON").unwrap(), "%43ON");
        assert_eq!(FsGuard::sanitize_identifier("nul").unwrap(), "%6Eul");
        assert_eq!(FsGuard::sanitize_identifier("aux").unwrap(), "%61ux");
        assert_eq!(FsGuard::sanitize_identifier("com1").unwrap(), "%63om1");
        assert_eq!(FsGuard::sanitize_identifier("lpt9").unwrap(), "%6Cpt9");
    }

    #[test]
    fn test_sanitize_empty_identifier_fails() {
        assert_eq!(
            FsGuard::sanitize_identifier(""),
            Err(FsGuardError::EmptyIdentifier)
        );
        assert_eq!(
            FsGuard::sanitize_identifier("   "),
            Err(FsGuardError::EmptyIdentifier)
        );
        assert_eq!(
            FsGuard::sanitize_identifier(r#""""#),
            Err(FsGuardError::EmptyIdentifier)
        );
    }

    #[test]
    fn test_validate_relative_path_traversal() {
        assert!(FsGuard::validate_relative_path(Path::new("tables/EMP/table.sql")).is_ok());

        assert!(matches!(
            FsGuard::validate_relative_path(Path::new("../tables")),
            Err(FsGuardError::PathTraversal { .. })
        ));
        assert!(matches!(
            FsGuard::validate_relative_path(Path::new("tables/../../secret")),
            Err(FsGuardError::PathTraversal { .. })
        ));
    }

    #[test]
    fn test_validate_relative_path_illegal_chars() {
        assert!(matches!(
            FsGuard::validate_relative_path(Path::new("tables/EMP:stream/table.sql")),
            Err(FsGuardError::IllegalCharacter { character: ':', .. })
        ));
        assert!(matches!(
            FsGuard::validate_relative_path(Path::new("tables/EMP*/table.sql")),
            Err(FsGuardError::IllegalCharacter { character: '*', .. })
        ));
        assert!(matches!(
            FsGuard::validate_relative_path(Path::new("CON/table.sql")),
            Err(FsGuardError::ReservedName { .. })
        ));
    }

    #[test]
    fn test_case_collision_detection() {
        let mut detector = CaseCollisionDetector::new();

        let path1 = Path::new("tables/EMP/table.sql");
        let path2 = Path::new("tables/emp/table.sql");

        // First registration succeeds
        assert!(detector.register("SCOTT.EMP", path1).is_ok());

        // Idempotent re-registration with same Oracle identifier succeeds
        assert!(detector.register("SCOTT.EMP", path1).is_ok());

        // Collision: distinct Oracle identifier mapping to case-insensitive identical path
        let collision_result = detector.register(r#"SCOTT."emp""#, path2);
        assert!(matches!(
            collision_result,
            Err(FsGuardError::CaseCollision {
                ref original_identifier,
                ref conflicting_identifier,
                ..
            }) if original_identifier == "SCOTT.EMP" && conflicting_identifier == r#"SCOTT."emp""#
        ));
    }

    #[test]
    fn test_exact_path_collision_detection() {
        let mut detector = CaseCollisionDetector::new();
        let path = Path::new("tables/COLLIDE/table.sql");

        assert!(detector.register("OBJ_A", path).is_ok());
        let err = detector.register("OBJ_B", path);

        assert!(matches!(
            err,
            Err(FsGuardError::ExactCollision {
                ref original_identifier,
                ref conflicting_identifier,
                ..
            }) if original_identifier == "OBJ_A" && conflicting_identifier == "OBJ_B"
        ));
    }

    #[test]
    fn test_canonical_root_containment() {
        let dir = tempdir().expect("Create temp dir");
        let guard = FsGuard::new(dir.path());

        // Safe relative path succeeds
        let safe_rel = Path::new("tables/INVENTORY_LEDGER/table.sql");
        let resolved = guard.resolve_contained_path(safe_rel).expect("Contained path");
        assert!(resolved.starts_with(dir.path()));

        // Path traversal fails
        let bad_rel = Path::new("../evil.txt");
        assert!(matches!(
            guard.resolve_contained_path(bad_rel),
            Err(FsGuardError::PathTraversal { .. })
        ));
    }

    #[test]
    fn test_safe_object_path_generation() {
        let dir = tempdir().expect("Create temp dir");
        let guard = FsGuard::new(dir.path());

        let target = guard
            .safe_object_path("MY_SCHEMA", "tables", "INVENTORY_LEDGER", "table.sql")
            .expect("Safe object path");

        assert!(target.ends_with(Path::new("tables/INVENTORY_LEDGER/table.sql")));

        // Collision detection on object paths
        let collision_err = guard.safe_object_path("MY_SCHEMA", "tables", "inventory_ledger", "table.sql");
        assert!(matches!(
            collision_err,
            Err(FsGuardError::CaseCollision { .. })
        ));
    }
}
