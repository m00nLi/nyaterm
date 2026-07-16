use crate::cmd::docker::{DockerSudoManager, make_container_fs};
use crate::core::SessionManager;
use crate::core::sftp::duplicate::DuplicateChoice;
use crate::core::sftp::traits::RemoteFs;
use crate::core::sftp::{self, TransferDuplicateManager};
use crate::error::{AppError, AppResult};
use std::sync::Arc;

// ── Container-aware routing ───────────────────────────────────────────────────
//
// When `container_id` is `Some`, create a `DockerContainerFs` backend that
// operates inside the named container via `docker exec`.  When `None`, fall
// back to the normal `AutoRemoteFs` (SFTP/SCP) path.

#[tauri::command]
pub async fn get_home_dir(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    container_id: Option<String>,
) -> AppResult<String> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        let result = fs.home_dir().await?;
        if result.is_empty() {
            Ok("/".to_string())
        } else {
            Ok(result)
        }
    } else {
        sftp::get_home_dir(state.inner().clone(), &session_id).await
    }
}

#[tauri::command]
pub async fn list_remote_dir(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    path: String,
    container_id: Option<String>,
) -> AppResult<Vec<sftp::FileEntry>> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.list_dir(&path).await
    } else {
        sftp::list_remote_dir(state.inner().clone(), &session_id, &path).await
    }
}

#[tauri::command]
pub async fn delete_remote_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    path: String,
    container_id: Option<String>,
) -> AppResult<()> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.remove_file(&path).await
    } else {
        sftp::delete_remote_file(state.inner().clone(), &session_id, &path).await
    }
}

#[tauri::command]
pub async fn rename_remote_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    old_path: String,
    new_path: String,
    container_id: Option<String>,
) -> AppResult<()> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.rename(&old_path, &new_path).await
    } else {
        sftp::rename_remote_file(state.inner().clone(), &session_id, &old_path, &new_path).await
    }
}

#[tauri::command]
pub fn sanitize_download_file_name(name: String) -> String {
    sftp::sanitize_download_file_name(&name)
}

#[tauri::command]
pub async fn download_remote_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    remote_path: String,
    local_path: String,
    transfer_id: Option<String>,
    container_id: Option<String>,
) -> AppResult<()> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        let transfer_settings = crate::config::load_app_settings(&app)
            .map(|s| s.transfer)
            .unwrap_or_default();
        fs.download_file(
            &app,
            &session_id,
            &remote_path,
            &local_path,
            &transfer_settings,
            transfer_id,
        )
        .await
    } else {
        sftp::download_remote_file(
            app,
            state.inner().clone(),
            &session_id,
            &remote_path,
            &local_path,
            transfer_id,
        )
        .await
    }
}

#[tauri::command]
pub async fn upload_local_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    local_path: String,
    remote_path: String,
    transfer_id: Option<String>,
    duplicate_strategy_override: Option<String>,
    container_id: Option<String>,
) -> AppResult<()> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        let transfer_settings = crate::config::load_app_settings(&app)
            .map(|s| s.transfer)
            .unwrap_or_default();
        fs.upload_file(
            &app,
            &session_id,
            &local_path,
            &remote_path,
            &transfer_settings,
            transfer_id,
        )
        .await
    } else {
        sftp::upload_local_file(
            app,
            state.inner().clone(),
            &session_id,
            &local_path,
            &remote_path,
            transfer_id,
            duplicate_strategy_override,
        )
        .await
    }
}

#[tauri::command]
pub async fn get_file_properties(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    path: String,
    container_id: Option<String>,
) -> AppResult<sftp::FileProperties> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.stat(&path).await
    } else {
        sftp::get_file_properties(state.inner().clone(), &session_id, &path).await
    }
}

#[tauri::command]
pub async fn read_remote_file_text(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    path: String,
    max_bytes: u64,
    container_id: Option<String>,
) -> AppResult<sftp::RemoteTextFile> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.read_file_text(&path, max_bytes).await
    } else {
        sftp::read_remote_file_text(state.inner().clone(), &session_id, &path, max_bytes).await
    }
}

#[tauri::command]
pub async fn write_remote_file_text(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    path: String,
    content: String,
    expected_mtime: Option<u64>,
    expected_size: Option<u64>,
    force: Option<bool>,
    container_id: Option<String>,
) -> AppResult<sftp::WriteRemoteTextResult> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.write_file_text(
            &path,
            &content,
            expected_mtime,
            expected_size,
            force.unwrap_or(false),
        )
        .await
    } else {
        sftp::write_remote_file_text(
            state.inner().clone(),
            &session_id,
            &path,
            &content,
            expected_mtime,
            expected_size,
            force.unwrap_or(false),
        )
        .await
    }
}

