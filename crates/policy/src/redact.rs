//! Value-based redaction (E4): detect secrets by VALUE shape as
//! well as by key name, in snapshots, traces, logs, and error
//! details. A secret under an innocent key name is still redacted.
//!
//! What counts as secret-shaped:
//! - known token / key prefixes (`sk-`, `AKIA`, `ghp_`, `xox-`, …)
//! - JWT-shaped values (three base64 segments)
//! - card-like digit runs that pass the Luhn check
//! - high-entropy strings (long, mixed classes, high Shannon entropy)
//! - password-like strings (short, mixed classes, contains a symbol)
//!
//! Short plain words (`Tillie`, `Submit`, `FixtureApp`) are never
//! redacted: they are too short, single-class, or low-entropy.

use serde_json::Value;

/// Redaction mode for snapshots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedactionMode {
    /// No redaction (local only, explicit flag).
    Off,
    /// Default for traces and shares: secret-shaped values and
    /// values under sensitive key names are hidden.
    Standard,
    /// Also hides the names of sensitive fields.
    Strict,
}

impl RedactionMode {
    /// Parse a mode name; unknown names fall back to standard (the
    /// safe default, never off).
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "off" => Self::Off,
            "strict" => Self::Strict,
            _ => Self::Standard,
        }
    }

    /// Wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Standard => "standard",
            Self::Strict => "strict",
        }
    }
}

/// Replacement for a redacted value.
pub const REDACTED: &str = "[REDACTED]";

/// Key-name tokens that mark a field sensitive, matched after
/// splitting on non-alphanumerics and camelCase boundaries.
const SENSITIVE_TOKENS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "apikey",
    "api",
    "key",
    "auth",
    "credential",
    "card",
    "cc",
    "cvv",
    "cvc",
    "ssn",
    "pin",
    "bearer",
    "private",
    "session",
    "encryption",
    "client",
    "access",
];

/// Whether a key name marks its value sensitive. `api_key`,
/// `clientSecret`, `accessToken` match; `name`, `title`, `value`,
/// `description` do not.
pub fn is_sensitive_key(key: &str) -> bool {
    for token in split_key_tokens(key) {
        let lower = token.to_ascii_lowercase();
        // `api` alone is not sensitive ("api version" is harmless);
        // `key` alone is, as are the compound tokens.
        if lower == "api" {
            continue;
        }
        if SENSITIVE_TOKENS.contains(&lower.as_str()) {
            return true;
        }
    }
    false
}

