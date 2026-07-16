use crate::core::SessionManager;
use crate::core::ssh::SshConnectionHandles;
use crate::error::{AppError, AppResult};
use russh::ChannelMsg;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct RemoteCommandOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_status: Option<u32>,
}

/// Byte-safe variant of `RemoteCommandOutput` for binary file transfers.
///
/// The standard `RemoteCommandOutput` uses `String::from_utf8_lossy` which
/// corrupts non-UTF-8 data (images, tarballs, executables). This variant
/// preserves the raw bytes for download operations.
#[derive(Debug, Clone)]
pub struct RemoteCommandOutputBytes {
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub exit_status: Option<u32>,
}

pub async fn exec_ssh_session_command(
    manager: &Arc<SessionManager>,
    session_id: &str,
    command: &[u8],
    timeout: Duration,
) -> AppResult<RemoteCommandOutput> {
    // Use an independent SSH connection if possible, so that opening an exec
    // channel doesn't kill the shell session on non-compliant servers like
    // CLOUDBILITY-4.14 that close the TCP connection on second channel open.
    //
    // The handle creation (which may perform a full SSH connect+auth) is
    // bounded by the same timeout as the command itself, so that a stalled
    // connection or host-key/auth prompt doesn't hang callers indefinitely.
    let ssh_handle = tokio::time::timeout(
        timeout,
        get_or_create_independent_handle(manager, session_id),
    )
    .await
    .map_err(|_| AppError::Channel("SSH connection for remote exec timed out".to_string()))??;
    exec_ssh_command(&ssh_handle, command, None, timeout).await
}

pub async fn exec_ssh_session_command_with_stdin(
    manager: &Arc<SessionManager>,
    session_id: &str,
    command: &[u8],
    stdin: &[u8],
    timeout: Duration,
) -> AppResult<RemoteCommandOutput> {
    let ssh_handle = tokio::time::timeout(
        timeout,
        get_or_create_independent_handle(manager, session_id),
    )
    .await
    .map_err(|_| AppError::Channel("SSH connection for remote exec timed out".to_string()))??;
    exec_ssh_command(&ssh_handle, command, Some(stdin), timeout).await
}

/// Byte-safe exec: returns raw `Vec<u8>` stdout instead of lossy `String`.
/// Use this for downloading binary files from containers.
pub async fn exec_ssh_session_command_bytes(
    manager: &Arc<SessionManager>,
    session_id: &str,
    command: &[u8],
    timeout: Duration,
) -> AppResult<RemoteCommandOutputBytes> {
    let ssh_handle = tokio::time::timeout(
        timeout,
        get_or_create_independent_handle(manager, session_id),
    )
    .await
    .map_err(|_| AppError::Channel("SSH connection for remote exec timed out".to_string()))??;
    exec_ssh_command_bytes(&ssh_handle, command, None, timeout).await
}

/// Byte-safe exec with stdin: returns raw `Vec<u8>` stdout.
/// Use this for downloading binary files from containers that require sudo.
pub async fn exec_ssh_session_command_with_stdin_bytes(
    manager: &Arc<SessionManager>,
    session_id: &str,
    command: &[u8],
    stdin: &[u8],
    timeout: Duration,
) -> AppResult<RemoteCommandOutputBytes> {
    let ssh_handle = tokio::time::timeout(
        timeout,
        get_or_create_independent_handle(manager, session_id),
    )
    .await
    .map_err(|_| AppError::Channel("SSH connection for remote exec timed out".to_string()))??;
    exec_ssh_command_bytes(&ssh_handle, command, Some(stdin), timeout).await
}

