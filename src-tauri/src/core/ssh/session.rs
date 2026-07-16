use super::auth::{authenticate_handle, load_saved_ssh_config};
use super::client::{
    SshConfig, SshConnectionHandles, SshHandle, SshHandler, SshRawHandle, SshStartupCommand,
    build_client_config, connect_via_stream, connect_with_proxy,
};
use super::io::{detect_shell_type, open_shell_channel, ssh_io_loop};
use super::osc::ShellKind;
use crate::config::AiExecutionProfile;
use crate::core::{
    SessionCommand, SessionHandle, SessionInfo, SessionManager, SessionType, SharedCwd,
};
use crate::error::{AppError, AppResult};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tauri::{AppHandle, Manager};
use tokio::sync::{RwLock, mpsc, oneshot};
use tokio::time::Duration;

async fn create_authenticated_connection(
    app: &AppHandle,
    config: &SshConfig,
) -> AppResult<(
    SshHandle,
    Option<mpsc::UnboundedReceiver<super::x11_forwarding::X11ChannelOpen>>,
    Arc<std::sync::Mutex<Option<String>>>,
)> {
    let (x11_tx, x11_rx) = if config.x11_forwarding {
        let (tx, rx) = mpsc::unbounded_channel();
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };

    let (target_handle, jumps, server_version) =
        connect_authenticated_chain(app, config, x11_tx).await?;
    Ok((
        Arc::new(SshConnectionHandles::new(target_handle, jumps)),
        x11_rx,
        server_version,
    ))
}

async fn connect_authenticated_chain(
    app: &AppHandle,
    config: &SshConfig,
    x11_tx: Option<mpsc::UnboundedSender<super::x11_forwarding::X11ChannelOpen>>,
) -> AppResult<(
    SshRawHandle,
    Vec<SshRawHandle>,
    Arc<std::sync::Mutex<Option<String>>>,
)> {
    connect_authenticated_chain_boxed(app, config, x11_tx).await
}

fn connect_authenticated_chain_boxed<'a>(
    app: &'a AppHandle,
    config: &'a SshConfig,
    x11_tx: Option<mpsc::UnboundedSender<super::x11_forwarding::X11ChannelOpen>>,
) -> Pin<
    Box<
        dyn Future<
                Output = AppResult<(
                    SshRawHandle,
                    Vec<SshRawHandle>,
                    Arc<std::sync::Mutex<Option<String>>>,
                )>,
            > + Send
            + 'a,
    >,
> {
    Box::pin(async move {
        if let Some(jump_config) = config.proxy_jump.as_deref() {
            tracing::info!(
                jump_host = %jump_config.host,
                jump_port = jump_config.port,
                target_host = %config.host,
                target_port = config.port,
                "Creating SSH connection via ProxyJump"
            );

            let (jump_handle, mut jumps, _) =
                connect_authenticated_chain(app, jump_config, None).await?;
            let channel = {
                let jump = jump_handle.lock().await;
                jump.channel_open_direct_tcpip(&config.host, config.port.into(), "127.0.0.1", 0)
                    .await
                    .map_err(|error| {
                        AppError::Channel(format!("Failed to open ProxyJump channel: {}", error))
                    })?
            };
            tracing::info!(
                jump_host = %jump_config.host,
                jump_port = jump_config.port,
                target_host = %config.host,
                target_port = config.port,
                "ProxyJump direct-tcpip channel opened"
            );

            let mut target_handler = SshHandler::new(
                app.clone(),
                config.host.clone(),
                config.port,
                config.owner_window_label.clone(),
            );
            if let Some(tx) = x11_tx {
                target_handler = target_handler.with_x11_sender(tx);
            }
            let server_version = target_handler.server_version.clone();
            let ssh_client_config = Arc::new(build_client_config(app, config)?);
            let mut target_handle =
                connect_via_stream(channel.into_stream(), ssh_client_config, target_handler)
                    .await?;
            authenticate_handle(
                &mut target_handle,
                config,
                app,
                "Authentication failed: invalid credentials",
                "Authentication failed: key rejected",
            )
            .await?;
            tracing::info!(
                host = %config.host,
                port = config.port,
                "SSH host authenticated via ProxyJump"
            );

            jumps.push(jump_handle);
            let target_handle: SshRawHandle = Arc::new(tokio::sync::Mutex::new(target_handle));
            return Ok((target_handle, jumps, server_version));
        }

        let mut handler = SshHandler::new(
            app.clone(),
            config.host.clone(),
            config.port,
            config.owner_window_label.clone(),
        );
        if let Some(tx) = x11_tx {
            handler = handler.with_x11_sender(tx);
        }
        let server_version = handler.server_version.clone();
        let ssh_client_config = Arc::new(build_client_config(app, config)?);
        let mut handle = connect_with_proxy(config, ssh_client_config, handler).await?;
        authenticate_handle(
            &mut handle,
            config,
            app,
            "Authentication failed: invalid credentials",
            "Authentication failed: key rejected",
        )
        .await?;
        tracing::info!(
            host = %config.host,
            port = config.port,
            "SSH host authenticated"
        );

        let handle: SshRawHandle = Arc::new(tokio::sync::Mutex::new(handle));
        Ok((handle, Vec::new(), server_version))
    })
}