/// Split a key on non-alphanumerics and camelCase boundaries.
fn split_key_tokens(key: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut prev_lower = false;
    for ch in key.chars() {
        if ch.is_alphanumeric() {
            if ch.is_uppercase() && prev_lower && !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            current.push(ch);
            prev_lower = ch.is_lowercase() || ch.is_ascii_digit();
        } else {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            prev_lower = false;
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Whether a string value looks like a secret by its shape.
/// Prefix and card checks run before the whitespace guard: a PEM
/// private-key header and a spaced card number
/// (`4111 1111 1111 1111`) are secrets even though they contain
/// spaces. Multi-word strings are otherwise never secret-shaped (a
/// passphrase with spaces cannot be told apart from ordinary text
/// by shape alone).
pub fn looks_like_secret(value: &str) -> bool {
    let value = value.trim();
    if value.len() < 8 {
        return false;
    }
    if has_secret_prefix(value) || looks_like_card(value) || looks_like_jwt(value) {
        return true;
    }
    if value.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    if looks_like_token(value) || looks_like_password(value) {
        return true;
    }
    false
}

/// Known secret prefixes.
fn has_secret_prefix(value: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "sk-",
        "sk_live",
        "sk-proj-",
        "AKIA",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
        "xoxs-",
        "AIza",
        "-----BEGIN",
        "dop_v1_",
        "glpat-",
        "hf_",
        "SG.",
        "sq0atp-",
        "ya29.",
    ];
    PREFIXES.iter().any(|p| value.starts_with(p))
}

/// Three dot-separated base64-ish segments.
fn looks_like_jwt(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    if parts.len() != 3 {
        return false;
    }
    parts.iter().all(|p| {
        p.len() >= 8
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '=')
    })
}

/// 13–19 digits (spaces/dashes allowed) that pass Luhn.
fn looks_like_card(value: &str) -> bool {
    let digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
    if !(13..=19).contains(&digits.len()) {
        return false;
    }
    if value
        .chars()
        .any(|c| !(c.is_ascii_digit() || c == ' ' || c == '-'))
    {
        return false;
    }
    luhn_valid(&digits)
}

/// Luhn checksum.
fn luhn_valid(digits: &str) -> bool {
    let mut sum = 0u32;
    let mut double = false;
    for ch in digits.chars().rev() {
        let Some(mut d) = ch.to_digit(10) else {
            return false;
        };
        if double {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
        double = !double;
    }
    !digits.is_empty() && sum.is_multiple_of(10)
}

/// Long, mixed-class, high-entropy token (API keys, session tokens).
/// Approval ids (`ap-…`) are identifiers, not secrets: they are
/// single-use, expire in five minutes, and are printed to the caller
/// in the envelope, so they stay visible in logs.
fn looks_like_token(value: &str) -> bool {
    if value.len() < 20 || value.starts_with("ap-") {
        return false;
    }
    let classes = char_classes(value);
    if classes < 2 {
        return false;
    }
    shannon_entropy(value) >= 3.8
}

/// Shorter password-like string: mixed classes and a symbol.
/// Values starting with `@` are refs, not passwords. Approval ids
/// (`ap-…`) are identifiers, not secrets. A string whose only
/// symbols are `-`/`_` and which has no uppercase letter is a
/// hyphenated identifier (`w-fixture-1`, `run-1-2-3`), not a
/// password — real password-like strings have an uppercase letter
/// or a stronger symbol (`@`, `!`, `&`, …).
fn looks_like_password(value: &str) -> bool {
    if value.len() < 8 || value.starts_with('@') || value.starts_with("ap-") {
        return false;
    }
    let classes = char_classes(value);
    let has_symbol = value.chars().any(|c| !c.is_alphanumeric());
    let has_upper = value.chars().any(|c| c.is_uppercase());
    let has_strong_symbol = value
        .chars()
        .any(|c| !c.is_alphanumeric() && c != '-' && c != '_');
    classes >= 3 && has_symbol && (has_upper || has_strong_symbol)
}

/// Number of character classes present (lower, upper, digit, symbol).
fn char_classes(value: &str) -> usize {
    let mut classes = 0;
    if value.chars().any(|c| c.is_lowercase()) {
        classes += 1;
    }
    if value.chars().any(|c| c.is_uppercase()) {
        classes += 1;
    }
    if value.chars().any(|c| c.is_ascii_digit()) {
        classes += 1;
    }
    if value.chars().any(|c| !c.is_alphanumeric()) {
        classes += 1;
    }
    classes
}

/// Shannon entropy in bits per character.
fn shannon_entropy(value: &str) -> f64 {
    let mut counts = [0usize; 256];
    let mut total = 0usize;
    for byte in value.bytes() {
        counts[byte as usize] += 1;
        total += 1;
    }
    if total == 0 {
        return 0.0;
    }
    let mut entropy = 0.0;
    for count in counts {
        if count == 0 {
            continue;
        }
        let p = count as f64 / total as f64;
        entropy -= p * p.log2();
    }
    entropy
}

/// Whether a token is an `error:CODE` outcome (structural, never a
/// secret).
fn is_error_code_token(word: &str) -> bool {
    let Some(code) = word.strip_prefix("error:") else {
        return false;
    };
    !code.is_empty() && code.chars().all(|c| c.is_ascii_uppercase() || c == '_')
}

/// Redact one string value if it is secret-shaped.
pub fn redact_value(value: &str) -> String {
    if looks_like_secret(value) {
        REDACTED.to_string()
    } else {
        value.to_string()
    }
}

/// Redact secret-shaped substrings inside a free-text line (audit
/// logs, error details): whitespace-separated tokens that look like
/// secrets are replaced. `key=value` pairs are checked on the value
/// side only, so `app=FixtureApp` is untouched while
/// `value=sk-live-…` becomes `value=[REDACTED]`. Ordinary words are
/// untouched. The first token (an audit timestamp in brackets) and
/// `error:CODE` outcomes are structural, never secrets.
pub fn redact_text(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for (index, word) in line.split_inclusive(' ').enumerate() {
        if index == 0 || is_error_code_token(word.trim_end()) {
            out.push_str(word);
            continue;
        }
        let (body, space) = match word.strip_suffix(' ') {
            Some(body) => (body, " "),
            None => (word, ""),
        };
        // Split off surrounding punctuation, keeping it.
        let start = body
            .find(|c: char| c.is_alphanumeric() || c == '-' || c == '_' || c == '@' || c == '.')
            .unwrap_or(body.len());
        let end = body
            .rfind(|c: char| c.is_alphanumeric() || c == '-' || c == '_' || c == '@' || c == '.')
            .map(|i| i + 1)
            .unwrap_or(0);
        if start >= end {
            out.push_str(word);
            continue;
        }
        let (prefix, rest) = body.split_at(start);
        let (core, suffix) = rest.split_at(end - start);
        let replacement = if let Some((key, value)) = core.split_once('=') {
            if looks_like_secret(value) {
                format!("{key}={REDACTED}")
            } else {
                core.to_string()
            }
        } else if looks_like_secret(core) {
            REDACTED.to_string()
        } else {
            core.to_string()
        };
        out.push_str(prefix);
        out.push_str(&replacement);
        out.push_str(suffix);
        out.push_str(space);
    }
    out
}

/// Redact a JSON value: secret-shaped string values, and values
/// under sensitive key names. In strict mode, the names of sensitive
/// fields are hidden too, and accessibility-tree element names and
/// descriptions are hidden when the element is sensitive.
pub fn redact_json(value: &Value, mode: RedactionMode) -> Value {
    match mode {
        RedactionMode::Off => value.clone(),
        RedactionMode::Standard => redact_json_inner(value, false),
        RedactionMode::Strict => redact_json_inner(value, true),
    }
}

fn redact_json_inner(value: &Value, strict: bool) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            let sensitive_element = strict && is_sensitive_element(map);
            for (key, item) in map {
                if strict && is_sensitive_key(key) {
                    out.insert(REDACTED.to_string(), Value::String(REDACTED.to_string()));
                    continue;
                }
                if sensitive_element && (key == "name" || key == "description" || key == "value") {
                    out.insert(key.clone(), Value::String(REDACTED.to_string()));
                    continue;
                }
                match item {
                    Value::String(text) => {
                        if is_sensitive_key(key) || looks_like_secret(text) {
                            out.insert(key.clone(), Value::String(REDACTED.to_string()));
                        } else {
                            out.insert(key.clone(), Value::String(text.clone()));
                        }
                    }
                    _ => {
                        out.insert(key.clone(), redact_json_inner(item, strict));
                    }
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(|v| redact_json_inner(v, strict)).collect())
        }
        Value::String(text) => {
            if looks_like_secret(text) {
                Value::String(REDACTED.to_string())
            } else {
                Value::String(text.clone())
            }
        }
        other => other.clone(),
    }
}

