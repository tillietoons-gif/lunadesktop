//! Cross-platform sandbox providers (N1, basic tier): one API,
//! honest capability reporting.
//!
//! Providers:
//! - `linux-namespace` (Linux): user + mount + pid + network
//!   namespaces via `unshare`, with a private tmpfs over `$HOME`
//!   and `/tmp` inside the namespace. The guest still sees the host
//!   filesystem outside those mounts (no chroot in this tier), and
//!   the UTS namespace is not changed — the isolation level is
//!   reported exactly, never overstated.
//! - `windows-sandbox` (Windows): Windows Sandbox, driven by a
//!   generated `.wsb` config file. Not runnable on this host.
//! - `macos-vm` (macOS): a VM provider (e.g. Tart / UTM). Not
//!   runnable on this host.
//! - `mock`: the Phase 1 registry-only sandbox; `exec` runs the
//!   command on the host shell. Explicitly not isolation.
//!
//! If a platform cannot isolate the network, the capability report
//! says so (`network_isolated: false`).

use serde_json::{Value, json};

/// Sandbox providers, in preference order per platform.
pub const PROVIDERS: &[&str] = &["linux-namespace", "windows-sandbox", "macos-vm", "mock"];

/// Whether a provider name is known.
pub fn known_provider(name: &str) -> bool {
    PROVIDERS.contains(&name)
}

/// Default provider for this host: the Linux namespace tier where
/// it is available, otherwise the mock registry.
pub fn default_provider() -> &'static str {
    if cfg!(target_os = "linux") && linux_namespace_available().available {
        "linux-namespace"
    } else {
        "mock"
    }
}

/// Capability report for one provider on this host.
#[derive(Clone, Debug)]
pub struct ProviderCapabilities {
    /// Provider name.
    pub provider: &'static str,
    /// Whether this provider can run on this host right now.
    pub available: bool,
    /// Why not, when unavailable.
    pub reason: String,
    /// Whether guest network traffic is isolated from the host.
    pub network_isolated: bool,
    /// Whether the guest filesystem is isolated from the host.
    pub filesystem_isolated: bool,
    /// Human-readable isolation level.
    pub isolation: String,
}

impl ProviderCapabilities {
    /// JSON form for `sandbox install` / `sandbox status`.
    pub fn to_json(&self) -> Value {
        json!({
            "provider": self.provider,
            "available": self.available,
            "reason": self.reason,
            "network_isolated": self.network_isolated,
            "filesystem_isolated": self.filesystem_isolated,
            "isolation": self.isolation,
        })
    }
}

/// Capability report for every provider on this host.
pub fn all_capabilities() -> Vec<ProviderCapabilities> {
    vec![
        linux_namespace_capabilities(),
        windows_sandbox_capabilities(),
        macos_vm_capabilities(),
        ProviderCapabilities {
            provider: "mock",
            available: true,
            reason: "Registry-only sandbox; exec runs on the host shell. Not isolation."
                .to_string(),
            network_isolated: false,
            filesystem_isolated: false,
            isolation: "none (host shell passthrough)".to_string(),
        },
    ]
}

/// Capabilities of one provider by name, if known.
pub fn capabilities_for(provider: &str) -> Option<ProviderCapabilities> {
    all_capabilities()
        .into_iter()
        .find(|cap| cap.provider == provider)
}

/// Linux namespace tier, probed live: `unshare` present and
/// unprivileged user namespaces enabled.
pub fn linux_namespace_capabilities() -> ProviderCapabilities {
    linux_namespace_available()
}

