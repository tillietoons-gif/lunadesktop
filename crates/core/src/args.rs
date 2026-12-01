//! Parsed command-line arguments for one command.

use std::collections::HashMap;

/// Parsed command-line arguments for one command.
#[derive(Clone, Debug, Default)]
pub struct Args {
    /// Positional arguments, in order.
    pub positionals: Vec<String>,
    /// `--name value` flags.
    pub flags: HashMap<String, String>,
    /// Boolean flags (`--flag` with no value).
    pub bools: std::collections::HashSet<String>,
}

impl Args {
    /// Value of a `--name` flag, or a positional fallback.
    pub fn flag(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }

    /// Positional argument at an index.
    pub fn positional(&self, index: usize) -> Option<&str> {
        self.positionals.get(index).map(String::as_str)
    }

    /// Whether a boolean flag (or any flag) was passed.
    pub fn has(&self, name: &str) -> bool {
        self.bools.contains(name) || self.flags.contains_key(name)
    }

    /// Integer flag value, parsed.
    pub fn flag_int(&self, name: &str) -> Option<i64> {
        self.flag(name).and_then(|v| v.parse().ok())
    }
}

/// Parse raw trailing arguments into positionals and flags.
/// `--name=value` and `--name value` are both accepted; a bare
/// `--name` is a boolean flag.
pub fn parse_args(raw: &[String]) -> Args {
    let mut args = Args::default();
    let mut i = 0;
    while i < raw.len() {
        let item = &raw[i];
        if let Some(long) = item.strip_prefix("--") {
            if let Some((name, value)) = long.split_once('=') {
                args.flags.insert(name.to_string(), value.to_string());
            } else if i + 1 < raw.len() && !raw[i + 1].starts_with('-') {
                args.flags.insert(long.to_string(), raw[i + 1].clone());
                i += 1;
            } else {
                args.bools.insert(long.to_string());
            }
        } else if item.starts_with('-') && item.len() == 2 {
            // Short flag, e.g. `-i`.
            args.bools.insert(item[1..].to_string());
        } else {
            args.positionals.push(item.clone());
        }
        i += 1;
    }
    args
}