fn set_owner_window_label(config: &mut SshConfig, owner_window_label: Option<String>) {
    config.owner_window_label = owner_window_label.clone();
    if let Some(proxy_jump) = config.proxy_jump.as_mut() {
        set_owner_window_label(proxy_jump, owner_window_label);
    }
}

/// Creates an authenticated SSH handle for a saved connection without opening a PTY/shell.
/// Used by tunnels and SFTP/remote-exec to establish their own independent SSH connections.
///
/// **Note:** This reloads the saved connection by ID.  If the user edits the saved
/// connection while a session is open, this will use the *edited* config, not the
/// live session config.  See [`create_ssh_handle_from_config`] for the safer alternative.
pub async fn create_ssh_handle(app: &AppHandle, connection_id: &str) -> AppResult<SshHandle> {
    let ssh_config = load_saved_ssh_config(app, connection_id)?;
    let (handle, _x11_rx, _server_version) =
        create_authenticated_connection(app, &ssh_config).await?;

    tracing::info!(
        host = %ssh_config.host,
        port = ssh_config.port,
        "Tunnel SSH handle created"
    );

    Ok(handle)
}

/// Creates an authenticated SSH handle from a live `SshConfig`, without reloading
/// from saved connections.  This is the preferred function for SFTP/remote-exec
/// auxiliary connections, because it uses the session's *current* config rather
/// than a potentially-stale saved connection.
pub async fn create_ssh_handle_from_config(
    app: &AppHandle,
    config: &SshConfig,
) -> AppResult<SshHandle> {
    let (handle, _x11_rx, _server_version) = create_authenticated_connection(app, config).await?;

    tracing::info!(
        host = %config.host,
        port = config.port,
        "Independent SSH handle created from live config"
    );

    Ok(handle)
}

/// Connects via SSH, opens a PTY shell, and spawns the I/O loop.
pub async fn create_ssh_session(
    app: AppHandle,
    manager: Arc<SessionManager>,
    config: SshConfig,
    connection_id: Option<String>,
    owner_window_label: Option<String>,
    cancel_rx: Option<oneshot::Receiver<()>>,
    startup_command: Option<SshStartupCommand>,
) -> AppResult<String> {
    if let Some(mut cancel_rx) = cancel_rx {
        return tokio::select! {
            result = create_ssh_session_inner(app, manager, config, connection_id, owner_window_label, startup_command) => result,
            _ = &mut cancel_rx => Err(AppError::Cancelled("Session creation cancelled".to_string())),
        };
    }

    create_ssh_session_inner(
        app,
        manager,
        config,
        connection_id,
        owner_window_label,
        startup_command,
    )
    .await
}

/// Process-level cache recording whether a given `host:port` supports opening
/// a second SSH channel (exec) alongside the shell channel.
///
/// Non-compliant servers like CLOUDBILITY-4.14 close the TCP connection
/// without sending `CHANNEL_OPEN_FAILURE`, violating RFC 4254 §5.1.
/// Once we discover a server is non-compliant, we skip the exec probe on
/// subsequent connections to avoid the double-connect penalty.
static EXEC_SUPPORT_CACHE: std::sync::LazyLock<RwLock<HashMap<String, bool>>> =
    std::sync::LazyLock::new(|| RwLock::new(HashMap::new()));

