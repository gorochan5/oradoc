//! Filter module for Oracle schema object extraction.
//!
//! Conforms to:
//! - SRS.md §5.1 (Configuration semantics)
//! - SRS.md §20 (Security Requirements)
//! - SRS.md §21 (Determinism Requirements)
//! - FRD.md §6 (Filtering)
//!
//! Semantics:
//! 1. Filtering is object-type agnostic.
//! 2. Patterns support `SCHEMA.OBJECT` and unqualified `OBJECT`.
//! 3. Unqualified `OBJECT` patterns match across all schemas.
//! 4. Unquoted names/patterns are matched case-insensitively.
//! 5. Quoted names/patterns (enclosed in `"..."`) are matched case-sensitively.
//! 6. Exclusion strictly overrides inclusion.
//! 7. Empty filter (or empty inclusion list) means "match all" / no restriction.
//! 8. Supports glob wildcards: `*` (zero or more characters) and `?` (single character), with `\` escaping.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Configuration representation of the `[filter]` section in `oradoc.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterConfig {
    /// List of inclusion patterns. If empty, all non-excluded objects match.
    #[serde(default)]
    pub include: Vec<String>,
    /// List of exclusion patterns. Exclusions strictly override inclusions.
    #[serde(default)]
    pub exclude: Vec<String>,
}

impl FilterConfig {
    /// Compiles this configuration into an active [`ObjectFilter`].
    pub fn build(&self) -> Result<ObjectFilter, FilterError> {
        ObjectFilter::from_config(self)
    }
}

/// Errors that can occur when parsing or evaluating filter patterns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterError {
    /// Pattern contains an unclosed quote.
    UnclosedQuote(String),
    /// Pattern contains a trailing backslash escape.
    TrailingEscape(String),
    /// Pattern contains too many dot separators.
    TooManySeparators(String),
    /// Pattern syntax is invalid.
    InvalidPattern {
        pattern: String,
        reason: String,
    },
}

impl fmt::Display for FilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnclosedQuote(pat) => {
                write!(f, "Unclosed quote in pattern: '{pat}'")
            }
            Self::TrailingEscape(pat) => {
                write!(f, "Trailing backslash escape in pattern: '{pat}'")
            }
            Self::TooManySeparators(pat) => {
                write!(f, "Pattern contains more than one unquoted dot separator: '{pat}'")
            }
            Self::InvalidPattern { pattern, reason } => {
                write!(f, "Invalid pattern '{pattern}': {reason}")
            }
        }
    }
}

impl std::error::Error for FilterError {}

/// Represents how a name component is matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternComponent {
    /// Unquoted in pattern: case-insensitive matching.
    CaseInsensitive {
        raw: String,
        tokens: Vec<Token>,
    },
    /// Quoted in pattern (`"..."`): case-sensitive matching.
    CaseSensitive {
        raw: String,
        tokens: Vec<Token>,
    },
}

impl PatternComponent {
    /// Parses a raw pattern component string.
    pub fn parse(raw: &str) -> Result<Self, FilterError> {
        let trimmed = raw.trim();
        if trimmed.starts_with('"') {
            if trimmed.len() >= 2 && trimmed.ends_with('"') {
                // Quoted: case-sensitive. Strip outer quotes and unescape `""` -> `"`
                let inner = &trimmed[1..trimmed.len() - 1];
                let unescaped = inner.replace("\"\"", "\"");
                let tokens = tokenize_pattern(&unescaped, raw)?;
                Ok(Self::CaseSensitive {
                    raw: unescaped,
                    tokens,
                })
            } else {
                Err(FilterError::UnclosedQuote(raw.to_string()))
            }
        } else {
            // Unquoted: case-insensitive.
            let tokens = tokenize_pattern(trimmed, raw)?;
            Ok(Self::CaseInsensitive {
                raw: trimmed.to_string(),
                tokens,
            })
        }
    }

    /// Evaluates if this pattern component matches a target string.
    pub fn matches(&self, target: &str) -> bool {
        let clean_target = strip_enclosing_quotes(target.trim());
        match self {
            Self::CaseInsensitive { tokens, .. } => {
                match_tokens(tokens, clean_target, true)
            }
            Self::CaseSensitive { tokens, .. } => {
                match_tokens(tokens, clean_target, false)
            }
        }
    }
}

