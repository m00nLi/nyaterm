//! Docker container file system backend.
//!
//! Implements `RemoteFs` for browsing files *inside* Docker containers.
//! All operations are performed via `docker exec <container> <cmd>` on the
//! remote SSH host, using the same independent SSH connection as `remote_exec`.

use super::traits::RemoteFs;
use super::util::*;
use crate::core::SessionManager;
use crate::core::remote_exec::{exec_ssh_session_command, exec_ssh_session_command_with_stdin, sh_quote};
use crate::error::{AppError, AppResult};
use std::sync::Arc;
use std::time::Duration;

const CONTAINER_FS_TIMEOUT: Duration = Duration::from_secs(15);

/// File system backend that operates inside a Docker container via `docker exec`.
///
/// Created when the user clicks "Browse Files" on a running container.
/// All commands are wrapped as `docker exec <container> <cmd>` and executed
/// through the session's independent SSH connection (`remote_exec`).
pub struct DockerContainerFs {
    manager: Arc<SessionManager>,
    session_id: String,
    container_id: String,
    /// Prefix for docker commands, e.g. `docker`, `sudo -n docker`, or `sudo -S -p "" docker`.
    docker_prefix: String,
    /// Optional sudo password to pipe via stdin (for `sudo -S` mode).
    sudo_password: Option<String>,
}

impl DockerContainerFs {
    pub fn new(
        manager: Arc<SessionManager>,
        session_id: String,
        container_id: String,
        docker_prefix: String,
        sudo_password: Option<String>,
    ) -> Self {
        Self {
            manager,
            session_id,
            container_id,
            docker_prefix,
            sudo_password,
        }
    }

    /// Build a `docker exec` command string for the container.
    fn exec_cmd(&self, inner: &str) -> String {
        format!(
            "{} exec {} sh -c {}",
            self.docker_prefix,
            sh_quote(&self.container_id),
            sh_quote(inner),
        )
    }

    /// Run a `docker exec` command and return stdout/stderr/exit_code.
    async fn run(&self, inner: &str) -> AppResult<(String, String, Option<u32>)> {
        let cmd = self.exec_cmd(inner);
        let result = if let Some(ref pw) = self.sudo_password {
            exec_ssh_session_command_with_stdin(
                &self.manager,
                &self.session_id,
                cmd.as_bytes(),
                format!("{pw}\n").as_bytes(),
                CONTAINER_FS_TIMEOUT,
            )
            .await?
        } else {
            exec_ssh_session_command(
                &self.manager,
                &self.session_id,
                cmd.as_bytes(),
                CONTAINER_FS_TIMEOUT,
            )
            .await?
        };
        Ok((result.stdout, result.stderr, result.exit_status))
    }

    /// Run a `docker exec` command with stdin data (for file writes).
    async fn run_with_stdin(&self, inner: &str, stdin: &[u8]) -> AppResult<(String, String, Option<u32>)> {
        let cmd = self.exec_cmd(inner);
        let mut full_stdin = Vec::new();
        if let Some(ref pw) = self.sudo_password {
            full_stdin.extend_from_slice(format!("{pw}\n").as_bytes());
        }
        full_stdin.extend_from_slice(stdin);
        let result = exec_ssh_session_command_with_stdin(
            &self.manager,
            &self.session_id,
            cmd.as_bytes(),
            &full_stdin,
            CONTAINER_FS_TIMEOUT,
        )
        .await?;
        Ok((result.stdout, result.stderr, result.exit_status))
    }

    /// Run a command and return an error if exit code != 0.
    async fn run_ok(&self, inner: &str) -> AppResult<String> {
        let (stdout, stderr, exit) = self.run(inner).await?;
        if exit != Some(0) {
            return Err(AppError::Channel(format!(
                "Command failed (exit {}): {}",
                exit.unwrap_or(255),
                stderr.trim(),
            )));
        }
        Ok(stdout)
    }

    /// Copy a file from the container to a path on the Docker host using `docker cp`.
    pub async fn cp_to_host(&self, container_path: &str, host_path: &str) -> AppResult<()> {
        let cmd = format!(
            "{} cp {}:{} {}",
            self.docker_prefix,
            sh_quote(&self.container_id),
            sh_quote(container_path),
            sh_quote(host_path),
        );
        let result = if let Some(ref pw) = self.sudo_password {
            exec_ssh_session_command_with_stdin(
                &self.manager,
                &self.session_id,
                cmd.as_bytes(),
                format!("{pw}\n").as_bytes(),
                CONTAINER_FS_TIMEOUT,
            )
            .await?
        } else {
            exec_ssh_session_command(
                &self.manager,
                &self.session_id,
                cmd.as_bytes(),
                CONTAINER_FS_TIMEOUT,
            )
            .await?
        };
        if result.exit_status != Some(0) {
            return Err(AppError::Channel(format!(
                "docker cp failed (exit {}): {}",
                result.exit_status.unwrap_or(255),
                result.stderr.trim(),
            )));
        }
        Ok(())
    }