/// Builds the cache key for a given host and port.
fn exec_cache_key(host: &str, port: u16) -> String {
    format!("{host}:{port}")
}

/// Reads the cached exec-support state for `host:port`.
///
/// Returns `Some(true)` if the server is known to support exec channels,
/// `Some(false)` if it is known to NOT support them, or `None` if unknown.
pub async fn get_cached_exec_support(host: &str, port: u16) -> Option<bool> {
    EXEC_SUPPORT_CACHE
        .read()
        .await
        .get(&exec_cache_key(host, port))
        .copied()
}

/// Records the exec-support state for `host:port` in the cache.
async fn set_cached_exec_support(host: &str, port: u16, supported: bool) {
    EXEC_SUPPORT_CACHE
        .write()
        .await
        .insert(exec_cache_key(host, port), supported);
}

/// Timeout for the exec channel probe.  3 seconds is enough for most servers
/// to respond to `channel_open_session`, while not delaying session creation
/// excessively for non-compliant servers that will need a reconnect.
const EXEC_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Probes whether the SSH transport supports opening a second channel (exec)
/// alongside the shell channel.
///
/// This function opens a channel on the given handle and immediately closes
/// it.  If the server kills the transport (e.g. CLOUDBILITY-4.14), the
/// handle will be dead after this call — callers must be prepared to create
/// a new connection.
///
/// Returns `Ok(Some(shell_kind))` if the probe succeeded and detected a shell.
/// Returns `Ok(None)` if the probe succeeded but no shell was detected.
/// Returns `Err(())` if the probe failed (transport dead or timeout).
async fn probe_exec_channel(
    handle: &mut russh::client::Handle<SshHandler>,
) -> Result<Option<ShellKind>, ()> {
    tracing::info!("Probing exec channel support — opening a temporary channel");
    let result = tokio::time::timeout(EXEC_PROBE_TIMEOUT, detect_shell_type(handle)).await;
    match result {
        Ok(Some(kind)) => {
            tracing::info!(shell = ?kind, "Exec probe succeeded — server supports multiple channels");
            Ok(Some(kind))
        }
        Ok(None) => {
            tracing::info!("Exec probe completed but no shell type detected");
            Ok(None)
        }
        Err(_) => {
            tracing::warn!("Exec probe timed out — server may not support multiple channels");
            Err(())
        }
    }
}