/// Whether an accessibility-tree element object is sensitive: its
/// name or description names a secret field, or its value is
/// secret-shaped.
fn is_sensitive_element(map: &serde_json::Map<String, Value>) -> bool {
    let name = map.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let description = map
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let value = map.get("value").and_then(|v| v.as_str()).unwrap_or("");
    is_sensitive_key(name) || is_sensitive_key(description) || looks_like_secret(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn innocent_values_are_not_redacted() {
        for value in [
            "Tillie",
            "Submit",
            "FixtureApp",
            "Welcome to FixtureApp",
            "Your name",
            "hello",
            "Tillie2026",
            "123",
            "w-fixture-1",
            "run-1-2-3",
            "my-app-2",
        ] {
            assert!(!looks_like_secret(value), "{value}");
        }
    }

    #[test]
    fn secret_prefixes_are_redacted() {
        // All values below are fake test values. Each one is built
        // with concat! so no token-shaped literal sits in the file
        // for secret scanners to flag. None is a real credential.
        for value in [
            concat!("sk-", "live-4eC39HqLyjWDarjtT1zdp7dc"),
            concat!("sk-", "proj-abc123XYZ456def789"),
            concat!("AKIA", "IOSFODNN7EXAMPLE"),
            concat!("ghp_", "16C7e42F292c6912E7710c838347Ae178B4a"),
            concat!("github_pat_", "11ABCDEFG0a1b2c3d4e5f6"),
            concat!("xox", "b-123456789012-1234567890123-AbCdEfGhIjKlMnOpQrStUv"),
            concat!("AIza", "SyD4iK7vX0x9aBcDeFgHiJkLmNoPqRsTuVw"),
            concat!("-----BEGIN ", "PRIVATE KEY-----"),
            concat!("glpat-", "abcdefghijklmnopqrst"),
        ] {
            assert!(looks_like_secret(value), "{value}");
        }
    }

    #[test]
    fn card_numbers_passing_luhn_are_redacted() {
        // Test card numbers (Luhn-valid), plain and spaced.
        assert!(looks_like_secret("4242424242424242"));
        assert!(looks_like_secret("4111 1111 1111 1111"));
        assert!(looks_like_secret("378282246310005"));
        // Same length, failing Luhn, is not card-shaped.
        assert!(!looks_like_secret("4242424242424241"));
    }

    #[test]
    fn high_entropy_tokens_and_jwts_are_redacted() {
        assert!(looks_like_secret(
            "dGhpcyBpcyBhIHRlc3QgdG9rZW4xMjM0NTY3ODkw"
        ));
        assert!(looks_like_secret(
            "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U"
        ));
        assert!(looks_like_secret("9f2$Kp7!xQw3#zRt8&vBn5@mJk1"));
    }

    #[test]
    fn password_like_values_are_redacted() {
        assert!(looks_like_secret("P@ssw0rd!"));
        assert!(looks_like_secret("Tr0ub4dor&3!"));
    }

    #[test]
    fn json_redaction_catches_innocent_keys() {
        // Realistic secret-shaped values under innocent key names
        // MUST be redacted — this is the whole point of E4.
        // Fake values, built with concat! so no token-shaped
        // literal sits in the file for secret scanners to flag.
        let value = json!({
            "nickname": concat!("sk-", "live-4eC39HqLyjWDarjtT1zdp7dc"),
            "note": concat!("AKIA", "IOSFODNN7EXAMPLE"),
            "label": "4111 1111 1111 1111",
            "comment": "Tillie",
            "name": "Submit",
            "password": "not-a-secret-shape-but-sensitive-key",
            "nested": {"field": concat!("ghp_", "16C7e42F292c6912E7710c838347Ae178B4a")}
        });
        let redacted = redact_json(&value, RedactionMode::Standard);
        assert_eq!(redacted["nickname"], json!(REDACTED));
        assert_eq!(redacted["note"], json!(REDACTED));
        assert_eq!(redacted["label"], json!(REDACTED));
        assert_eq!(redacted["comment"], json!("Tillie"));
        assert_eq!(redacted["name"], json!("Submit"));
        assert_eq!(redacted["password"], json!(REDACTED));
        assert_eq!(redacted["nested"]["field"], json!(REDACTED));
    }

    #[test]
    fn strict_mode_hides_sensitive_names() {
        let value = json!({
            "role": "textField",
            "name": "apiKey",
            "description": "Your API key",
            "value": "not-secret-shaped"
        });
        let redacted = redact_json(&value, RedactionMode::Strict);
        assert_eq!(redacted["name"], json!(REDACTED));
        assert_eq!(redacted["description"], json!(REDACTED));
        assert_eq!(redacted["value"], json!(REDACTED));
        // Standard mode keeps the name, hides the value only when
        // the key or the value is secret-shaped.
        let standard = redact_json(&value, RedactionMode::Standard);
        assert_eq!(standard["name"], json!("apiKey"));
    }

    #[test]
    fn off_mode_changes_nothing() {
        let value = json!({"nickname": "sk-live-abc", "password": "x"});
        assert_eq!(redact_json(&value, RedactionMode::Off), value);
    }

    #[test]
    fn redact_text_keeps_audit_structure() {
        // Timestamps, error codes, and approval ids are structural:
        // they must survive redaction, or the log is unreadable.
        let line = "[2026-11-29T21:03:11Z] action error:POLICY_DENIED command=clipboard-set tier=high pending approval ap-1fv2g6e0s4fm6";
        assert_eq!(redact_text(line), line);
        let line = "[2026-11-29T21:03:11Z] policy allowed command=click app=FixtureApp ref=@sabc:e1 tier=medium";
        assert_eq!(redact_text(line), line);
        // Relay audit attribution survives: "viewer device=…"
        // (separate words) is an identifier, not a secret — the
        // older "viewer:dev" shape was redacted as password-like.
        let line = "[2026-12-01T05:09:38Z] relay pause command=relay by=viewer device=e2e-manual";
        assert_eq!(redact_text(line), line);
    }

    #[test]
    fn redact_text_keeps_ordinary_words() {
        let line = "policy allowed command=click app=FixtureApp ref=@sabc:e1";
        assert_eq!(redact_text(line), line);
        // Fake value, built with concat! so no token-shaped
        // literal sits in the file for secret scanners to flag.
        let secret_line = concat!("type value=", "sk-", "live-4eC39HqLyjWDarjtT1zdp7dc", " app=FixtureApp");
        assert!(redact_text(secret_line).contains(REDACTED));
        assert!(!redact_text(secret_line).contains("sk-live"));
    }
}