/// Token in a wildcard pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    /// Literal character to match.
    Literal(char),
    /// `?` matches exactly one character.
    AnyChar,
    /// `*` matches zero or more characters.
    AnySeq,
}

/// A parsed pattern targeting Oracle database objects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectPattern {
    /// Optional schema pattern. If `None`, matches across all schemas.
    pub schema: Option<PatternComponent>,
    /// Object name pattern.
    pub object: PatternComponent,
}

impl ObjectPattern {
    /// Parses a pattern string (e.g. `EMP`, `SCOTT.EMP`, `"HR".*`, `*`).
    /// Returns `None` if the input is empty or whitespace.
    pub fn parse(raw: &str) -> Result<Option<Self>, FilterError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }

        // Split by unquoted dot '.'
        let mut in_quote = false;
        let mut dot_positions = Vec::new();

        let chars: Vec<char> = trimmed.chars().collect();
        for (i, &ch) in chars.iter().enumerate() {
            if ch == '"' {
                in_quote = !in_quote;
            } else if ch == '.' && !in_quote {
                dot_positions.push(i);
            }
        }

        if in_quote {
            return Err(FilterError::UnclosedQuote(raw.to_string()));
        }

        match dot_positions.len() {
            0 => {
                // Unqualified pattern: applies to object name in any schema
                let object = PatternComponent::parse(trimmed)?;
                Ok(Some(Self {
                    schema: None,
                    object,
                }))
            }
            1 => {
                let dot_idx = dot_positions[0];
                let schema_str = &trimmed[..dot_idx];
                let object_str = &trimmed[dot_idx + 1..];

                if schema_str.trim().is_empty() {
                    return Err(FilterError::InvalidPattern {
                        pattern: raw.to_string(),
                        reason: "Schema part cannot be empty before dot".to_string(),
                    });
                }
                if object_str.trim().is_empty() {
                    return Err(FilterError::InvalidPattern {
                        pattern: raw.to_string(),
                        reason: "Object part cannot be empty after dot".to_string(),
                    });
                }

                let schema = PatternComponent::parse(schema_str)?;
                let object = PatternComponent::parse(object_str)?;

                Ok(Some(Self {
                    schema: Some(schema),
                    object,
                }))
            }
            _ => Err(FilterError::TooManySeparators(raw.to_string())),
        }
    }

    /// Evaluates if this pattern matches an object in a schema.
    pub fn matches(&self, schema: &str, object_name: &str) -> bool {
        // First match the object name
        if !self.object.matches(object_name) {
            return false;
        }

        // Then match the schema if qualified
        match &self.schema {
            Some(schema_pat) => schema_pat.matches(schema),
            None => true,
        }
    }
}

/// Compiled filter engine implementing inclusion and exclusion rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObjectFilter {
    includes: Vec<ObjectPattern>,
    excludes: Vec<ObjectPattern>,
}

impl ObjectFilter {
    /// Creates an `ObjectFilter` from a [`FilterConfig`].
    pub fn from_config(config: &FilterConfig) -> Result<Self, FilterError> {
        Self::new(&config.include, &config.exclude)
    }

    /// Creates an `ObjectFilter` from collections of include and exclude pattern strings.
    pub fn new<I, E, S1, S2>(includes: I, excludes: E) -> Result<Self, FilterError>
    where
        I: IntoIterator<Item = S1>,
        E: IntoIterator<Item = S2>,
        S1: AsRef<str>,
        S2: AsRef<str>,
    {
        let mut inc_patterns = Vec::new();
        for p in includes {
            if let Some(pat) = ObjectPattern::parse(p.as_ref())? {
                inc_patterns.push(pat);
            }
        }

        let mut exc_patterns = Vec::new();
        for p in excludes {
            if let Some(pat) = ObjectPattern::parse(p.as_ref())? {
                exc_patterns.push(pat);
            }
        }

        Ok(Self {
            includes: inc_patterns,
            excludes: exc_patterns,
        })
    }

