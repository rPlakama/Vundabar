//! Placeholder Read series/volume/chapter ordering (owned by the Read formats agent).

/// Natural sort key placeholder.
#[must_use]
pub fn natural_key(input: &str) -> String {
    input.to_ascii_lowercase()
}
