//! Snapshot ids, ref parsing, capture proof, and strict resolution.
//!
//! Refs are always qualified: `@<snapshot_id>:e<N>`. Bare `@e1` is
//! rejected with `INVALID_ARGS`. Resolution re-reads the recorded
//! window in full: zero matches over a complete observation is
//! `STALE_REF`, two or more is `AMBIGUOUS_TARGET`, incomplete evidence
//! is `TIMEOUT`. Stale and ambiguous are not retryable.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{Disposition, LunaError};
use crate::snapshot::{Element, Snapshot, Window};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Generate a snapshot id: `s` + base36 hash of
/// (nanotime, pid, counter, random-ish state).
pub fn new_snapshot_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let counter = COUNTER.fetch_add(1, Ordering::SeqCst);
    let pid = std::process::id() as u64;
    let mut state = nanos ^ counter.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ pid.wrapping_shl(17);
    state ^= state >> 33;
    state = state.wrapping_mul(0xff51_afd7_ed55_8ccd);
    state ^= state >> 33;
    format!("s{}", to_base36(state))
}

fn to_base36(mut value: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if value == 0 {
        return "0".to_string();
    }
    let mut out = Vec::new();
    while value > 0 {
        out.push(DIGITS[(value % 36) as usize]);
        value /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_else(|_| "0".to_string())
}

/// Identity proof recorded at capture time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureProof {
    /// Exactly one element matched the full predicate at capture.
    Unique,
    /// Two or more matched at capture (ref is unsafe to use).
    Twins,
    /// The capture read was incomplete, so uniqueness was not proven.
    Unproven,
}

/// Kind of ref: a tree (accessibility) ref `e<N>` or a vision
/// ref `v<N>`. The two kinds are never mixed silently: a vision
/// ref is always rendered with `v` and carries `source: vision`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RefKind {
    /// Accessibility-tree ref (`e<N>`).
    Tree,
    /// Vision ref (`v<N>`).
    Vision,
}

impl RefKind {
    /// Wire letter for this kind (`e` or `v`).
    pub fn letter(self) -> &'static str {
        match self {
            Self::Tree => "e",
            Self::Vision => "v",
        }
    }

    /// Kind from a ref letter; anything else is not a ref kind.
    pub fn from_letter(letter: &str) -> Option<Self> {
        match letter {
            "e" => Some(Self::Tree),
            "v" => Some(Self::Vision),
            _ => None,
        }
    }
}

/// A parsed, qualified ref: `@<snapshot_id>:e<N>` or
/// `@<snapshot_id>:v<N>` (vision).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedRef {
    /// Snapshot id.
    pub snapshot_id: String,
    /// Element number.
    pub number: u64,
    /// Ref kind (tree or vision).
    pub kind: RefKind,
}

impl ParsedRef {
    /// Render back to `@<snapshot_id>:e<N>` or `:v<N>`.
    pub fn render(&self) -> String {
        format!(
            "@{}:{}{}",
            self.snapshot_id,
            self.kind.letter(),
            self.number
        )
    }
}

/// Parse a ref string. Bare `@e<N>` / `@v<N>` and anything
/// malformed are rejected with `INVALID_ARGS`.
pub fn parse_ref(text: &str) -> Result<ParsedRef, LunaError> {
    let text = text.trim();
    let rest = text.strip_prefix('@').ok_or_else(|| {
        LunaError::invalid_args(format!("ref must start with '@': {text}"))
            .with_suggestion("Use a qualified ref such as @s8f3k2p9:e5.")
    })?;
    if !rest.contains(':') {
        return Err(LunaError::invalid_args(format!(
            "bare ref '{text}' is not allowed; refs must be qualified as @<snapshot_id>:e<N>"
        ))
        .with_suggestion("Re-snapshot and use the qualified ref from the new snapshot."));
    }
    let (snapshot_id, elem) = rest.split_once(':').unwrap_or((rest, ""));
    if snapshot_id.is_empty() || !snapshot_id.starts_with('s') {
        return Err(LunaError::invalid_args(format!(
            "invalid snapshot id in ref '{text}'"
        )));
    }
    let (letter, number_text) = elem.split_at(1);
    let kind = RefKind::from_letter(letter).ok_or_else(|| {
        LunaError::invalid_args(format!("ref element must look like e<N> or v<N>: '{text}'"))
    })?;
    let number: u64 = number_text.parse().map_err(|_| {
        LunaError::invalid_args(format!("ref element number is not a number: '{text}'"))
    })?;
    Ok(ParsedRef {
        snapshot_id: snapshot_id.to_string(),
        number,
        kind,
    })
}