/// Returns an independent SSH handle for the session, creating and caching
/// one if needed.  The cached handle is stored in `SessionHandle::aux_exec_handle`
/// so that repeated Docker/Process/GPU/stats calls reuse the same connection.
///
/// Uses the live session config (not the saved connection) to ensure the
/// auxiliary connection targets the same host/user as the terminal.
///
/// If the independent connection cannot be established, returns an error
/// rather than falling back to the shared handle — opening exec channels on
/// the shared transport can kill the terminal session on servers that don't
/// support multiple channels.
async fn get_or_create_independent_handle(
    manager: &Arc<SessionManager>,
    session_id: &str,
) -> AppResult<Arc<SshConnectionHandles>> {
    // Check the cache first — avoid holding the session lock during connect.
    let (ssh_config, app, cached_handle) = {
        let sessions = manager.sessions.lock().await;
        let session = sessions.get(session_id).ok_or_else(|| {
            AppError::SessionNotFound(format!("Session '{session_id}' not found"))
        })?;

        let ssh_config = session
            .ssh_config
            .as_ref()
            .and_then(|cfg| cfg.downcast_ref::<crate::core::ssh::SshConfig>())
            .cloned();

        let app = manager.app();
        let cached = session.aux_exec_handle.lock().await.clone();

        (ssh_config, app, cached)
    };

    // Return cached handle if still alive.
    if let Some(handle) = cached_handle {
        if !handle.target_handle().lock().await.is_closed() {
            return Ok(handle);
        }
        tracing::info!(session_id, "Cached aux exec handle is closed, reconnecting");
    }

    let (config, app) = (
        ssh_config.ok_or_else(|| {
            AppError::Config("No SSH config available for independent connection".to_string())
        })?,
        app.ok_or_else(|| AppError::Config("No app handle available".to_string()))?,
    );

    // Check if the server is known to not support exec channels.
    // Non-compliant servers (e.g. CLOUDBILITY-4.14) kill the SSH transport
    // when an exec channel is opened, even on a separate connection.
    // Skip the connection attempt entirely to avoid wasting time and
    // generating error spam.
    if let Some(false) = crate::core::ssh::get_cached_exec_support(&config.host, config.port).await
    {
        tracing::info!(
            session_id,
            host = %config.host,
            port = config.port,
            "remote_exec: server is cached as non-exec-compatible, skipping auxiliary connection"
        );
        return Err(AppError::Channel(format!(
            "This server does not support remote command execution (exec channels are blocked)."
        )));
    }

    // Log the config state for debugging auxiliary connection issues.
    let has_password = matches!(
        &config.auth,
        crate::core::ssh::SshAuth::Password { password: Some(_) }
    );
    tracing::info!(
        session_id,
        host = %config.host,
        port = config.port,
        auth_has_password = has_password,
        "remote_exec: creating independent SSH connection"
    );

    match crate::core::ssh::create_ssh_handle_from_config(&app, &config).await {
        Ok(handle) => {
            tracing::info!(
                session_id,
                "Created independent SSH connection for remote exec"
            );
            // Cache the handle for reuse.
            let sessions = manager.sessions.lock().await;
            if let Some(session) = sessions.get(session_id) {
                *session.aux_exec_handle.lock().await = Some(handle.clone());
            }
            Ok(handle)
        }
        Err(error) => {
            tracing::warn!(
                session_id,
                %error,
                "Failed to create independent SSH connection for remote exec"
            );
            Err(AppError::Channel(format!(
                "Could not establish an independent SSH connection for remote exec: {error}"
            )))
        }
    }
}

