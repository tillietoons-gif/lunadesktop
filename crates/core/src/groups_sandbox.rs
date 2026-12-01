//! Cross-platform sandbox group command (N1, basic tier),
//! moved out of `groups.rs` in the Phase 6 cleanup pass.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::dispatch::{Args, Context};
use crate::error::{Disposition, ErrorCode, LunaError};
use crate::state;

/// Sandbox registry file under the state root.
fn sandbox_registry_path(ctx: &Context<'_>) -> PathBuf {
    ctx.root.join("sandboxes.json")
}

fn read_sandboxes(ctx: &Context<'_>) -> Vec<Value> {
    std::fs::read_to_string(sandbox_registry_path(ctx))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_sandboxes(ctx: &Context<'_>, list: &[Value]) -> Result<(), LunaError> {
    let bytes = serde_json::to_vec_pretty(list)
        .map_err(|e| LunaError::internal(format!("cannot serialise sandboxes: {e}")))?;
    state::write_atomic(&sandbox_registry_path(ctx), &bytes)
}

/// Directory holding one sandbox's files.
fn sandbox_dir(ctx: &Context<'_>, id: &str) -> PathBuf {
    ctx.root.join("sandboxes").join(id)
}

/// Cross-platform sandbox (N1, basic tier): `install` reports
/// honest per-provider capabilities; `create` registers a sandbox
/// with a provider; `exec` runs inside the Linux namespace tier
/// (user+mount+pid+network namespaces, tmpfs over $HOME and /tmp)
/// or, for the `mock` provider, on the host shell (explicitly not
/// isolation). Windows Sandbox and the macOS VM provider report
/// their capabilities but cannot run on this host.
pub(crate) fn cmd_sandbox(ctx: &Context<'_>, args: &Args) -> Result<Value, LunaError> {
    let sub = args.positional(0).unwrap_or("list");
    match sub {
        "install" => {
            let caps: Vec<Value> = crate::sandbox::all_capabilities()
                .iter()
                .map(crate::sandbox::ProviderCapabilities::to_json)
                .collect();
            Ok(json!({
                "providers": caps,
                "default_provider": crate::sandbox::default_provider(),
                "note": "Basic tier (Phase 5). Linux: namespace tier where unprivileged user namespaces are enabled. Windows Sandbox and the macOS VM provider cannot run on this host; their capability entries say so.",
            }))
        }
        "create" => {
            let provider = args
                .flag("provider")
                .unwrap_or(crate::sandbox::default_provider())
                .to_string();
            if !crate::sandbox::known_provider(&provider) {
                return Err(LunaError::invalid_args(format!(
                    "unknown sandbox provider '{provider}' (linux-namespace, windows-sandbox, macos-vm, mock)"
                )));
            }
            let caps = crate::sandbox::capabilities_for(&provider)
                .ok_or_else(|| LunaError::invalid_args(format!("unknown provider '{provider}'")))?;
            if !caps.available {
                return Err(LunaError::platform_not_supported(format!(
                    "sandbox provider '{provider}' is not available on this host: {}",
                    caps.reason
                )));
            }
            let network = args.flag("network").unwrap_or(if caps.network_isolated {
                "isolated"
            } else {
                "shared"
            });
            if network == "isolated" && !caps.network_isolated {
                return Err(LunaError::platform_not_supported(format!(
                    "provider '{provider}' cannot isolate the network on this host"
                )));
            }
            let id = format!("sb-{}", crate::refs::new_snapshot_id());
            let dir = sandbox_dir(ctx, &id);
            state::create_dir_private(&dir)?;
            let mut list = read_sandboxes(ctx);
            list.push(json!({
                "id": id,
                "status": "created",
                "provider": provider,
                "network": network,
                "root": dir.to_string_lossy(),
                "isolation": caps.isolation,
                "network_isolated": caps.network_isolated,
                "filesystem_isolated": caps.filesystem_isolated,
            }));
            write_sandboxes(ctx, &list)?;
            Ok(json!({"id": id, "status": "created", "provider": provider, "network": network}))
        }
        "list" => {
            let list = read_sandboxes(ctx);
            let count = list.len();
            Ok(json!({
                "sandboxes": list,
                "count": count,
                "default_provider": crate::sandbox::default_provider(),
            }))
        }
        "start" | "stop" => {
            let id = args
                .positional(1)
                .ok_or_else(|| LunaError::invalid_args(format!("sandbox {sub} needs an id")))?;
            let mut list = read_sandboxes(ctx);
            let mut found = false;
            for item in &mut list {
                if item.get("id").and_then(|v| v.as_str()) == Some(id) {
                    found = true;
                    let provider = item
                        .get("provider")
                        .and_then(|v| v.as_str())
                        .unwrap_or("mock");
                    if sub == "start"
                        && let Some(caps) = crate::sandbox::capabilities_for(provider)
                        && !caps.available
                    {
                        return Err(LunaError::platform_not_supported(format!(
                            "sandbox provider '{provider}' is not available on this host: {}",
                            caps.reason
                        )));
                    }
                    item["status"] = json!(if sub == "start" { "running" } else { "stopped" });
                }
            }
            if !found {
                return Err(sandbox_not_found(id));
            }
            write_sandboxes(ctx, &list)?;
            Ok(json!({"id": id, "status": sub}))
        }
        "destroy" | "rm" => {
            let id = args
                .positional(1)
                .ok_or_else(|| LunaError::invalid_args("sandbox destroy needs an id"))?;
            let mut list = read_sandboxes(ctx);
            if !list
                .iter()
                .any(|item| item.get("id").and_then(|v| v.as_str()) == Some(id))
            {
                return Err(sandbox_not_found(id));
            }
            list.retain(|item| item.get("id").and_then(|v| v.as_str()) != Some(id));
            write_sandboxes(ctx, &list)?;
            let _ = std::fs::remove_dir_all(sandbox_dir(ctx, id));
            Ok(json!({"id": id, "status": "destroyed"}))
        }
        "reset" => {
            // One-command reset for the Linux tier (and mock):
            // wipe the sandbox directory and start over clean.
            let id = args
                .positional(1)
                .ok_or_else(|| LunaError::invalid_args("sandbox reset needs an id"))?;
            let list = read_sandboxes(ctx);
            let found = list
                .iter()
                .find(|item| item.get("id").and_then(|v| v.as_str()) == Some(id));
            let Some(entry) = found else {
                return Err(sandbox_not_found(id));
            };
            let provider = entry
                .get("provider")
                .and_then(|v| v.as_str())
                .unwrap_or("mock")
                .to_string();
            let dir = sandbox_dir(ctx, id);
            let _ = std::fs::remove_dir_all(&dir);
            state::create_dir_private(&dir)?;
            let mut list = read_sandboxes(ctx);
            for item in &mut list {
                if item.get("id").and_then(|v| v.as_str()) == Some(id) {
                    item["status"] = json!("created");
                }
            }
            write_sandboxes(ctx, &list)?;
            Ok(json!({"id": id, "status": "created", "provider": provider, "reset": true}))
        }
        "exec" => {
            let id = args
                .positional(1)
                .ok_or_else(|| LunaError::invalid_args("sandbox exec needs a sandbox id"))?;
            let list = read_sandboxes(ctx);
            let entry = list
                .iter()
                .find(|item| item.get("id").and_then(|v| v.as_str()) == Some(id));
            let Some(entry) = entry else {
                return Err(sandbox_not_found(id));
            };
            if entry.get("status").and_then(|v| v.as_str()) != Some("running") {
                return Err(LunaError::invalid_args(format!(
                    "sandbox '{id}' is not running (start it first)"
                )));
            }
            let provider = entry
                .get("provider")
                .and_then(|v| v.as_str())
                .unwrap_or("mock")
                .to_string();
            let command_text = args.positionals.get(2).cloned().unwrap_or_default();
            let dir = sandbox_dir(ctx, id);
            match provider.as_str() {
                "linux-namespace" => {
                    let (stdout, stderr, exit_code) =
                        crate::sandbox::exec_linux_namespace(&dir, &command_text)?;
                    Ok(json!({
                        "id": id,
                        "provider": provider,
                        "stdout": stdout,
                        "stderr": stderr,
                        "exit_code": exit_code,
                    }))
                }
                "windows-sandbox" => {
                    // The .wsb config is generated for use on
                    // Windows; the sandbox itself cannot run here.
                    let config = crate::sandbox::windows_sandbox_config(
                        id,
                        Some(&dir.to_string_lossy()),
                        entry.get("network").and_then(|v| v.as_str()) == Some("isolated"),
                    );
                    Err(LunaError::platform_not_supported(format!(
                        "Windows Sandbox cannot run on this host. Generated .wsb config for use on Windows:\n{config}"
                    )))
                }
                "macos-vm" => Err(LunaError::platform_not_supported(
                    "The macOS VM provider cannot run on this host (needs macOS with a VM provider installed).",
                )),
                _ => {
                    // Mock provider: raw passthrough (host shell).
                    // Explicitly not isolation.
                    let output = std::process::Command::new("sh")
                        .arg("-c")
                        .arg(&command_text)
                        .current_dir(&dir)
                        .output()
                        .map_err(|e| LunaError::internal(format!("sandbox exec failed: {e}")))?;
                    Ok(json!({
                        "id": id,
                        "provider": "mock",
                        "stdout": String::from_utf8_lossy(&output.stdout),
                        "stderr": String::from_utf8_lossy(&output.stderr),
                        "exit_code": output.status.code().unwrap_or(-1),
                        "note": "mock provider: ran on the host shell, not isolated",
                    }))
                }
            }
        }
        "show" | "status" => {
            let id = args
                .positional(1)
                .ok_or_else(|| LunaError::invalid_args(format!("sandbox {sub} needs an id")))?;
            let list = read_sandboxes(ctx);
            let found = list
                .into_iter()
                .find(|item| item.get("id").and_then(|v| v.as_str()) == Some(id));
            match found {
                Some(item) => {
                    let provider = item
                        .get("provider")
                        .and_then(|v| v.as_str())
                        .unwrap_or("mock");
                    let caps =
                        crate::sandbox::capabilities_for(provider).map(|caps| caps.to_json());
                    Ok(json!({"sandbox": item, "capabilities": caps}))
                }
                None => Err(sandbox_not_found(id)),
            }
        }
        other => Err(LunaError::invalid_args(format!(
            "unknown sandbox subcommand '{other}' (install, create, list, start, stop, exec, destroy, rm, reset, show, status)"
        ))),
    }
}

/// `SANDBOX_NOT_FOUND` for a missing sandbox id.
fn sandbox_not_found(id: &str) -> LunaError {
    LunaError::new(
        ErrorCode::SandboxNotFound,
        format!("no sandbox '{id}'"),
        Disposition::not_delivered_unsafe(),
    )
}