async fn create_ssh_session_inner(
    app: AppHandle,
    manager: Arc<SessionManager>,
    mut config: SshConfig,
    connection_id: Option<String>,
    owner_window_label: Option<String>,
    startup_command: Option<SshStartupCommand>,
) -> AppResult<String> {
    set_owner_window_label(&mut config, owner_window_label.clone());
    tracing::info!(
        host = %config.host,
        port = config.port,
        user = %config.username,
        "Creating SSH session"
    );

    let session_id = uuid::Uuid::new_v4().to_string();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<SessionCommand>();

    let x11_config = if config.x11_forwarding {
        Some(super::x11_forwarding::prepare_x11_forwarding(&config.x11_display).await)
    } else {
        None
    };

    // ──────────────────────────────────────────────────────────────────
    // Probe-then-Reconnect strategy for exec channel support.
    //
    // Some non-compliant SSH servers (e.g. CLOUDBILITY-4.14) close the TCP
    // connection without sending SSH_MSG_CHANNEL_OPEN_FAILURE when a second
    // channel is opened, violating RFC 4254 §5.1.  This kills the entire
    // transport including the shell channel.
    //
    // Instead of a whitelist based on server version strings, we probe the
    // server's behaviour at runtime:
    //
    //  1. Connect + authenticate.
    //  2. If shell integration is disabled (Off), skip the probe entirely.
    //  3. If the server is cached as "unsupported", skip the probe.
    //  4. Otherwise, try opening an exec channel with a 3s timeout.
    //     - Success → detect shell type → reuse this connection for shell.
    //     - Failure → the transport is dead.  Reconnect and open shell only.
    //  5. Cache the result so subsequent connections skip the probe.
    //
    // This gives compliant servers (OpenSSH, Dropbear, etc.) zero overhead
    // while non-compliant servers only pay a one-time reconnect penalty.
    // ──────────────────────────────────────────────────────────────────

    let needs_probe = config.sftp.cwd_follow_mode != crate::config::SftpCwdFollowMode::Off;

    // Check cache first — if we already know this server doesn't support
    // exec channels, skip the probe and go straight to shell-only mode.
    let cached = if needs_probe {
        get_cached_exec_support(&config.host, config.port).await
    } else {
        None
    };

    let (ssh_connection, x11_rx, detected_shell) = if !needs_probe || cached == Some(false) {
        // No probe needed — open shell channel directly.
        if needs_probe {
            tracing::info!(
                host = %config.host,
                port = config.port,
                "Skipping exec probe — server is cached as non-compliant"
            );
        }
        let (conn, x11_rx, _sv) = create_authenticated_connection(&app, &config).await?;
        (conn, x11_rx, None)
    } else {
        // Connect and probe.
        let (conn, x11_rx, _sv) = create_authenticated_connection(&app, &config).await?;
        let handle_mtx = conn.target_handle();
        let mut probe_handle = handle_mtx.lock().await;

        let probe_result = probe_exec_channel(&mut probe_handle).await;
        drop(probe_handle);

        match probe_result {
            Ok(Some(shell_kind)) => {
                // Exec channel works AND we got data back — transport is
                // confirmed alive.  Reuse this connection for the shell.
                set_cached_exec_support(&config.host, config.port, true).await;
                tracing::info!(
                    host = %config.host,
                    port = config.port,
                    "Exec probe succeeded — will use this connection for shell with OSC 7"
                );
                (conn, x11_rx, Some(shell_kind))
            }
            Ok(None) => {
                // Exec channel returned no output.  This is ambiguous:
                //  - JumpServer/koko: exec works but shell is custom → transport alive
                //  - CLOUDBILITY: exec channel kills transport → transport dead
                //
                // Previously we tried to continue with this connection and let
                // the shell-channel open below discover whether the transport
                // was dead.  But that creates a race condition: on
                // CLOUDBILITY-4.14 the shell channel sometimes opens
                // successfully before the fatally-damaged transport fully
                // disconnects, producing a session that is created and then
                // immediately dies.
                //
                // Fix: treat Ok(None) the same as probe failure — reconnect
                // immediately.  This costs JumpServer one extra connection, but
                // since the exec probe returned no output anyway (no shell
                // detection), there is no benefit to keeping the probed
                // connection.  The trade-off is stability over a one-time
                // reconnection penalty.
                set_cached_exec_support(&config.host, config.port, false).await;
                tracing::info!(
                    host = %config.host,
                    port = config.port,
                    "Exec probe returned no output — reconnecting to avoid race condition"
                );
                drop(conn);
                drop(x11_rx);
                // Write the runtime-resolved password into config.auth before
                // reconnecting, so the user is not prompted again.
                if let Ok(slot) = config.runtime_password.lock() {
                    if let Some(ref pw) = *slot {
                        config.auth = super::SshAuth::Password {
                            password: Some(pw.clone()),
                        };
                        tracing::info!(host = %config.host, "Pre-filled config.auth from runtime_password before reconnect (exec probe no output)");
                    }
                }
                let (new_conn, new_x11_rx, _sv) =
                    create_authenticated_connection(&app, &config).await?;
                (new_conn, new_x11_rx, None)
            }
            Err(()) => {
                // Probe timed out — transport may be dead or just slow.
                // Reconnect and open shell without detection.
                set_cached_exec_support(&config.host, config.port, false).await;
                tracing::info!(
                    host = %config.host,
                    port = config.port,
                    "Exec probe timed out — reconnecting for shell-only session"
                );
                drop(conn);
                drop(x11_rx);
                // Write the runtime-resolved password into config.auth before
                // reconnecting, so the user is not prompted again.
                if let Ok(slot) = config.runtime_password.lock() {
                    if let Some(ref pw) = *slot {
                        config.auth = super::SshAuth::Password {
                            password: Some(pw.clone()),
                        };
                        tracing::info!(host = %config.host, "Pre-filled config.auth from runtime_password before reconnect (probe timeout)");
                    }
                }
                let (new_conn, new_x11_rx, _sv) =
                    create_authenticated_connection(&app, &config).await?;
                (new_conn, new_x11_rx, None)
            }
        }
    };

    // Try opening the shell channel.  If the transport died during the probe
    // (ambiguous Ok(None) case for CLOUDBILITY), this will fail.  We catch
    // that, cache the server as non-compliant, reconnect, and retry.
    let handle_mtx = ssh_connection.target_handle();
    let mut handle = handle_mtx.lock().await;

    let (channel, injection_script, ready_marker, detected_shell, initial_notice) =
        match open_shell_channel(
            &mut handle,
            &session_id,
            x11_config.as_ref().map(|cfg| cfg.fake_cookie_hex.as_str()),
            config.sftp.cwd_follow_mode.clone(),
            detected_shell,
        )
        .await
        {
            Ok(result) => result,
            Err(error) => {
                // Only attempt reconnect if we probed and the result was
                // ambiguous (Ok(None)).  In all other cases this is a real
                // error.
                if cached.is_some() || !needs_probe {
                    return Err(error);
                }

                tracing::info!(
                    host = %config.host,
                    port = config.port,
                    error = %error,
                    "Shell channel failed after probe — transport died, reconnecting without exec"
                );
                set_cached_exec_support(&config.host, config.port, false).await;
                drop(handle);
                drop(ssh_connection);

                // Write the runtime-resolved password into config.auth before
                // reconnecting, so the user is not prompted again.
                if let Ok(slot) = config.runtime_password.lock() {
                    if let Some(ref pw) = *slot {
                        config.auth = super::SshAuth::Password {
                            password: Some(pw.clone()),
                        };
                        tracing::info!(host = %config.host, "Pre-filled config.auth from runtime_password before reconnect (shell channel failed)");
                    }
                }

                // Reconnect and open shell without detection.
                let (new_conn, _new_x11_rx, _sv) =
                    create_authenticated_connection(&app, &config).await?;
                let new_handle_mtx = new_conn.target_handle();
                let mut new_handle = new_handle_mtx.lock().await;
                let result = open_shell_channel(
                    &mut new_handle,
                    &session_id,
                    x11_config.as_ref().map(|cfg| cfg.fake_cookie_hex.as_str()),
                    config.sftp.cwd_follow_mode.clone(),
                    None,
                )
                .await?;

                // Update ssh_connection for the rest of the function.
                // We can't reassign the moved variable, so we return early
                // with the session fully assembled.
                drop(new_handle);
                let (channel, injection_script, ready_marker, detected_shell, initial_notice) =
                    result;
                let injection_active = injection_script.is_some();

                // Write the runtime-resolved password back into config.auth
                // (same as the normal path above).
                if let Ok(slot) = config.runtime_password.lock() {
                    if let Some(ref pw) = *slot {
                        config.auth = super::SshAuth::Password {
                            password: Some(pw.clone()),
                        };
                    }
                }

                let session_info = SessionInfo {
                    id: session_id.clone(),
                    name: config.name.clone(),
                    session_type: SessionType::SSH,
                    connected: true,
                    owner_window_label,
                    ai_execution_profile: AiExecutionProfile::Posix,
                    injection_active,
                    remote_file_browser_enabled: config.sftp.enabled,
                };

                let cwd: SharedCwd = Arc::new(tokio::sync::Mutex::new(None));
                let ssh_config_arc: Arc<dyn std::any::Any + Send + Sync> = Arc::new(config.clone());
                let ssh_handle_arc: Arc<dyn std::any::Any + Send + Sync> = new_conn.clone();
                let output_control_tx = cmd_tx.clone();

                let session_handle = SessionHandle {
                    info: session_info,
                    cmd_tx,
                    ssh_config: Some(ssh_config_arc),
                    ssh_handle: Some(ssh_handle_arc),
                    cwd: cwd.clone(),
                    remote_fs: None,
                    aux_exec_handle: Default::default(),
                };
                manager.add_session(session_handle).await;

                if let Some(ref conn_id) = connection_id {
                    if let Some(tunnel_mgr) = app.try_state::<Arc<super::TunnelManager>>() {
                        let tunnel_manager = tunnel_mgr.inner().clone();
                        let connection_id = conn_id.clone();
                        let app_handle = app.clone();
                        tokio::spawn(async move {
                            tunnel_manager
                                .auto_open_for_connection(&app_handle, &connection_id)
                                .await;
                        });
                    }
                }

                let io_session_id = session_id.clone();
                let io_manager = manager.clone();
                let io_handle = new_conn.clone();
                let io_connection_id = connection_id.clone();
                let post_login = config.post_login.clone();
                let startup_command = startup_command.clone();
                let backspace_mode = config.backspace_mode.clone();
                tokio::spawn(async move {
                    ssh_io_loop(
                        app,
                        io_session_id,
                        io_manager,
                        channel,
                        io_handle,
                        cmd_rx,
                        output_control_tx,
                        cwd,
                        io_connection_id,
                        injection_script,
                        ready_marker,
                        detected_shell,
                        post_login,
                        startup_command,
                        backspace_mode,
                        initial_notice,
                    )
                    .await;
                });

                tracing::info!(session_id = %session_id, "SSH session created (after reconnect)");
                return Ok(session_id);
            }
        };
    drop(handle);
    let injection_active = injection_script.is_some();

    // Write the runtime-resolved password back into config.auth so that
    // auxiliary connections (remote_exec, SFTP) can re-authenticate.
    // This is essential for temporary SSH sessions (user@host quick-connect)
    // where the password was entered at runtime.
    {
        let rp = config.runtime_password.lock().ok().and_then(|s| s.clone());
        if let Some(ref pw) = rp {
            config.auth = super::SshAuth::Password {
                password: Some(pw.clone()),
            };
        }
    }

    if let (Some(rx), Some(x11_config)) = (x11_rx, x11_config) {
        super::x11_forwarding::spawn_x11_forwarder(app.clone(), session_id.clone(), rx, x11_config);
    }

    let session_info = SessionInfo {
        id: session_id.clone(),
        name: config.name.clone(),
        session_type: SessionType::SSH,
        connected: true,
        owner_window_label,
        ai_execution_profile: AiExecutionProfile::Posix,
        injection_active,
        remote_file_browser_enabled: config.sftp.enabled,
    };

    let cwd: SharedCwd = Arc::new(tokio::sync::Mutex::new(None));
    let ssh_config_arc: Arc<dyn std::any::Any + Send + Sync> = Arc::new(config.clone());
    let ssh_handle_arc: Arc<dyn std::any::Any + Send + Sync> = ssh_connection.clone();
    let output_control_tx = cmd_tx.clone();

    let session_handle = SessionHandle {
        info: session_info,
        cmd_tx,
        ssh_config: Some(ssh_config_arc),
        ssh_handle: Some(ssh_handle_arc),
        cwd: cwd.clone(),
        remote_fs: None,
        aux_exec_handle: Default::default(),
    };
    manager.add_session(session_handle).await;

    if let Some(ref conn_id) = connection_id {
        if let Some(tunnel_mgr) = app.try_state::<Arc<super::TunnelManager>>() {
            let tunnel_manager = tunnel_mgr.inner().clone();
            let connection_id = conn_id.clone();
            let app_handle = app.clone();
            tokio::spawn(async move {
                tunnel_manager
                    .auto_open_for_connection(&app_handle, &connection_id)
                    .await;
            });
        }
    }

    let io_session_id = session_id.clone();
    let io_manager = manager.clone();
    let io_handle = ssh_connection.clone();
    let io_connection_id = connection_id.clone();
    let post_login = config.post_login.clone();
    let startup_command = startup_command.clone();
    let backspace_mode = config.backspace_mode.clone();
    tokio::spawn(async move {
        ssh_io_loop(
            app,
            io_session_id,
            io_manager,
            channel,
            io_handle,
            cmd_rx,
            output_control_tx,
            cwd,
            io_connection_id,
            injection_script,
            ready_marker,
            detected_shell,
            post_login,
            startup_command,
            backspace_mode,
            initial_notice,
        )
        .await;
    });

    tracing::info!(session_id = %session_id, "SSH session created");
    Ok(session_id)
}