async fn exec_ssh_command(
    ssh_handle: &Arc<SshConnectionHandles>,
    command: &[u8],
    stdin: Option<&[u8]>,
    timeout: Duration,
) -> AppResult<RemoteCommandOutput> {
    let handle_mtx = ssh_handle.target_handle();

    tokio::time::timeout(timeout, async {
        let mut channel = {
            let handle = handle_mtx.lock().await;
            handle
                .channel_open_session()
                .await
                .map_err(|e| AppError::Channel(format!("Failed to open channel: {e}")))?
        };

        channel
            .exec(true, command)
            .await
            .map_err(|e| AppError::Channel(format!("Failed to execute command: {e}")))?;

        if let Some(stdin) = stdin {
            channel
                .data(stdin)
                .await
                .map_err(|e| AppError::Channel(format!("Failed to send command stdin: {e}")))?;
            channel
                .eof()
                .await
                .map_err(|e| AppError::Channel(format!("Failed to close command stdin: {e}")))?;
        }

        let mut stdout = String::new();
        let mut stderr = String::new();
        let mut exit_status = None;

        loop {
            match channel.wait().await {
                Some(ChannelMsg::Data { ref data }) => {
                    stdout.push_str(&String::from_utf8_lossy(data));
                }
                Some(ChannelMsg::ExtendedData { ref data, .. }) => {
                    stderr.push_str(&String::from_utf8_lossy(data));
                }
                Some(ChannelMsg::ExitStatus {
                    exit_status: status,
                }) => {
                    exit_status = Some(status);
                }
                Some(ChannelMsg::Eof) => {
                    if exit_status.is_none() {
                        if let Some(ChannelMsg::ExitStatus {
                            exit_status: status,
                        }) = channel.wait().await
                        {
                            exit_status = Some(status);
                        }
                    }
                    break;
                }
                None => break,
                _ => {}
            }
        }

        Ok::<RemoteCommandOutput, AppError>(RemoteCommandOutput {
            stdout,
            stderr,
            exit_status,
        })
    })
    .await
    .map_err(|_| AppError::Channel("Remote command timed out".to_string()))?
}

/// Byte-safe variant of `exec_ssh_command` — collects stdout as `Vec<u8>`.
async fn exec_ssh_command_bytes(
    ssh_handle: &Arc<SshConnectionHandles>,
    command: &[u8],
    stdin: Option<&[u8]>,
    timeout: Duration,
) -> AppResult<RemoteCommandOutputBytes> {
    let handle_mtx = ssh_handle.target_handle();

    tokio::time::timeout(timeout, async {
        let mut channel = {
            let handle = handle_mtx.lock().await;
            handle
                .channel_open_session()
                .await
                .map_err(|e| AppError::Channel(format!("Failed to open channel: {e}")))?
        };

        channel
            .exec(true, command)
            .await
            .map_err(|e| AppError::Channel(format!("Failed to execute command: {e}")))?;

        if let Some(stdin) = stdin {
            channel
                .data(stdin)
                .await
                .map_err(|e| AppError::Channel(format!("Failed to send command stdin: {e}")))?;
            channel
                .eof()
                .await
                .map_err(|e| AppError::Channel(format!("Failed to close command stdin: {e}")))?;
        }

        let mut stdout: Vec<u8> = Vec::new();
        let mut stderr = String::new();
        let mut exit_status = None;

        loop {
            match channel.wait().await {
                Some(ChannelMsg::Data { ref data }) => {
                    stdout.extend_from_slice(data);
                }
                Some(ChannelMsg::ExtendedData { ref data, .. }) => {
                    stderr.push_str(&String::from_utf8_lossy(data));
                }
                Some(ChannelMsg::ExitStatus {
                    exit_status: status,
                }) => {
                    exit_status = Some(status);
                }
                Some(ChannelMsg::Eof) => {
                    if exit_status.is_none() {
                        if let Some(ChannelMsg::ExitStatus {
                            exit_status: status,
                        }) = channel.wait().await
                        {
                            exit_status = Some(status);
                        }
                    }
                    break;
                }
                None => break,
                _ => {}
            }
        }

        Ok::<RemoteCommandOutputBytes, AppError>(RemoteCommandOutputBytes {
            stdout,
            stderr,
            exit_status,
        })
    })
    .await
    .map_err(|_| AppError::Channel("Remote command timed out".to_string()))?
}

pub fn ensure_success(
    output: RemoteCommandOutput,
    context: &str,
) -> AppResult<RemoteCommandOutput> {
    if matches!(output.exit_status, Some(0) | None) {
        return Ok(output);
    }

    let stderr = output.stderr.trim();
    let stdout = output.stdout.trim();
    let detail = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        "remote command failed"
    };

    Err(AppError::Channel(format!("{context}: {detail}")))
}

pub fn sh_quote(value: &str) -> String {
    if value.is_empty() {
        return "''".to_string();
    }
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}