#[tauri::command]
pub async fn create_remote_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    path: String,
    mode: Option<String>,
    container_id: Option<String>,
) -> AppResult<()> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.create_file(&path, mode).await
    } else {
        sftp::create_remote_file(state.inner().clone(), &session_id, &path, mode).await
    }
}

#[tauri::command]
pub async fn create_remote_dir(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    path: String,
    mode: Option<String>,
    container_id: Option<String>,
) -> AppResult<()> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.mkdir(&path, mode).await
    } else {
        sftp::create_remote_dir(state.inner().clone(), &session_id, &path, mode).await
    }
}

#[tauri::command]
pub async fn create_remote_symlink(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    link_path: String,
    target_path: String,
    container_id: Option<String>,
) -> AppResult<()> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.create_symlink(&link_path, &target_path).await
    } else {
        sftp::create_remote_symlink(state.inner().clone(), &session_id, &link_path, &target_path)
            .await
    }
}

#[tauri::command]
pub async fn chmod_remote_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    path: String,
    mode: String,
    container_id: Option<String>,
) -> AppResult<()> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.chmod(&path, &mode).await
    } else {
        sftp::chmod_remote_file(state.inner().clone(), &session_id, &path, &mode).await
    }
}

#[tauri::command]
pub async fn update_remote_file_attributes(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    path: String,
    update: sftp::RemoteFileAttributeUpdate,
    container_id: Option<String>,
) -> AppResult<()> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.update_attrs(&path, &update).await
    } else {
        sftp::update_remote_file_attributes(state.inner().clone(), &session_id, &path, update).await
    }
}

#[tauri::command]
pub async fn download_remote_directory(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    remote_path: String,
    local_path: String,
    transfer_id: Option<String>,
    container_id: Option<String>,
) -> AppResult<()> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        fs.download_directory(&app, &session_id, &remote_path, &local_path, transfer_id)
            .await
    } else {
        sftp::download_remote_directory(
            app,
            state.inner().clone(),
            &session_id,
            &remote_path,
            &local_path,
            transfer_id,
        )
        .await
    }
}

#[tauri::command]
pub async fn upload_local_directory(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<SessionManager>>,
    sudo_state: tauri::State<'_, Arc<DockerSudoManager>>,
    session_id: String,
    local_path: String,
    remote_path: String,
    transfer_id: Option<String>,
    duplicate_strategy_override: Option<String>,
    container_id: Option<String>,
) -> AppResult<()> {
    if let Some(cid) = &container_id {
        let fs =
            make_container_fs(&app, state.inner(), sudo_state.inner(), &session_id, cid).await?;
        let mut transfer_settings = crate::config::load_app_settings(&app)
            .map(|s| s.transfer)
            .unwrap_or_default();
        if let Some(strategy) = duplicate_strategy_override {
            transfer_settings.duplicate_strategy = strategy;
        }
        fs.upload_directory(
            &app,
            &session_id,
            &local_path,
            &remote_path,
            &transfer_settings,
            transfer_id,
        )
        .await
    } else {
        sftp::upload_local_directory(
            app,
            state.inner().clone(),
            &session_id,
            &local_path,
            &remote_path,
            transfer_id,
            duplicate_strategy_override,
        )
        .await
    }
}

#[tauri::command]
pub async fn pause_transfer(app: tauri::AppHandle, transfer_id: String) -> AppResult<()> {
    sftp::pause_transfer(app, &transfer_id).await
}

#[tauri::command]
pub async fn resume_transfer(app: tauri::AppHandle, transfer_id: String) -> AppResult<()> {
    sftp::resume_transfer(app, &transfer_id).await
}

#[tauri::command]
pub async fn cancel_transfer(app: tauri::AppHandle, transfer_id: String) -> AppResult<()> {
    sftp::cancel_transfer(app, &transfer_id).await
}

#[tauri::command]
pub async fn respond_transfer_duplicate(
    state: tauri::State<'_, Arc<TransferDuplicateManager>>,
    request_id: String,
    action: String,
) -> AppResult<()> {
    let choice = DuplicateChoice::from_action(&action)
        .ok_or_else(|| AppError::Config(format!("Invalid duplicate action: {action}")))?;
    if state.respond(&request_id, choice).await {
        Ok(())
    } else {
        Err(AppError::Config(format!(
            "No pending duplicate prompt with id '{request_id}'"
        )))
    }
}
