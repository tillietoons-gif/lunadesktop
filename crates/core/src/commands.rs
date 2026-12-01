//! The 61 commands and the 75 MCP tools derived from them.
//!
//! MCP tools: 56 top-level commands (61 minus the 5 group parents:
//! `session`, `trace`, `cursor-overlay`, `sandbox`, `skills`) plus 19
//! leaves from those parents (skills 3, session 4, sandbox 8, trace 2,
//! cursor-overlay 2) = 75. Tool names are `desktop_` + the command
//! path with hyphens turned into underscores.

/// All 61 commands, grouped as in the spec.
pub const COMMANDS: &[&str] = &[
    // Observe (6)
    "snapshot",
    "find",
    "get",
    "is",
    "screenshot",
    "list-surfaces",
    // Act on a ref (16)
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
    // Keyboard & mouse (10)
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
    // Apps & windows (12)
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
    // Notifications (4)
    "list-notifications",
    "dismiss-notification",
    "dismiss-all-notifications",
    "notification-action",
    // Clipboard (3)
    "clipboard-get",
    "clipboard-set",
    "clipboard-clear",
    // Wait (1)
    "wait",
    // Sessions (3)
    "session",
    "trace",
    "cursor-overlay",
    // Sandboxes (1)
    "sandbox",
    // System (5)
    "status",
    "permissions",
    "version",
    "batch",
    "skills",
];

/// The 5 group parents that have subcommands instead of doing work.
pub const GROUP_COMMANDS: &[&str] = &["session", "trace", "cursor-overlay", "sandbox", "skills"];

/// Leaves of each group parent, for MCP tool derivation.
pub fn group_leaves(group: &str) -> &'static [&'static str] {
    match group {
        "skills" => &["get", "list", "search"],
        "session" => &["start", "list", "end", "show"],
        "sandbox" => &[
            "create", "list", "start", "stop", "exec", "destroy", "show", "status",
        ],
        "trace" => &["show", "export"],
        "cursor-overlay" => &["start", "stop"],
        _ => &[],
    }
}

/// The 4 held-input commands, refused in stateless mode (Phase 1).
pub const HELD_INPUT_COMMANDS: &[&str] = &["key-down", "key-up", "mouse-down", "mouse-up"];

/// All 75 MCP tool names, in derivation order.
pub fn mcp_tool_names() -> Vec<String> {
    let mut names = Vec::with_capacity(75);
    for command in COMMANDS {
        if GROUP_COMMANDS.contains(command) {
            for leaf in group_leaves(command) {
                names.push(format!(
                    "desktop_{}_{}",
                    command.replace('-', "_"),
                    leaf.replace('-', "_")
                ));
            }
        } else {
            names.push(format!("desktop_{}", command.replace('-', "_")));
        }
    }
    names
}

/// The 13 global flags.
pub const GLOBAL_FLAGS: &[&str] = &[
    "--trace",
    "--trace-strict",
    "--session",
    "--agent-id",
    "--headed",
    "--wait-for",
    "--wait-for-gone",
    "--wait-timeout",
    "-v/--verbose",
    "--debug",
    "--screenshot",
    "--dry-run",
    "--approval-id",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixty_one_commands() {
        assert_eq!(COMMANDS.len(), 61);
        let mut sorted = COMMANDS.to_vec();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 61, "command names must be unique");
    }

    #[test]
    fn seventy_five_mcp_tools() {
        let names = mcp_tool_names();
        assert_eq!(names.len(), 75);
        assert!(names.contains(&"desktop_snapshot".to_string()));
        assert!(names.contains(&"desktop_session_start".to_string()));
        assert!(names.contains(&"desktop_sandbox_exec".to_string()));
        assert!(names.contains(&"desktop_skills_get".to_string()));
        assert!(names.contains(&"desktop_cursor_overlay_start".to_string()));
        assert!(names.contains(&"desktop_trace_show".to_string()));
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 75, "MCP tool names must be unique");
    }
}
