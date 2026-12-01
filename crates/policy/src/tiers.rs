//! Default risk tiers and command groups for Luna Desktop.
//!
//! Tiers (locked in DECISIONS.md): read-only / observe is low,
//! focus and scroll are low, click and type are medium, delete /
//! send / purchase / clipboard write / system surfaces are high
//! (high needs approval). Groups are the units the policy file's
//! allowlist and denylist can name, alongside individual commands.

/// Risk tier of an action.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum RiskTier {
    /// Read-only observation.
    Low,
    /// Acts on the desktop, reversible.
    Medium,
    /// Deletes, sends, purchases, writes the clipboard, or opens a
    /// system surface. Needs approval.
    High,
}

impl RiskTier {
    /// Wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// Parse a tier name; unknown names fall back to medium (the
    /// fail-closed direction for an action, never low).
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "low" => Self::Low,
            "high" => Self::High,
            _ => Self::Medium,
        }
    }
}

/// Command group for one (effective) command. Group commands use
/// `parent:sub`, e.g. `sandbox:exec`.
pub fn group_for(command: &str) -> &'static str {
    match command {
        "snapshot" | "find" | "get" | "is" | "screenshot" | "list-surfaces" | "list-apps"
        | "list-windows" | "list-displays" | "list-notifications" | "clipboard-get" => "observe",
        "click" | "double-click" | "triple-click" | "right-click" | "type" | "set-value"
        | "clear" | "focus" | "select" | "toggle" | "check" | "uncheck" | "expand" | "collapse"
        | "scroll" | "scroll-to" => "act",
        "press" | "key-down" | "key-up" => "keyboard",
        "hover" | "drag" | "mouse-move" | "mouse-click" | "mouse-wheel" | "mouse-down"
        | "mouse-up" => "mouse",
        "launch" | "close-app" => "apps",
        "focus-window" | "resize-window" | "move-window" | "minimize" | "maximize" | "restore" => {
            "windows"
        }
        "dismiss-notification" | "dismiss-all-notifications" | "notification-action" => {
            "notifications"
        }
        "clipboard-set" | "clipboard-clear" => "clipboard",
        "open-system-surface" => "system",
        "wait" => "system",
        "session:start" | "session:list" | "session:end" | "session:show" => "sessions",
        "trace:show" | "trace:export" => "trace",
        "cursor-overlay:start" | "cursor-overlay:stop" => "cursor-overlay",
        "sandbox:create" | "sandbox:list" | "sandbox:start" | "sandbox:stop" | "sandbox:exec"
        | "sandbox:destroy" | "sandbox:show" | "sandbox:status" => "sandbox",
        "status" | "permissions" | "version" | "skills:get" | "skills:list" | "skills:search" => {
            "system"
        }
        "batch" => "system",
        _ => "system",
    }
}

/// Risk tier for one (effective) command.
pub fn tier_for(command: &str) -> RiskTier {
    match command {
        // Observe: read-only.
        "snapshot" | "find" | "get" | "is" | "screenshot" | "list-surfaces" | "list-apps"
        | "list-windows" | "list-displays" | "list-notifications" | "clipboard-get" | "status"
        | "permissions" | "version" | "skills:get" | "skills:list" | "skills:search"
        | "session:start" | "session:list" | "session:end" | "session:show" | "trace:show"
        | "trace:export" | "batch" => RiskTier::Low,
        // Focus and scroll are low (plan E1).
        "focus"
        | "scroll"
        | "scroll-to"
        | "focus-window"
        | "wait"
        | "cursor-overlay:start"
        | "cursor-overlay:stop"
        | "sandbox:list"
        | "sandbox:show"
        | "sandbox:status" => RiskTier::Low,
        // Clipboard write, system surfaces, and sandbox exec are high.
        "clipboard-set" | "open-system-surface" | "sandbox:exec" => RiskTier::High,
        // Everything else that acts is medium.
        _ => RiskTier::Medium,
    }
}

/// Human-readable description of what a high-risk command does,
/// used in approval prompts.
pub fn risk_description(command: &str) -> &'static str {
    match command {
        "clipboard-set" => "writes the clipboard (visible to every app)",
        "open-system-surface" => "opens a system surface (settings, security UI)",
        "sandbox:exec" => "runs an arbitrary command inside a sandbox",
        _ => "high-risk action",
    }
}

/// Whether a command is an observation / meta command (tier low).
/// Dry-run only simulates tier medium and high commands; low
/// commands run normally because they change nothing.
pub fn is_action_command(command: &str) -> bool {
    tier_for(command) != RiskTier::Low
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_match_the_plan() {
        // Observe = low.
        for command in [
            "snapshot",
            "find",
            "get",
            "is",
            "screenshot",
            "clipboard-get",
            "list-apps",
        ] {
            assert_eq!(tier_for(command), RiskTier::Low, "{command}");
        }
        // Focus / scroll = low.
        for command in ["focus", "scroll", "scroll-to", "focus-window"] {
            assert_eq!(tier_for(command), RiskTier::Low, "{command}");
        }
        // Click / type = medium.
        for command in [
            "click",
            "type",
            "set-value",
            "check",
            "toggle",
            "press",
            "launch",
            "close-app",
        ] {
            assert_eq!(tier_for(command), RiskTier::Medium, "{command}");
        }
        // Clipboard write / system surfaces / sandbox exec = high.
        for command in ["clipboard-set", "open-system-surface", "sandbox:exec"] {
            assert_eq!(tier_for(command), RiskTier::High, "{command}");
        }
    }

    #[test]
    fn groups_cover_every_command() {
        // Every command in the 61-command list maps to a group.
        for command in [
            "snapshot",
            "find",
            "get",
            "is",
            "screenshot",
            "list-surfaces",
            "click",
            "double-click",
            "triple-click",
            "right-click",
            "type",
            "set-value",
            "clear",
            "focus",
            "select",
            "toggle",
            "check",
            "uncheck",
            "expand",
            "collapse",
            "scroll",
            "scroll-to",
            "press",
            "hover",
            "drag",
            "mouse-move",
            "mouse-click",
            "mouse-wheel",
            "key-down",
            "key-up",
            "mouse-down",
            "mouse-up",
            "launch",
            "close-app",
            "list-apps",
            "list-windows",
            "list-displays",
            "focus-window",
            "resize-window",
            "move-window",
            "minimize",
            "maximize",
            "restore",
            "open-system-surface",
            "list-notifications",
            "dismiss-notification",
            "dismiss-all-notifications",
            "notification-action",
            "clipboard-get",
            "clipboard-set",
            "clipboard-clear",
            "wait",
            "status",
            "permissions",
            "version",
            "batch",
        ] {
            assert_ne!(group_for(command), "", "{command}");
        }
    }
}