/// One saved ref, as stored in a refmap.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedRef {
    /// Ref number within its snapshot.
    pub number: u64,
    /// Snapshot id.
    pub snapshot_id: String,
    /// Role of the element.
    pub role: String,
    /// Stable identity: name.
    #[serde(default)]
    pub name: String,
    /// Stable identity: description.
    #[serde(default)]
    pub description: String,
    /// Stable identity: value at capture.
    #[serde(default)]
    pub value: String,
    /// Owning process id.
    #[serde(default)]
    pub pid: u32,
    /// App that owns the window (Phase 3: policy needs the app for
    /// ref actions; older refmaps without it default to empty).
    #[serde(default)]
    pub app: String,
    /// Process-instance token (opaque per-process string).
    #[serde(default)]
    pub process_token: String,
    /// Source window id.
    #[serde(default)]
    pub window_id: String,
    /// Source window title.
    #[serde(default)]
    pub window_title: String,
    /// Bounds hash at capture (geometry is never identity).
    #[serde(default)]
    pub bounds_hash: u64,
    /// Capabilities the element advertised.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Identity proof at capture.
    pub proof: CaptureProof,
    /// Ref kind: "tree" (accessibility) or "vision". Older refmaps
    /// without this field default to "tree".
    #[serde(default = "default_kind")]
    pub kind: String,
    /// Where the element came from: "accessibility" or "vision".
    /// Vision and tree identity are never mixed silently.
    #[serde(default = "default_source")]
    pub source: String,
    /// Vision confidence score (0.0–1.0), only for vision refs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    /// Full identity element, for predicate matching on resolve.
    #[serde(default)]
    pub identity: Element,
}

fn default_kind() -> String {
    "tree".to_string()
}

fn default_source() -> String {
    "accessibility".to_string()
}

impl SavedRef {
    /// Build a saved ref from a captured element.
    pub fn from_element(
        snapshot_id: &str,
        number: u64,
        element: &Element,
        window: &Window,
        proof: CaptureProof,
    ) -> Self {
        Self {
            number,
            snapshot_id: snapshot_id.to_string(),
            role: element.role.clone(),
            name: element.name.clone(),
            description: element.description.clone(),
            value: element.value.clone(),
            pid: window.pid,
            app: String::new(),
            process_token: format!("pid-{}", window.pid),
            window_id: window.id.clone(),
            window_title: window.title.clone(),
            bounds_hash: element.bounds_hash(),
            capabilities: element.actions.clone(),
            proof,
            kind: "tree".to_string(),
            source: "accessibility".to_string(),
            confidence: None,
            identity: element.clone(),
        }
    }

    /// Build a saved vision ref from a grounded vision element.
    /// The identity element is built from the vision element's
    /// guessed role, text, and bounds; the confidence is recorded
    /// so the threshold check can run at action time.
    pub fn from_vision(
        snapshot_id: &str,
        number: u64,
        element: &luna_desktop_vision::VisionElement,
        window: &Window,
        proof: CaptureProof,
    ) -> Self {
        let identity = Element {
            role: element.role.clone(),
            name: element.text.clone(),
            bounds: crate::snapshot::Bounds {
                x: element.bounds.x,
                y: element.bounds.y,
                width: element.bounds.width,
                height: element.bounds.height,
            },
            ..Default::default()
        };
        Self {
            number,
            snapshot_id: snapshot_id.to_string(),
            role: element.role.clone(),
            name: element.text.clone(),
            description: String::new(),
            value: String::new(),
            pid: window.pid,
            app: window.app.clone(),
            process_token: format!("pid-{}", window.pid),
            window_id: window.id.clone(),
            window_title: window.title.clone(),
            bounds_hash: identity.bounds_hash(),
            capabilities: vec!["press".to_string()],
            proof,
            kind: "vision".to_string(),
            source: "vision".to_string(),
            confidence: Some(element.confidence),
            identity,
        }
    }

    /// Whether this saved ref is a vision ref.
    pub fn is_vision(&self) -> bool {
        self.kind == "vision" || self.source == "vision"
    }

    /// Render this saved ref as `@<snapshot_id>:e<N>` / `:v<N>`.
    pub fn render(&self) -> String {
        let letter = if self.is_vision() { "v" } else { "e" };
        format!("@{}:{}{}", self.snapshot_id, letter, self.number)
    }
}

/// Outcome of strict resolution.
#[derive(Clone, Debug)]
pub enum ResolveOutcome {
    /// Exactly one match; the live element.
    Resolved(Element),
    /// Zero matches over a complete observation.
    Stale,
    /// Two or more matches.
    Ambiguous(usize),
    /// Evidence was incomplete.
    Unknown,
}