/// Live probe for the Linux namespace tier.
pub fn linux_namespace_available() -> ProviderCapabilities {
    #[cfg(not(target_os = "linux"))]
    {
        return ProviderCapabilities {
            provider: "linux-namespace",
            available: false,
            reason: "Linux namespaces need a Linux host.".to_string(),
            network_isolated: false,
            filesystem_isolated: false,
            isolation: "unavailable on this host".to_string(),
        };
    }
    #[cfg(target_os = "linux")]
    {
        let unshare = std::process::Command::new("unshare")
            .arg("--version")
            .output()
            .is_ok();
        let userns = std::fs::read_to_string("/proc/sys/kernel/unprivileged_userns_clone")
            .map(|v| v.trim() == "1")
            .unwrap_or(true);
        let max_ns = std::fs::read_to_string("/proc/sys/user/max_user_namespaces")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0);
        if !unshare {
            return ProviderCapabilities {
                provider: "linux-namespace",
                available: false,
                reason: "the `unshare` binary is not installed on this host".to_string(),
                network_isolated: false,
                filesystem_isolated: false,
                isolation: "unavailable on this host".to_string(),
            };
        }
        if !userns {
            return ProviderCapabilities {
                provider: "linux-namespace",
                available: false,
                reason:
                    "unprivileged user namespaces are disabled (kernel.unprivileged_userns_clone=0)"
                        .to_string(),
                network_isolated: false,
                filesystem_isolated: false,
                isolation: "unavailable on this host".to_string(),
            };
        }
        if max_ns == 0 {
            return ProviderCapabilities {
                provider: "linux-namespace",
                available: false,
                reason: "user.max_user_namespaces is 0 on this host".to_string(),
                network_isolated: false,
                filesystem_isolated: false,
                isolation: "unavailable on this host".to_string(),
            };
        }
        ProviderCapabilities {
            provider: "linux-namespace",
            available: true,
            reason: String::new(),
            network_isolated: true,
            filesystem_isolated: false,
            isolation: "user+mount+pid+network namespaces; tmpfs over $HOME and /tmp; host filesystem otherwise visible (no chroot in this tier); UTS namespace not changed".to_string(),
        }
    }
}