    /// Copy a file from the Docker host into the container using `docker cp`.
    pub async fn cp_from_host(&self, host_path: &str, container_path: &str) -> AppResult<()> {
        let cmd = format!(
            "{} cp {} {}:{}",
            self.docker_prefix,
            sh_quote(host_path),
            sh_quote(&self.container_id),
            sh_quote(container_path),
        );
        let result = if let Some(ref pw) = self.sudo_password {
            exec_ssh_session_command_with_stdin(
                &self.manager,
                &self.session_id,
                cmd.as_bytes(),
                format!("{pw}\n").as_bytes(),
                CONTAINER_FS_TIMEOUT,
            )
            .await?
        } else {
            exec_ssh_session_command(
                &self.manager,
                &self.session_id,
                cmd.as_bytes(),
                CONTAINER_FS_TIMEOUT,
            )
            .await?
        };
        if result.exit_status != Some(0) {
            return Err(AppError::Channel(format!(
                "docker cp failed (exit {}): {}",
                result.exit_status.unwrap_or(255),
                result.stderr.trim(),
            )));
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl RemoteFs for DockerContainerFs {
    fn backend_name(&self) -> &'static str {
        "docker-container"
    }

    async fn home_dir(&self) -> AppResult<String> {
        let out = self.run_ok("echo $HOME").await?;
        let home = out.trim().to_string();
        tracing::info!(home = %home, "docker_container home_dir result");
        if home.is_empty() || home.starts_with("$HOME") {
            let pwd = self.run_ok("pwd").await?;
            let pwd = pwd.trim().to_string();
            tracing::info!(pwd = %pwd, "docker_container home_dir fallback pwd");
            if !pwd.is_empty() {
                return Ok(pwd);
            }
            Ok("/".to_string())
        } else {
            Ok(home)
        }
    }

    async fn list_dir(&self, path: &str) -> AppResult<Vec<FileEntry>> {
        // Try ls -la first (most compatible).  Use --time-style only on GNU coreutils.
        let inner = format!("ls -la {}", sh_quote(path));
        let (stdout, stderr, exit) = self.run(&inner).await?;
        tracing::info!(
            path = path,
            exit_code = ?exit,
            stdout_len = stdout.len(),
            stdout_preview = %stdout.chars().take(500).collect::<String>(),
            stderr = %stderr.chars().take(200).collect::<String>(),
            "docker_container list_dir raw output"
        );
        if exit != Some(0) {
            return Err(AppError::Channel(format!(
                "Failed to list directory '{}': {}",
                path,
                stderr.trim(),
            )));
        }
        let entries = parse_ls_output(&stdout)?;
        tracing::info!(path = path, entry_count = entries.len(), "docker_container list_dir parsed");
        Ok(entries)
    }

    async fn stat(&self, path: &str) -> AppResult<FileProperties> {
        let inner = format!(
            "stat -c '%A %s %U %G %Y %X %u %g' {} 2>/dev/null || ls -ld {}",
            sh_quote(path),
            sh_quote(path)
        );
        let (stdout, _stderr, exit) = self.run(&inner).await?;
        if exit != Some(0) {
            return Err(AppError::Channel(format!(
                "Failed to stat '{}': {}",
                path,
                _stderr.trim(),
            )));
        }
        parse_stat_output(&stdout, path)
    }

    async fn mkdir(&self, path: &str, _mode: Option<String>) -> AppResult<()> {
        self.run_ok(&format!("mkdir -p {}", sh_quote(path))).await?;
        Ok(())
    }

    async fn remove_file(&self, path: &str) -> AppResult<()> {
        self.run_ok(&format!("rm -rf {}", sh_quote(path))).await?;
        Ok(())
    }

    async fn rename(&self, old_path: &str, new_path: &str) -> AppResult<()> {
        self.run_ok(&format!("mv {} {}", sh_quote(old_path), sh_quote(new_path)))
            .await?;
        Ok(())
    }

    async fn create_file(&self, path: &str, _mode: Option<String>) -> AppResult<()> {
        self.run_ok(&format!("touch {}", sh_quote(path))).await?;
        Ok(())
    }

    async fn create_symlink(&self, link_path: &str, target_path: &str) -> AppResult<()> {
        self.run_ok(&format!("ln -s {} {}", sh_quote(target_path), sh_quote(link_path)))
            .await?;
        Ok(())
    }

    async fn update_attrs(&self, _path: &str, _update: &RemoteFileAttributeUpdate) -> AppResult<()> {
        Ok(())
    }

    async fn read_file_text(&self, path: &str, max_bytes: u64) -> AppResult<RemoteTextFile> {
        let size_str = self.run_ok(&format!("wc -c < {} 2>/dev/null || echo 0", sh_quote(path))).await?;
        let size: u64 = size_str.trim().parse().unwrap_or(0);

        let content = if size > max_bytes {
            String::new()
        } else {
            self.run_ok(&format!("cat {}", sh_quote(path))).await?
        };

        Ok(RemoteTextFile {
            path: path.to_string(),
            content,
            size,
            mtime: 0,
        })
    }

    async fn write_file_text(
        &self,
        path: &str,
        content: &str,
        _expected_mtime: Option<u64>,
        _expected_size: Option<u64>,
        _force: bool,
    ) -> AppResult<WriteRemoteTextResult> {
        let inner = format!("cat > {}", sh_quote(path));
        let (_stdout, stderr, exit) = self.run_with_stdin(&inner, content.as_bytes()).await?;
        if exit != Some(0) {
            return Err(AppError::Channel(format!(
                "Failed to write file '{}': {}",
                path,
                stderr.trim(),
            )));
        }
        Ok(WriteRemoteTextResult::saved(0, content.len() as u64))
    }

    async fn download_file(
        &self,
        app: &tauri::AppHandle,
        session_id: &str,
        remote_path: &str,
        local_path: &str,
        _transfer_settings: &crate::config::TransferSettings,
        _transfer_id: Option<String>,
    ) -> AppResult<()> {
        use super::transfer::{register_transfer, unregister_transfer, create_directory_transfer_controller};
        use tauri::Emitter;

        let file_name = file_name_from_path(remote_path);
        let controller = create_directory_transfer_controller(
            None,
            session_id,
            file_name,
            remote_path,
            local_path,
            "download",
            1,
            0,
        );
        register_transfer(controller.clone());
        let _ = app.emit("transfer-event", &controller.build_event("started", 0, None));

        let inner = format!("cat {}", sh_quote(remote_path));
        let (stdout, stderr, exit) = self.run(&inner).await?;

        let result = if exit != Some(0) {
            Err(AppError::Channel(format!(
                "Failed to download '{}': {}",
                remote_path,
                stderr.trim(),
            )))
        } else {
            tokio::fs::write(local_path, &stdout)
                .await
                .map_err(|e| AppError::Channel(format!("Failed to write local file: {e}")))
        };

        match &result {
            Ok(()) => {
                let size = stdout.len() as u64;
                controller.update_progress(size, size);
                let _ = app.emit("transfer-event", &controller.build_event("completed", 0, None));
            }
            Err(e) => {
                let _ = app.emit("transfer-event", &controller.build_event("error", 0, Some(e.to_string())));
            }
        }
        unregister_transfer(&controller.id());
        result.map(|_| ())
    }

    async fn upload_file(
        &self,
        app: &tauri::AppHandle,
        session_id: &str,
        local_path: &str,
        remote_path: &str,
        _transfer_settings: &crate::config::TransferSettings,
        _transfer_id: Option<String>,
    ) -> AppResult<()> {
        use super::transfer::{register_transfer, unregister_transfer, create_directory_transfer_controller};
        use tauri::Emitter;

        let local_data = tokio::fs::read(local_path)
            .await
            .map_err(|e| AppError::Channel(format!("Failed to read local file: {e}")))?;

        let file_name = file_name_from_path(local_path);
        let total = local_data.len() as u64;
        let controller = create_directory_transfer_controller(
            None,
            session_id,
            file_name,
            remote_path,
            local_path,
            "upload",
            1,
            total,
        );
        register_transfer(controller.clone());
        let _ = app.emit("transfer-event", &controller.build_event("started", 0, None));

        let inner = format!("cat > {}", sh_quote(remote_path));
        let (_stdout, stderr, exit) = self.run_with_stdin(&inner, &local_data).await?;

        let result = if exit != Some(0) {
            Err(AppError::Channel(format!(
                "Failed to upload to '{}': {}",
                remote_path,
                stderr.trim(),
            )))
        } else {
            Ok(())
        };

        match &result {
            Ok(()) => {
                controller.update_progress(total, total);
                let _ = app.emit("transfer-event", &controller.build_event("completed", 0, None));
            }
            Err(e) => {
                let _ = app.emit("transfer-event", &controller.build_event("error", 0, Some(e.to_string())));
            }
        }
        unregister_transfer(&controller.id());
        result
    }

    async fn download_directory(
        &self,
        app: &tauri::AppHandle,
        session_id: &str,
        remote_path: &str,
        local_path: &str,
        _transfer_id: Option<String>,
    ) -> AppResult<()> {
        tokio::fs::create_dir_all(local_path)
            .await
            .map_err(|e| AppError::Channel(format!("Failed to create local dir: {e}")))?;

        let entries = self.list_dir(remote_path).await?;
        for entry in entries {
            let child_remote = remote_child_path(remote_path, &entry.name);
            let child_local = format!("{}/{}", local_path.trim_end_matches('/'), entry.name);

            if entry.is_dir {
                Box::pin(self.download_directory(app, session_id, &child_remote, &child_local, None)).await?;
            } else if !entry.is_symlink {
                self.download_file(app, session_id, &child_remote, &child_local, &Default::default(), None).await?;
            }
        }
        Ok(())
    }

    async fn upload_directory(
        &self,
        app: &tauri::AppHandle,
        session_id: &str,
        local_path: &str,
        remote_path: &str,
        _transfer_settings: &crate::config::TransferSettings,
        _transfer_id: Option<String>,
    ) -> AppResult<()> {
        self.mkdir(remote_path, None).await?;

        let mut entries = tokio::fs::read_dir(local_path)
            .await
            .map_err(|e| AppError::Channel(format!("Failed to read local dir: {e}")))?;

        while let Some(entry) = entries.next_entry().await.map_err(|e| AppError::Channel(format!("Failed to read dir entry: {e}")))? {
            let child_local = entry.path();
            let child_remote = remote_child_path(remote_path, entry.file_name().to_str().unwrap_or(""));

            if child_local.is_dir() {
                Box::pin(self.upload_directory(app, session_id, child_local.to_str().unwrap_or(""), &child_remote, &Default::default(), None)).await?;
            } else {
                self.upload_file(app, session_id, child_local.to_str().unwrap_or(""), &child_remote, &Default::default(), None).await?;
            }
        }
        Ok(())
    }
}

// ── Parsing helpers ──────────────────────────────────────────────────────────

fn parse_ls_output(output: &str) -> AppResult<Vec<FileEntry>> {
    let mut entries = Vec::new();
    for line in output.lines() {
        if let Some(entry) = parse_ls_line(line) {
            entries.push(entry);
        }
    }
    Ok(entries)
}

fn parse_ls_line(line: &str) -> Option<FileEntry> {
    let line = line.trim();
    if line.is_empty() || line.starts_with("total ") {
        return None;
    }

    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 9 {
        return None;
    }

    let perms = parts[0];
    if perms.len() < 10 {
        return None;
    }

    let is_dir = perms.starts_with('d');
    let is_symlink = perms.starts_with('l');
    let owner = parts[2].to_string();
    let group = parts[3].to_string();
    let size: u64 = parts[4].parse().unwrap_or(0);

    let raw_name = parts[8..].join(" ");
    if raw_name.is_empty() {
        return None;
    }

    let name = if is_symlink {
        if let Some(pos) = raw_name.find(" -> ") {
            raw_name[..pos].to_string()
        } else {
            raw_name
        }
    } else {
        raw_name
    };

    if name == "." || name == ".." {
        return None;
    }

    Some(FileEntry {
        name,
        is_dir,
        is_symlink,
        size,
        permissions: perms.to_string(),
        owner,
        group,
        mtime: 0,
    })
}

fn parse_stat_output(output: &str, path: &str) -> AppResult<FileProperties> {
    let line = output.trim();
    let parts: Vec<&str> = line.split_whitespace().collect();

    // GNU stat format: "%A %s %U %G %Y %X %u %g"
    if parts.len() >= 8 {
        return Ok(FileProperties {
            name: file_name_from_path(path),
            is_dir: parts[0].starts_with('d'),
            is_symlink: parts[0].starts_with('l'),
            size: parts[1].parse().unwrap_or(0),
            permissions: parts[0].to_string(),
            owner: parts[2].to_string(),
            group: parts[3].to_string(),
            mtime: parts[4].parse().unwrap_or(0),
            atime: parts[5].parse().unwrap_or(0),
            uid: parts[6].to_string(),
            gid: parts[7].to_string(),
        });
    }

    // Fall back to ls -ld parsing
    if let Some(entry) = parse_ls_line(line) {
        return Ok(FileProperties {
            name: entry.name,
            is_dir: entry.is_dir,
            is_symlink: entry.is_symlink,
            size: entry.size,
            permissions: entry.permissions,
            owner: entry.owner,
            group: entry.group,
            mtime: entry.mtime,
            atime: 0,
            uid: String::new(),
            gid: String::new(),
        });
    }

    Err(AppError::Channel(format!(
        "Failed to parse stat output for '{path}': {line}"
    )))
}

fn remote_child_path(parent: &str, name: &str) -> String {
    if parent == "/" {
        format!("/{name}")
    } else {
        format!("{}/{}", parent.trim_end_matches('/'), name)
    }
}

fn file_name_from_path(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}