/// Opens a new PTY shell channel on an existing authenticated SSH connection.
pub async fn create_multiplexed_ssh_session(
    app: AppHandle,
    manager: Arc<SessionManager>,
    source_session_id: &str,
    startup_command: Option<SshStartupCommand>,
) -> AppResult<String> {
    let (config, ssh_connection, owner_window_label) = {
        let sessions = manager.sessions.lock().await;
        let source = sessions.get(source_session_id).ok_or_else(|| {
            AppError::SessionNotFound(format!("Session '{}' not found", source_session_id))
        })?;

        if source.info.session_type != SessionType::SSH {
            return Err(AppError::Config(
                "Source session is not an SSH session".to_string(),
            ));
        }

        let config = source
            .ssh_config
            .as_ref()
            .and_then(|cfg| cfg.downcast_ref::<SshConfig>())
            .cloned()
            .ok_or_else(|| AppError::Config("Failed to get SSH config".to_string()))?;

        let ssh_connection = source
            .ssh_handle
            .as_ref()
            .ok_or_else(|| AppError::Config("Source session has no SSH handle".to_string()))?
            .clone()
            .downcast::<SshConnectionHandles>()
            .map_err(|_| AppError::Config("Failed to get SSH handle".to_string()))?;

        (
            config,
            ssh_connection,
            source.info.owner_window_label.clone(),
        )
    };

    tracing::info!(
        source_session_id,
        host = %config.host,
        port = config.port,
        user = %config.username,
        "Creating multiplexed SSH session"
    );

    let session_id = uuid::Uuid::new_v4().to_string();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<SessionCommand>();

    if config.x11_forwarding {
        let connection_id = config.connection_id.clone().ok_or_else(|| {
            AppError::Config("X11 forwarding requires a saved SSH connection".to_string())
        })?;
        return create_ssh_session(
            app,
            manager,
            config,
            Some(connection_id),
            owner_window_label,
            None,
            startup_command,
        )
        .await;
    }

    let handle_mtx = ssh_connection.target_handle();
    let mut handle = handle_mtx.lock().await;
    // Multiplexed sessions reuse an existing connection, so we can safely
    // probe exec channels — the server already supports multiple channels
    // (otherwise the first session would have failed).
    let detected_shell = if config.sftp.cwd_follow_mode != crate::config::SftpCwdFollowMode::Off {
        detect_shell_type(&mut handle).await
    } else {
        None
    };
    let (channel, injection_script, ready_marker, detected_shell, initial_notice) =
        open_shell_channel(
            &mut handle,
            &session_id,
            None,
            config.sftp.cwd_follow_mode.clone(),
            detected_shell,
        )
        .await?;
    drop(handle);
    let injection_active = injection_script.is_some();

    let session_info = SessionInfo {
        id: session_id.clone(),
        name: config.name.clone(),
        session_type: SessionType::SSH,
        connected: true,
        owner_window_label,
        ai_execution_profile: AiExecutionProfile::Posix,
        injection_active,
        remote_file_browser_enabled: config.sftp.enabled,
    };

    let cwd: SharedCwd = Arc::new(tokio::sync::Mutex::new(None));
    let ssh_config_arc: Arc<dyn std::any::Any + Send + Sync> = Arc::new(config.clone());
    let ssh_handle_arc: Arc<dyn std::any::Any + Send + Sync> = ssh_connection.clone();
    let output_control_tx = cmd_tx.clone();

    let session_handle = SessionHandle {
        info: session_info,
        cmd_tx,
        ssh_config: Some(ssh_config_arc),
        ssh_handle: Some(ssh_handle_arc),
        cwd: cwd.clone(),
        remote_fs: None,
        aux_exec_handle: Default::default(),
    };
    manager.add_session(session_handle).await;

    let io_session_id = session_id.clone();
    let io_manager = manager.clone();
    let io_handle = ssh_connection.clone();
    let io_connection_id = config.connection_id.clone();
    let post_login = config.post_login.clone();
    let startup_command = startup_command.clone();
    let backspace_mode = config.backspace_mode.clone();
    tokio::spawn(async move {
        ssh_io_loop(
            app,
            io_session_id,
            io_manager,
            channel,
            io_handle,
            cmd_rx,
            output_control_tx,
            cwd,
            io_connection_id,
            injection_script,
            ready_marker,
            detected_shell,
            post_login,
            startup_command,
            backspace_mode,
            initial_notice,
        )
        .await;
    });

    tracing::info!(
        session_id = %session_id,
        source_session_id,
        "Multiplexed SSH session created"
    );
    Ok(session_id)
}
