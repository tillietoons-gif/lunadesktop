//! Parity matrix data (Phase 2, E2): every command group crossed
//! with macOS / Windows / Linux, with a status and a reason.
//!
//! Statuses: `supported`, `headed-only`, `not-supported`,
//! `untested-here`. A macOS/Windows cell that says `supported` still
//! carries `untested-here` until a live rig runs it — the matrix is
//! generated from this table and `docs/PARITY.md` must match it (see
//! `tests/parity.rs`). Linux cells distinguish the mock adapter
//! (tested here) from the real adapter (denied on this headless VM:
//! no D-Bus session bus).

/// One cell of the parity matrix.
#[derive(Clone, Copy, Debug)]
pub struct ParityCell {
    /// Status string, e.g. `supported — untested-here`.
    pub status: &'static str,
    /// Why this status holds.
    pub reason: &'static str,
}

/// One row: a command group across the three platforms.
#[derive(Clone, Copy, Debug)]
pub struct ParityRow {
    /// Command group name, as in the spec.
    pub group: &'static str,
    /// macOS cell.
    pub macos: ParityCell,
    /// Windows cell.
    pub windows: ParityCell,
    /// Linux cell.
    pub linux: ParityCell,
}

const UNTESTED: &str =
    "No macOS live rig exists in this environment; implemented from the spec, never run live here.";
const UNTESTED_WIN: &str = "No Windows live rig exists in this environment; implemented from the spec, never run live here.";
const MOCK_LINUX: &str = "Mock adapter verified here; real adapter fails closed on this headless VM (no D-Bus session bus).";