    /// Returns `true` if no inclusion and no exclusion rules are configured (matches everything).
    pub fn is_empty(&self) -> bool {
        self.includes.is_empty() && self.excludes.is_empty()
    }

    /// Returns the number of active inclusion patterns.
    pub fn include_count(&self) -> usize {
        self.includes.len()
    }

    /// Returns the number of active exclusion patterns.
    pub fn exclude_count(&self) -> usize {
        self.excludes.len()
    }

    /// Evaluates whether an object identified by `(schema, object_name)` matches the filter.
    ///
    /// Semantics per FRD.md §6 & SRS.md §5.1:
    /// 1. Test `exclude`. If excluded, return `false` (exclusion strictly overrides inclusion).
    /// 2. If `include` list is empty, return `true` (empty include = match all).
    /// 3. Otherwise, return `true` if at least one `include` pattern matches, else `false`.
    pub fn matches(&self, schema: &str, object_name: &str) -> bool {
        // Exclusion strictly overrides inclusion
        for exc in &self.excludes {
            if exc.matches(schema, object_name) {
                return false;
            }
        }

        // Empty inclusion list = match all
        if self.includes.is_empty() {
            return true;
        }

        // Inclusion check
        for inc in &self.includes {
            if inc.matches(schema, object_name) {
                return true;
            }
        }

        false
    }

    /// Evaluates whether a canonical identifier matches the filter.
    ///
    /// Handles both `SCHEMA.OBJECT` and unqualified `OBJECT`.
    pub fn matches_canonical(&self, canonical_identifier: &str) -> bool {
        let (schema, object) = split_canonical(canonical_identifier);
        self.matches(schema, object)
    }

    /// Evaluates whether an unqualified object name matches the filter.
    pub fn matches_name(&self, object_name: &str) -> bool {
        self.matches("", object_name)
    }
}

// =========================================================================
// Helpers
// =========================================================================

/// Tokenizes a pattern string into wildcard tokens (`*`, `?`, literal chars),
/// supporting `\` escaping.
fn tokenize_pattern(pattern: &str, full_context: &str) -> Result<Vec<Token>, FilterError> {
    let mut tokens = Vec::new();
    let mut chars = pattern.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                if let Some(escaped) = chars.next() {
                    tokens.push(Token::Literal(escaped));
                } else {
                    return Err(FilterError::TrailingEscape(full_context.to_string()));
                }
            }
            '*' => {
                // Collapse consecutive '*' wildcards
                if tokens.last() != Some(&Token::AnySeq) {
                    tokens.push(Token::AnySeq);
                }
            }
            '?' => {
                tokens.push(Token::AnyChar);
            }
            literal => {
                tokens.push(Token::Literal(literal));
            }
        }
    }

    Ok(tokens)
}

/// Matches wildcard tokens against target string.
///
/// Uses efficient 2-pointer backtracking with O(1) extra space.
fn match_tokens(tokens: &[Token], target: &str, case_insensitive: bool) -> bool {
    let target_chars: Vec<char> = target.chars().collect();
    let mut p_idx = 0;
    let mut t_idx = 0;
    let mut star_idx = None;
    let mut match_idx = 0;

    while t_idx < target_chars.len() {
        if p_idx < tokens.len() && match_single_token(&tokens[p_idx], target_chars[t_idx], case_insensitive) {
            p_idx += 1;
            t_idx += 1;
        } else if p_idx < tokens.len() && tokens[p_idx] == Token::AnySeq {
            star_idx = Some(p_idx);
            p_idx += 1;
            match_idx = t_idx;
        } else if let Some(star) = star_idx {
            p_idx = star + 1;
            match_idx += 1;
            t_idx = match_idx;
        } else {
            return false;
        }
    }

    // Skip any trailing '*' wildcards in pattern
    while p_idx < tokens.len() && tokens[p_idx] == Token::AnySeq {
        p_idx += 1;
    }

    p_idx == tokens.len()
}

