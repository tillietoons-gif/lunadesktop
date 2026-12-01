//! Held input state: keys and mouse buttons the daemon is holding
//! down. The daemon owns this state — never the stateless CLI — and
//! releases everything on session end, daemon stop, or crash recovery.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Keys and buttons currently held down.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HeldInput {
    /// Keys held down (e.g. `"shift"`, `"a"`).
    #[serde(default)]
    pub keys: BTreeSet<String>,
    /// Mouse buttons held down (e.g. `"left"`).
    #[serde(default)]
    pub buttons: BTreeSet<String>,
}

impl HeldInput {
    /// Hold a key down. Returns whether it was newly held.
    pub fn key_down(&mut self, key: &str) -> bool {
        self.keys.insert(key.to_string())
    }

    /// Release a held key. Returns whether it was held.
    pub fn key_up(&mut self, key: &str) -> bool {
        self.keys.remove(key)
    }

    /// Hold a mouse button down.
    pub fn mouse_down(&mut self, button: &str) -> bool {
        self.buttons.insert(button.to_string())
    }

    /// Release a held mouse button.
    pub fn mouse_up(&mut self, button: &str) -> bool {
        self.buttons.remove(button)
    }

    /// Whether anything is held.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.buttons.is_empty()
    }

    /// Release everything, returning what was released.
    pub fn release_all(&mut self) -> (Vec<String>, Vec<String>) {
        let keys: Vec<String> = self.keys.iter().cloned().collect();
        let buttons: Vec<String> = self.buttons.iter().cloned().collect();
        self.keys.clear();
        self.buttons.clear();
        (keys, buttons)
    }

    /// JSON view for status responses.
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "keys": self.keys.iter().collect::<Vec<_>>(),
            "buttons": self.buttons.iter().collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_and_release() {
        let mut held = HeldInput::default();
        assert!(held.key_down("shift"));
        assert!(!held.key_down("shift"));
        assert!(held.mouse_down("left"));
        assert!(!held.is_empty());
        assert!(held.key_up("shift"));
        assert!(!held.key_up("shift"));
        let (keys, buttons) = held.release_all();
        assert!(keys.is_empty());
        assert_eq!(buttons, vec!["left".to_string()]);
        assert!(held.is_empty());
    }
}