/// The full parity table: 12 command groups x 3 platforms.
pub fn parity_rows() -> Vec<ParityRow> {
    vec![
        ParityRow {
            group: "Observe (snapshot, find, get, is, screenshot, list-surfaces)",
            macos: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED,
            },
            windows: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED_WIN,
            },
            linux: ParityCell {
                status: "supported (mock); denied on headless VM",
                reason: MOCK_LINUX,
            },
        },
        ParityRow {
            group: "Act on a ref (click, type, set-value, check, toggle, focus, ...)",
            macos: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED,
            },
            windows: ParityCell {
                status: "supported — untested-here",
                reason: "Retained element tokens implemented and unit-tested; UIA dispatch requires a Windows host and is not live-verified here.",
            },
            linux: ParityCell {
                status: "supported (mock); denied on headless VM",
                reason: MOCK_LINUX,
            },
        },
        ParityRow {
            group: "Keyboard & mouse (press, hover, drag, mouse-move, mouse-click, mouse-wheel)",
            macos: ParityCell {
                status: "headed-only — untested-here",
                reason: UNTESTED,
            },
            windows: ParityCell {
                status: "headed-only — untested-here",
                reason: UNTESTED_WIN,
            },
            linux: ParityCell {
                status: "headed-only; mock supports press/mouse-click",
                reason: "Physical input needs --headed; mock adapter verified here, real input needs a headed session.",
            },
        },
        ParityRow {
            group: "Held input (key-down, key-up, mouse-down, mouse-up)",
            macos: ParityCell {
                status: "supported via daemon — untested-here",
                reason: UNTESTED,
            },
            windows: ParityCell {
                status: "supported via daemon — untested-here",
                reason: UNTESTED_WIN,
            },
            linux: ParityCell {
                status: "supported via daemon (mock verified)",
                reason: "Daemon holds keys/buttons; verified end to end against the mock adapter. Real-device held input needs a headed session.",
            },
        },
        ParityRow {
            group: "Apps & windows (launch, list-apps, list-windows, focus, resize, ...)",
            macos: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED,
            },
            windows: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED_WIN,
            },
            linux: ParityCell {
                status: "supported (mock); denied on headless VM",
                reason: MOCK_LINUX,
            },
        },
        ParityRow {
            group: "Notifications (list, dismiss, action)",
            macos: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED,
            },
            windows: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED_WIN,
            },
            linux: ParityCell {
                status: "supported (mock); denied on headless VM",
                reason: MOCK_LINUX,
            },
        },
        ParityRow {
            group: "Clipboard (get, set, clear)",
            macos: ParityCell {
                status: "headed-only for write — untested-here",
                reason: UNTESTED,
            },
            windows: ParityCell {
                status: "headed-only for write — untested-here",
                reason: UNTESTED_WIN,
            },
            linux: ParityCell {
                status: "supported (mock); write needs --headed",
                reason: MOCK_LINUX,
            },
        },
        ParityRow {
            group: "Wait (wait-for, wait-for-gone)",
            macos: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED,
            },
            windows: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED_WIN,
            },
            linux: ParityCell {
                status: "supported (mock polling); D-Bus signals untested",
                reason: "Mock polling verified here; the D-Bus signal subscription path needs a desktop session.",
            },
        },
        ParityRow {
            group: "Sessions (session start/list/end/show, daemon activation)",
            macos: ParityCell {
                status: "supported — untested-here",
                reason: "Session files are platform-neutral, but the daemon socket transport is a Unix-socket stub on non-Linux hosts; not run here.",
            },
            windows: ParityCell {
                status: "supported — untested-here",
                reason: "Session files are platform-neutral, but the daemon socket transport is a named-pipe stub on Windows; not run here.",
            },
            linux: ParityCell {
                status: "supported (daemon verified)",
                reason: "Session start activates the session for daemon callers; crash resume verified in daemon unit tests.",
            },
        },
        ParityRow {
            group: "Trace & cursor overlay",
            macos: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED,
            },
            windows: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED_WIN,
            },
            linux: ParityCell {
                status: "supported (trace); Wayland overlay not live-tested",
                reason: "Trace JSONL verified here; Wayland cursor overlay path is implemented and gated on Wayland detection, but no Wayland session exists on this VM.",
            },
        },
        ParityRow {
            group: "Sandboxes (create, list, start, stop, exec, destroy, show, status)",
            macos: ParityCell {
                status: "not-supported",
                reason: "macOS VM provider is capability reporting only (Phase 5); never run here.",
            },
            windows: ParityCell {
                status: "not-supported",
                reason: "Windows Sandbox provider is a .wsb config generator plus capability reporting (Phase 5); never run here.",
            },
            linux: ParityCell {
                status: "supported (namespace tier); mock verified",
                reason: "Linux namespace tier runs unshare with a fresh tmpfs over $HOME and /tmp (Phase 5, verified here); the host filesystem outside those mounts is still visible — no chroot in this tier.",
            },
        },
        ParityRow {
            group: "System (status, permissions, version, batch, skills)",
            macos: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED,
            },
            windows: ParityCell {
                status: "supported — untested-here",
                reason: UNTESTED_WIN,
            },
            linux: ParityCell {
                status: "supported",
                reason: "status/permissions report the headless VM honestly (accessibility denied, no D-Bus bus); batch and skills verified here.",
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_covers_twelve_groups() {
        let rows = parity_rows();
        assert_eq!(rows.len(), 12);
        for row in &rows {
            assert!(
                row.macos.status.contains("supported")
                    || row.macos.status.contains("not-supported")
                    || row.macos.status.contains("headed-only")
            );
            assert!(
                row.windows.status.contains("supported")
                    || row.windows.status.contains("not-supported")
                    || row.windows.status.contains("headed-only")
            );
            assert!(!row.linux.reason.is_empty());
        }
    }

    #[test]
    fn macos_windows_cells_are_honestly_untested_or_not_supported() {
        for row in parity_rows() {
            for cell in [row.macos, row.windows] {
                assert!(
                    cell.status.contains("untested-here") || cell.status == "not-supported",
                    "group {} cell {} must be marked untested-here or not-supported",
                    row.group,
                    cell.status
                );
            }
        }
    }
}