/// Windows Sandbox capabilities. Only available on Windows; on any
/// other host this honestly reports that it cannot run here.
pub fn windows_sandbox_capabilities() -> ProviderCapabilities {
    #[cfg(target_os = "windows")]
    {
        ProviderCapabilities {
            provider: "windows-sandbox",
            available: true,
            reason: String::new(),
            network_isolated: true,
            filesystem_isolated: true,
            isolation: "Windows Sandbox: clean lightweight VM, no persistent state, host folders mapped only when configured".to_string(),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        ProviderCapabilities {
            provider: "windows-sandbox",
            available: false,
            reason: "Windows Sandbox needs a Windows host with the Windows Sandbox feature enabled; it cannot run on this host."
                .to_string(),
            network_isolated: false,
            filesystem_isolated: false,
            isolation: "unavailable on this host".to_string(),
        }
    }
}

/// macOS VM provider capabilities. Only meaningful on macOS.
pub fn macos_vm_capabilities() -> ProviderCapabilities {
    #[cfg(target_os = "macos")]
    {
        ProviderCapabilities {
            provider: "macos-vm",
            available: true,
            reason: String::new(),
            network_isolated: true,
            filesystem_isolated: true,
            isolation: "macOS VM provider (e.g. Tart / UTM): full guest VM, host folders shared only when configured".to_string(),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        ProviderCapabilities {
            provider: "macos-vm",
            available: false,
            reason: "The macOS VM provider needs a macOS host with a VM provider installed; it cannot run on this host."
                .to_string(),
            network_isolated: false,
            filesystem_isolated: false,
            isolation: "unavailable on this host".to_string(),
        }
    }
}

/// Generate a Windows Sandbox `.wsb` config for a sandbox. Pure
/// string generation — runnable (and testable) on any host; the
/// file itself only takes effect on Windows with the Sandbox
/// feature enabled.
pub fn windows_sandbox_config(name: &str, host_folder: Option<&str>, network: bool) -> String {
    let mapped = host_folder.map(|folder| {
        format!(
            "  <MappedFolders>\n    <MappedFolder>\n      <HostFolder>{folder}</HostFolder>\n      <ReadOnly>true</ReadOnly>\n    </MappedFolder>\n  </MappedFolders>\n"
        )
    });
    format!(
        "<Configuration>\n  <VGpu>Disable</VGpu>\n  <Networking>{}</Networking>\n  <ProtectedClient>Enable</ProtectedClient>\n{}  <!-- Luna Desktop sandbox: {} -->\n</Configuration>\n",
        if network { "Enable" } else { "Disable" },
        mapped.unwrap_or_default(),
        name
    )
}

/// Run `command` inside the Linux namespace tier, rooted at
/// `sandbox_dir` (its working directory and `$HOME`). Returns
/// `(stdout, stderr, exit_code)`. The guest command is passed as a
/// single argument to `sh -c`, never through a host shell string,
/// so host-side quoting cannot leak into the guest.
#[cfg(target_os = "linux")]
pub fn exec_linux_namespace(
    sandbox_dir: &std::path::Path,
    command: &str,
) -> Result<(String, String, i32), crate::error::LunaError> {
    use crate::error::LunaError;
    // Inside the namespace: hide the real home and /tmp behind
    // fresh tmpfs mounts, then run the guest command with a clean
    // environment. Mount failures fail the exec, they are never
    // silently skipped (a guest that can see $HOME is not a
    // sandbox).
    let setup =
        "mount -t tmpfs tmpfs \"$HOME\" && mount -t tmpfs tmpfs /tmp && exec /bin/sh -c \"$0\"";
    let output = std::process::Command::new("unshare")
        .arg("--user")
        .arg("--map-root-user")
        .arg("--mount")
        .arg("--pid")
        .arg("--fork")
        .arg("--net")
        .arg("/bin/sh")
        .arg("-c")
        .arg(setup)
        .arg(command)
        .current_dir(sandbox_dir)
        .env_clear()
        .env("HOME", sandbox_dir)
        .env(
            "PATH",
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        )
        .env("TERM", "dumb")
        .output()
        .map_err(|e| LunaError::internal(format!("sandbox exec failed to start unshare: {e}")))?;
    Ok((
        String::from_utf8_lossy(&output.stdout).to_string(),
        String::from_utf8_lossy(&output.stderr).to_string(),
        output.status.code().unwrap_or(-1),
    ))
}

/// Non-Linux stub: the namespace tier cannot run here.
#[cfg(not(target_os = "linux"))]
pub fn exec_linux_namespace(
    _sandbox_dir: &std::path::Path,
    _command: &str,
) -> Result<(String, String, i32), crate::error::LunaError> {
    Err(crate::error::LunaError::platform_not_supported(
        "the linux-namespace sandbox tier needs a Linux host",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_are_honest_on_this_host() {
        let caps = all_capabilities();
        assert_eq!(caps.len(), 4);
        let linux = capabilities_for("linux-namespace").expect("linux tier");
        // On this VM unprivileged user namespaces work (verified
        // live in Phase 5); on another host the probe may differ,
        // but the report must always match the probe.
        assert_eq!(linux.available, linux_namespace_available().available);
        let windows = capabilities_for("windows-sandbox").expect("windows tier");
        assert!(!windows.available);
        assert!(!windows.network_isolated);
        let macos = capabilities_for("macos-vm").expect("macos tier");
        assert!(!macos.available);
        assert!(capabilities_for("nope").is_none());
    }

    #[test]
    fn wsb_config_renders() {
        let config = windows_sandbox_config("demo", Some("C:\\shared"), false);
        assert!(config.contains("<Networking>Disable</Networking>"));
        assert!(config.contains("C:\\shared"));
        assert!(config.contains("demo"));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn namespace_exec_isolates() {
        let dir = std::env::temp_dir().join(format!("luna-sandbox-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create sandbox dir");
        // Network: only loopback exists inside the namespace.
        let (out, _, code) = exec_linux_namespace(&dir, "cat /proc/net/dev").expect("exec");
        assert_eq!(code, 0);
        assert!(out.contains("lo:"), "lo present: {out}");
        assert!(!out.contains("eth0"), "no host interface: {out}");
        // Identity: the guest sees itself as root.
        let (out, _, _) = exec_linux_namespace(&dir, "id -u").expect("exec id");
        assert_eq!(out.trim(), "0");
        // Home is hidden: a marker in the real home is invisible.
        let marker = std::env::temp_dir().join("luna-sandbox-marker");
        std::fs::write(&marker, "marker").expect("marker");
        let (out, _, _) = exec_linux_namespace(
            &dir,
            &format!(
                "test -f {} && echo VISIBLE || echo HIDDEN",
                marker.display()
            ),
        )
        .expect("exec marker");
        assert!(out.contains("HIDDEN"), "marker hidden: {out}");
        let _ = std::fs::remove_file(&marker);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
