use crate::core::SessionManager;
use crate::core::monitoring::zellij::{
    ZELLIJ_OVERVIEW_SCRIPT, ZellijOverview, parse_zellij_overview_output,
};
use crate::core::remote_exec::{
    RemoteCommandOutput, ensure_success, exec_ssh_session_command, sh_quote,
};
use crate::error::AppResult;
use std::sync::Arc;
use std::time::Duration;

const ZELLIJ_TIMEOUT: Duration = Duration::from_secs(15);

#[tauri::command]
pub async fn get_remote_zellij_overview(
    state: tauri::State<'_, Arc<SessionManager>>,
    session_id: String,
) -> AppResult<ZellijOverview> {
    let output = exec_ssh_session_command(
        state.inner(),
        &session_id,
        ZELLIJ_OVERVIEW_SCRIPT.as_bytes(),
        ZELLIJ_TIMEOUT,
    )
    .await?;

    Ok(parse_zellij_overview_output(&output.stdout))
}

#[tauri::command]
pub async fn zellij_kill_session(
    state: tauri::State<'_, Arc<SessionManager>>,
    session_id: String,
    session_name: String,
) -> AppResult<RemoteCommandOutput> {
    let command = format!("zellij kill-session {}", sh_quote(&session_name));
    run_zellij_action(
        state.inner(),
        &session_id,
        &command,
        "Zellij kill-session failed",
    )
    .await
}

#[tauri::command]
pub async fn zellij_delete_session(
    state: tauri::State<'_, Arc<SessionManager>>,
    session_id: String,
    session_name: String,
) -> AppResult<RemoteCommandOutput> {
    let command = format!("zellij delete-session {}", sh_quote(&session_name));
    run_zellij_action(
        state.inner(),
        &session_id,
        &command,
        "Zellij delete-session failed",
    )
    .await
}

async fn run_zellij_action(
    manager: &Arc<SessionManager>,
    session_id: &str,
    command: &str,
    context: &str,
) -> AppResult<RemoteCommandOutput> {
    let output =
        exec_ssh_session_command(manager, session_id, command.as_bytes(), ZELLIJ_TIMEOUT).await?;
    ensure_success(output, context)
}
