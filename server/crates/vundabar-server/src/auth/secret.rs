//! Secret wrapper whose `Debug`/`Display` emit `[redacted]` and whose bytes
//! are zeroized on drop. Re-exported from `vundabar_ao3` so the workspace
//! shares one canonical type.

pub use vundabar_ao3::SecretString;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_and_display_are_redacted() {
        let secret = SecretString::new("vnd_supersecrettoken");
        assert_eq!(format!("{secret:?}"), "[redacted]");
        assert_eq!(format!("{secret}"), "[redacted]");
        assert!(!format!("{secret:?}").contains("supersecret"));
        assert_eq!(secret.expose(), "vnd_supersecrettoken");
    }

    #[test]
    fn into_inner_returns_plaintext_and_len_works() {
        let secret = SecretString::from("abc");
        assert_eq!(secret.len(), 3);
        assert!(!secret.is_empty());
        assert_eq!(secret.into_inner(), "abc");
    }
}