/// Strictly resolve a saved ref against a fresh, full snapshot of the
/// recorded window. Counts the full identity predicate against one
/// complete whole-window read (depth 50).
pub fn resolve_strict(saved: &SavedRef, snapshot: &Snapshot) -> ResolveOutcome {
    if !snapshot.complete {
        return ResolveOutcome::Unknown;
    }
    let Some(window) = snapshot
        .windows
        .iter()
        .find(|w| w.id == saved.window_id)
        .or_else(|| snapshot.windows.first())
    else {
        return ResolveOutcome::Stale;
    };
    if window.pid != saved.pid {
        return ResolveOutcome::Stale;
    }
    let count = window.root.count_matches(&saved.identity, 50);
    match count {
        0 => ResolveOutcome::Stale,
        1 => {
            let found = window
                .root
                .find_first(&|el| el.matches_identity(&saved.identity), 50);
            match found {
                Some(el) => ResolveOutcome::Resolved(el),
                None => ResolveOutcome::Stale,
            }
        }
        n => ResolveOutcome::Ambiguous(n),
    }
}

/// Turn a resolution outcome into a result, with the spec's error
/// codes and retry rules. Stale and ambiguous are not retryable.
pub fn resolve_or_error(saved: &SavedRef, snapshot: &Snapshot) -> Result<Element, LunaError> {
    match resolve_strict(saved, snapshot) {
        ResolveOutcome::Resolved(el) => Ok(el),
        ResolveOutcome::Stale => Err(LunaError::new(
            crate::error::ErrorCode::StaleRef,
            format!(
                "ref {} no longer matches any element (saved_ref_absent)",
                saved.render()
            ),
            Disposition::not_delivered_unsafe(),
        )
        .with_suggestion("Re-snapshot and use the fresh ref.")
        .with_details(serde_json::json!({"reason": "saved_ref_absent", "retryable": false}))),
        ResolveOutcome::Ambiguous(n) => Err(LunaError::new(
            crate::error::ErrorCode::AmbiguousTarget,
            format!(
                "ref {} matches {n} elements (saved_ref_ambiguous)",
                saved.render()
            ),
            Disposition::not_delivered_unsafe(),
        )
        .with_suggestion("Re-snapshot and narrow the target by name or window.")
        .with_details(
            serde_json::json!({"reason": "saved_ref_ambiguous", "matches": n, "retryable": false}),
        )),
        ResolveOutcome::Unknown => Err(LunaError::timeout(format!(
            "could not prove the identity of ref @{}:e{} (identity_unknown)",
            saved.snapshot_id, saved.number
        ))
        .with_details(serde_json::json!({"reason": "identity_unknown"}))),
    }
}

/// Compute capture proof for an element against one complete
/// whole-window read.
pub fn capture_proof(element: &Element, window: &Window, complete: bool) -> CaptureProof {
    if !complete {
        return CaptureProof::Unproven;
    }
    match window.root.count_matches(element, 50) {
        1 => CaptureProof::Unique,
        0 => CaptureProof::Unproven,
        _ => CaptureProof::Twins,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Window {
        let button = Element {
            role: "button".to_string(),
            name: "Submit".to_string(),
            actions: vec!["press".to_string()],
            ..Default::default()
        };
        Window {
            id: "w1".to_string(),
            title: "Main".to_string(),
            pid: 42,
            root: Element {
                role: "window".to_string(),
                children: vec![button],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn parse_qualified_ok_bare_rejected() {
        let parsed = parse_ref("@s8f3k2p9:e5").expect("parse");
        assert_eq!(parsed.snapshot_id, "s8f3k2p9");
        assert_eq!(parsed.number, 5);
        assert!(parse_ref("@e5").is_err());
        assert_eq!(
            parse_ref("@e5").unwrap_err().code,
            crate::error::ErrorCode::InvalidArgs
        );
        assert!(parse_ref("e5").is_err());
    }

    #[test]
    fn resolve_unique_stale_ambiguous() {
        let window = tree();
        let el = window.root.children[0].clone();
        let saved = SavedRef::from_element("s1", 1, &el, &window, CaptureProof::Unique);
        let snap = Snapshot {
            snapshot_id: "s1".to_string(),
            app: "A".to_string(),
            complete: true,
            truncated: false,
            windows: vec![window.clone()],
            captured_at_ms: 0,
        };
        assert!(matches!(
            resolve_strict(&saved, &snap),
            ResolveOutcome::Resolved(_)
        ));
        let mut gone = window.clone();
        gone.root.children.clear();
        let snap2 = Snapshot {
            windows: vec![gone],
            ..snap.clone()
        };
        assert!(matches!(
            resolve_strict(&saved, &snap2),
            ResolveOutcome::Stale
        ));
        let mut twin = window.clone();
        twin.root.children.push(el.clone());
        let snap3 = Snapshot {
            windows: vec![twin],
            ..snap.clone()
        };
        assert!(matches!(
            resolve_strict(&saved, &snap3),
            ResolveOutcome::Ambiguous(2)
        ));
        let snap4 = Snapshot {
            complete: false,
            ..snap
        };
        assert!(matches!(
            resolve_strict(&saved, &snap4),
            ResolveOutcome::Unknown
        ));
    }

    #[test]
    fn snapshot_id_format() {
        let id = new_snapshot_id();
        assert!(id.starts_with('s'));
        assert!(id.len() > 2);
    }
}