/// Matches a single non-`*` token against a target character.
fn match_single_token(token: &Token, target_ch: char, case_insensitive: bool) -> bool {
    match token {
        Token::AnyChar => true,
        Token::Literal(lit) => {
            if case_insensitive {
                lit.to_lowercase().eq(target_ch.to_lowercase())
            } else {
                *lit == target_ch
            }
        }
        Token::AnySeq => false,
    }
}

/// Strips enclosing double quotes if present.
fn strip_enclosing_quotes(s: &str) -> &str {
    if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

/// Splits a canonical identifier into `(schema, object)`.
/// Respects double-quoted identifier boundaries.
fn split_canonical(canonical: &str) -> (&str, &str) {
    let trimmed = canonical.trim();
    let mut in_quote = false;
    let chars: Vec<char> = trimmed.chars().collect();

    for (i, &ch) in chars.iter().enumerate() {
        if ch == '"' {
            in_quote = !in_quote;
        } else if ch == '.' && !in_quote {
            return (&trimmed[..i], &trimmed[i + 1..]);
        }
    }

    ("", trimmed)
}

// =========================================================================
// Unit Tests
// =========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_empty_filter_matches_all() {
        let filter = ObjectFilter::default();
        assert!(filter.is_empty());
        assert!(filter.matches("SCOTT", "EMP"));
        assert!(filter.matches("HR", "DEPARTMENTS"));
        assert!(filter.matches_canonical("SCOTT.EMP"));
        assert!(filter.matches_name("EMP"));
    }

    #[test]
    fn test_empty_config_deserialization() {
        let toml_str = r#"
            [filter]
            include = ["", ""]
            exclude = ["", ""]
        "#;
        #[derive(Deserialize)]
        struct Root {
            filter: FilterConfig,
        }
        let root: Root = toml::from_str(toml_str).expect("Valid TOML");
        let filter = root.filter.build().expect("Filter build");
        assert!(filter.is_empty());
        assert!(filter.matches("SCOTT", "EMP"));
    }

    #[test]
    fn test_inclusion_exact_and_qualified() {
        let filter = ObjectFilter::new(
            vec!["SCOTT.EMP", "HR.DEPT"],
            Vec::<&str>::new(),
        )
        .expect("Valid filter");

        assert_eq!(filter.include_count(), 2);
        assert_eq!(filter.exclude_count(), 0);

        assert!(filter.matches("SCOTT", "EMP"));
        assert!(filter.matches("HR", "DEPT"));
        assert!(!filter.matches("SCOTT", "DEPT"));
        assert!(!filter.matches("HR", "EMP"));
        assert!(!filter.matches("OTHER", "OTHER"));
    }

    #[test]
    fn test_unqualified_object_matches_any_schema() {
        let filter = ObjectFilter::new(
            vec!["EMP", "DEPT_*"],
            Vec::<&str>::new(),
        )
        .expect("Valid filter");

        assert!(filter.matches("SCOTT", "EMP"));
        assert!(filter.matches("HR", "EMP"));
        assert!(filter.matches("PUBLIC", "DEPT_SALES"));
        assert!(!filter.matches("SCOTT", "BONUS"));
    }

    #[test]
    fn test_case_insensitive_matching_for_unquoted_names() {
        let filter = ObjectFilter::new(
            vec!["scott.emp", "hr.tbl_*"],
            Vec::<&str>::new(),
        )
        .expect("Valid filter");

        // Unquoted pattern matches uppercase Oracle metadata
        assert!(filter.matches("SCOTT", "EMP"));
        assert!(filter.matches("scott", "emp"));
        assert!(filter.matches("Scott", "Emp"));
        assert!(filter.matches("HR", "TBL_ORDERS"));
        assert!(filter.matches("hr", "tbl_orders"));
    }

    #[test]
    fn test_case_sensitive_matching_for_quoted_names() {
        let filter = ObjectFilter::new(
            vec![r#""scott"."emp""#, r#""MixedCase""#],
            Vec::<&str>::new(),
        )
        .expect("Valid filter");

        // Quoted pattern must match exact case
        assert!(filter.matches("scott", "emp"));
        assert!(!filter.matches("SCOTT", "EMP"));
        assert!(!filter.matches("scott", "EMP"));

        // Unqualified quoted pattern
        assert!(filter.matches("ANY_SCHEMA", "MixedCase"));
        assert!(!filter.matches("ANY_SCHEMA", "MIXEDCASE"));
        assert!(!filter.matches("ANY_SCHEMA", "mixedcase"));
    }

    #[test]
    fn test_exclusion_strictly_overrides_inclusion() {
        let filter = ObjectFilter::new(
            vec!["SCOTT.*", "HR.EMP"],
            vec!["SCOTT.SALARY_*", "HR.EMP"],
        )
        .expect("Valid filter");

        // In include, not in exclude -> match
        assert!(filter.matches("SCOTT", "EMP"));
        assert!(filter.matches("SCOTT", "BONUS"));

        // In include AND in exclude -> rejected (exclusion wins)
        assert!(!filter.matches("SCOTT", "SALARY_REPORT"));
        assert!(!filter.matches("HR", "EMP"));

        // Not in include -> rejected
        assert!(!filter.matches("OTHER", "TABLE"));
    }

    #[test]
    fn test_exclusion_only_matches_all_others() {
        let filter = ObjectFilter::new(
            Vec::<&str>::new(),
            vec!["SYS.*", "SYSTEM.*", "*_TEMP"],
        )
        .expect("Valid filter");

        assert!(filter.matches("SCOTT", "EMP"));
        assert!(filter.matches("HR", "ORDERS"));
        assert!(!filter.matches("SYS", "DUAL"));
        assert!(!filter.matches("SYSTEM", "HELP"));
        assert!(!filter.matches("SCOTT", "ORDERS_TEMP"));
    }

    #[test]
    fn test_wildcard_matching() {
        let filter = ObjectFilter::new(
            vec!["SCOTT.E?P", "SCOTT.F_*_AUDIT"],
            Vec::<&str>::new(),
        )
        .expect("Valid filter");

        assert!(filter.matches("SCOTT", "EMP"));
        assert!(filter.matches("SCOTT", "EXP"));
        assert!(!filter.matches("SCOTT", "EMMP"));

        assert!(filter.matches("SCOTT", "INVENTORY_LEDGER_AUDIT"));
        assert!(filter.matches("SCOTT", "PRODUCTS_AUDIT"));
        assert!(!filter.matches("SCOTT", "INVENTORY_LEDGER"));
    }

    #[test]
    fn test_escaped_wildcard() {
        let filter = ObjectFilter::new(
            vec![r#"SCOTT.TEST\*"#],
            Vec::<&str>::new(),
        )
        .expect("Valid filter");

        assert!(filter.matches("SCOTT", "TEST*"));
        assert!(!filter.matches("SCOTT", "TESTING"));
    }

    #[test]
    fn test_dot_inside_quoted_identifier() {
        let filter = ObjectFilter::new(
            vec![r#""MY.SCHEMA"."MY.TABLE""#],
            Vec::<&str>::new(),
        )
        .expect("Valid filter");

        assert!(filter.matches("MY.SCHEMA", "MY.TABLE"));
        assert!(!filter.matches("MY", "SCHEMA.MY.TABLE"));
    }

    #[test]
    fn test_canonical_identifier_matching() {
        let filter = ObjectFilter::new(
            vec!["SCOTT.EMP", "ORDERS"],
            vec!["SCOTT.EMP_ARCHIVE"],
        )
        .expect("Valid filter");

        assert!(filter.matches_canonical("SCOTT.EMP"));
        assert!(filter.matches_canonical("HR.ORDERS"));
        assert!(!filter.matches_canonical("SCOTT.EMP_ARCHIVE"));
        assert!(!filter.matches_canonical("HR.OTHER"));
    }

    #[test]
    fn test_malformed_pattern_errors() {
        assert!(ObjectPattern::parse(r#""UNCLOSED"#).is_err());
        assert!(ObjectPattern::parse(r#"SCOTT.A.B"#).is_err());
        assert!(ObjectPattern::parse(r#"SCOTT.TEST\"#).is_err());
        assert!(ObjectPattern::parse(r#".OBJECT"#).is_err());
        assert!(ObjectPattern::parse(r#"SCHEMA."#).is_err());
    }
}
