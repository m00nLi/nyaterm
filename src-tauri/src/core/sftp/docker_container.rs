//! Docker container file system backend.
//!
//! Implements `RemoteFs` for browsing files *inside* Docker containers.
//! All operations are performed via `docker exec <container> <cmd>` on the
//! remote SSH host, using the same independent SSH connection as `remote_exec`.

use super::traits::RemoteFs;
use super::util::*;
use crate::core::SessionManager;
use crate::core::remote_exec::{
    exec_ssh_session_command, exec_ssh_session_command_bytes, exec_ssh_session_command_with_stdin,
    exec_ssh_session_command_with_stdin_bytes, sh_quote,
};
use crate::error::{AppError, AppResult};
use std::sync::Arc;
use std::time::Duration;

/// Timeout for quick metadata commands (ls, stat, mkdir, etc.).
const CONTAINER_FS_TIMEOUT: Duration = Duration::from_secs(15);

/// Timeout for file transfer operations (download/upload via cat).
/// Large files over slow links need a much larger window than metadata ops.
const CONTAINER_FS_TRANSFER_TIMEOUT: Duration = Duration::from_secs(300);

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

    /// Build a `docker exec -i` command string for the container.
    ///
    /// `-i` keeps stdin attached so that file-write operations (`cat > file`)
    /// receive their data. Without it, piped stdin is silently discarded.
    fn exec_cmd(&self, inner: &str) -> String {
        format!(
            "{} exec -i {} sh -c {}",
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
    async fn run_with_stdin(
        &self,
        inner: &str,
        stdin: &[u8],
    ) -> AppResult<(String, String, Option<u32>)> {
        self.run_with_stdin_timeout(inner, stdin, CONTAINER_FS_TIMEOUT)
            .await
    }

    /// Run a `docker exec` command with stdin data using a custom timeout (for transfers).
    async fn run_with_stdin_timeout(
        &self,
        inner: &str,
        stdin: &[u8],
        timeout: Duration,
    ) -> AppResult<(String, String, Option<u32>)> {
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
            timeout,
        )
        .await?;
        Ok((result.stdout, result.stderr, result.exit_status))
    }

    /// Run a `docker exec` command and return raw bytes stdout (for binary downloads).
    async fn run_bytes(&self, inner: &str) -> AppResult<(Vec<u8>, String, Option<u32>)> {
        self.run_bytes_timeout(inner, CONTAINER_FS_TIMEOUT).await
    }

    /// Run a `docker exec` command and return raw bytes stdout with a custom timeout.
    async fn run_bytes_timeout(
        &self,
        inner: &str,
        timeout: Duration,
    ) -> AppResult<(Vec<u8>, String, Option<u32>)> {
        let cmd = self.exec_cmd(inner);
        let result = if let Some(ref pw) = self.sudo_password {
            exec_ssh_session_command_with_stdin_bytes(
                &self.manager,
                &self.session_id,
                cmd.as_bytes(),
                format!("{pw}\n").as_bytes(),
                timeout,
            )
            .await?
        } else {
            exec_ssh_session_command_bytes(&self.manager, &self.session_id, cmd.as_bytes(), timeout)
                .await?
        };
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

    /// Change file permissions inside the container.
    pub async fn chmod(&self, path: &str, mode: &str) -> AppResult<()> {
        self.run_ok(&format!("chmod {} {}", sh_quote(mode), sh_quote(path)))
            .await?;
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
        tracing::info!(
            path = path,
            entry_count = entries.len(),
            "docker_container list_dir parsed"
        );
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
        // Use `rm -r` (not -f) so write-protected files produce an error
        // instead of being force-deleted. `-r` handles both files and dirs safely.
        self.run_ok(&format!("rm -r {}", sh_quote(path))).await?;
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
        self.run_ok(&format!(
            "ln -s {} {}",
            sh_quote(target_path),
            sh_quote(link_path)
        ))
        .await?;
        Ok(())
    }

    async fn update_attrs(&self, path: &str, update: &RemoteFileAttributeUpdate) -> AppResult<()> {
        let mut commands: Vec<String> = Vec::new();
        let r_flag = if update.recursive { "-R" } else { "" };

        // chown
        if let Some(ref owner) = update.owner {
            let target = match update.group {
                Some(ref group) => format!("{owner}:{group}"),
                None => owner.clone(),
            };
            commands.push(format!(
                "chown {r_flag} {} {}",
                sh_quote(&target),
                sh_quote(path)
            ));
        } else if let Some(ref group) = update.group {
            commands.push(format!(
                "chgrp {r_flag} {} {}",
                sh_quote(group),
                sh_quote(path)
            ));
        }

        // chmod
        if let Some(ref mode) = update.mode {
            commands.push(format!(
                "chmod {r_flag} {} {}",
                sh_quote(mode),
                sh_quote(path)
            ));
        }

        for cmd in &commands {
            self.run_ok(cmd).await?;
        }
        Ok(())
    }

    async fn read_file_text(&self, path: &str, max_bytes: u64) -> AppResult<RemoteTextFile> {
        let size_str = self
            .run_ok(&format!("wc -c < {} 2>/dev/null || echo 0", sh_quote(path)))
            .await?;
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
        let (_stdout, stderr, exit) = self
            .run_with_stdin_timeout(&inner, content.as_bytes(), CONTAINER_FS_TRANSFER_TIMEOUT)
            .await?;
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
        use super::transfer::{
            create_directory_transfer_controller, register_transfer, unregister_transfer,
        };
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
        let _ = app.emit(
            "transfer-event",
            &controller.build_event("started", 0, None),
        );

        let inner = format!("cat {}", sh_quote(remote_path));
        let (stdout_bytes, stderr, exit) = self
            .run_bytes_timeout(&inner, CONTAINER_FS_TRANSFER_TIMEOUT)
            .await?;

        let result = if exit != Some(0) {
            Err(AppError::Channel(format!(
                "Failed to download '{}': {}",
                remote_path,
                stderr.trim(),
            )))
        } else {
            tokio::fs::write(local_path, &stdout_bytes)
                .await
                .map_err(|e| AppError::Channel(format!("Failed to write local file: {e}")))
        };

        match &result {
            Ok(()) => {
                let size = stdout_bytes.len() as u64;
                controller.update_progress(size, size);
                let _ = app.emit(
                    "transfer-event",
                    &controller.build_event("completed", 0, None),
                );
            }
            Err(e) => {
                let _ = app.emit(
                    "transfer-event",
                    &controller.build_event("error", 0, Some(e.to_string())),
                );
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
        use super::transfer::{
            create_directory_transfer_controller, register_transfer, unregister_transfer,
        };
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
        let _ = app.emit(
            "transfer-event",
            &controller.build_event("started", 0, None),
        );

        let inner = format!("cat > {}", sh_quote(remote_path));
        let (_stdout, stderr, exit) = self
            .run_with_stdin_timeout(&inner, &local_data, CONTAINER_FS_TRANSFER_TIMEOUT)
            .await?;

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
                let _ = app.emit(
                    "transfer-event",
                    &controller.build_event("completed", 0, None),
                );
            }
            Err(e) => {
                let _ = app.emit(
                    "transfer-event",
                    &controller.build_event("error", 0, Some(e.to_string())),
                );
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
                Box::pin(self.download_directory(
                    app,
                    session_id,
                    &child_remote,
                    &child_local,
                    None,
                ))
                .await?;
            } else if !entry.is_symlink {
                self.download_file(
                    app,
                    session_id,
                    &child_remote,
                    &child_local,
                    &Default::default(),
                    None,
                )
                .await?;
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

        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| AppError::Channel(format!("Failed to read dir entry: {e}")))?
        {
            let child_local = entry.path();
            let child_remote =
                remote_child_path(remote_path, entry.file_name().to_str().unwrap_or(""));

            if child_local.is_dir() {
                Box::pin(self.upload_directory(
                    app,
                    session_id,
                    child_local.to_str().unwrap_or(""),
                    &child_remote,
                    &Default::default(),
                    None,
                ))
                .await?;
            } else {
                self.upload_file(
                    app,
                    session_id,
                    child_local.to_str().unwrap_or(""),
                    &child_remote,
                    &Default::default(),
                    None,
                )
                .await?;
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

    // Handle SELinux: `drwxr-xr-x. root root unconfined_u:... root root ...`
    // The permission string may end with `.` (SELinux) or `+` (ACL).
    // After perms, the standard layout is: links owner group size date... name
    // But SELinux adds a context field after group, shifting everything.
    // Strategy: find the owner/group by looking for numeric size after them.
    let mut idx = 1; // skip perms

    // Skip link count (should be numeric)
    if idx < parts.len() && parts[idx].parse::<u64>().is_ok() {
        idx += 1;
    }

    let owner = parts.get(idx)?.to_string();
    idx += 1;
    let group = parts.get(idx)?.to_string();
    idx += 1;

    // Skip SELinux context field if present (not numeric, before the size)
    // SELinux context looks like `unconfined_u:object_r:...` or `system_u:...`
    if idx < parts.len() && parts[idx].contains(':') && parts[idx].parse::<u64>().is_err() {
        idx += 1;
    }

    // Size should be numeric
    let size: u64 = parts.get(idx)?.parse().unwrap_or(0);
    idx += 1;

    // Date fields: typically 3 fields (Month Day Time) or (Month Day Year)
    // e.g. "Jan 15 10:30" or "Jan 15  2024"
    // Try to parse mtime from the 3 date fields
    let mtime = if idx + 2 < parts.len() {
        let month = parts[idx];
        let day = parts[idx + 1];
        let time_or_year = parts[idx + 2];
        parse_ls_date(month, day, time_or_year)
    } else {
        0
    };
    idx += 3; // skip 3 date fields

    // Everything else is the file name
    let raw_name = if idx < parts.len() {
        parts[idx..].join(" ")
    } else {
        return None;
    };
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
        mtime,
    })
}

/// Parse a date from `ls -l` output into a Unix timestamp.
/// Fields: month (Jan), day (15), time (10:30) or year (2024).
fn parse_ls_date(month: &str, day: &str, time_or_year: &str) -> u64 {
    let month_num = match month {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return 0,
    };
    let day: u64 = day.parse().unwrap_or(1);

    // If it looks like a time (HH:MM), assume current year
    if time_or_year.contains(':') {
        // We don't know the exact year/timezone, so return 0 to avoid
        // showing a wrong date. The stat command provides accurate mtime.
        0
    } else {
        // It's a year
        let year: i64 = time_or_year.parse().unwrap_or(1970);
        // Simple calculation (not timezone-aware, good enough for display)
        // Days since epoch * 86400
        let days = (365 * (year - 1970) + (year - 1969) / 4 - (year - 1901) / 100
            + (year - 1601) / 400
            + [0, 0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][month_num as usize]
            + day as i64
            - 1) as u64;
        days * 86400
    }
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
