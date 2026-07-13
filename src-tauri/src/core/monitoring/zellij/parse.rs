use super::types::{ZellijOverview, ZellijSession};

/// Parse the output of `zellij list-sessions`.
///
/// Zellij may emit ANSI color codes in its output; these are stripped
/// before parsing session lines. Control rows (ZELLIJ_AVAILABLE, etc.)
/// are never stripped since they use tab separators that the ANSI
/// stripper would remove.
pub fn parse_zellij_overview_output(output: &str) -> ZellijOverview {
    let mut overview = ZellijOverview::default();

    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Control rows (tab-separated) — do NOT ANSI-strip these,
        // because strip_ansi_escapes also removes tab characters.
        if let Some(rest) = trimmed.strip_prefix("ZELLIJ_AVAILABLE\t") {
            overview.available = rest.trim() == "1";
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("ZELLIJ_VERSION\t") {
            overview.version = rest.trim().to_string();
            continue;
        }

        // Skip "No sessions found." message
        if trimmed.to_lowercase().starts_with("no sessions") {
            continue;
        }

        // Session lines: strip ANSI color codes, then parse
        let clean = strip_ansi_escapes::strip_str(trimmed);
        let clean = clean.trim();
        if clean.is_empty() {
            continue;
        }
        if let Some(session) = parse_session_line(clean) {
            tracing::debug!(
                name = %session.name,
                status = %session.status,
                running = session.running,
                raw_line = %clean,
                "Parsed zellij session"
            );
            overview.sessions.push(session);
        }
    }

    overview
}

fn parse_session_line(line: &str) -> Option<ZellijSession> {
    let name_end = line
        .find(" [")
        .or_else(|| line.find(" ("))
        .unwrap_or(line.len());
    let name = line[..name_end].trim().to_string();
    if name.is_empty() {
        return None;
    }

    let created = extract_between(line, '[', ']')
        .filter(|s| s.starts_with("Created "))
        .map(|s| s.trim_start_matches("Created ").to_string())
        .unwrap_or_default();

    // Extract the LAST parenthesized group as status (zellij format:
    // "name [Created ...] (STATUS - details)")
    // Using the last group avoids matching parentheses in the session name.
    let status_raw = extract_last_between(line, '(', ')').unwrap_or_default();

    // A session is EXITED only if the status explicitly says so.
    // Everything else (RUNNING, Attached, Connected, etc.) is treated as running.
    let is_exited = status_raw
        .split(" - ")
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("EXITED");
    let running = !is_exited;

    Some(ZellijSession {
        name,
        created,
        status: if running { "RUNNING" } else { "EXITED" }.to_string(),
        running,
    })
}

/// Extract the first substring between `open` and `close` delimiters.
fn extract_between(s: &str, open: char, close: char) -> Option<String> {
    let start = s.find(open)? + 1;
    let end = s[start..].find(close)? + start;
    Some(s[start..end].to_string())
}

/// Extract the LAST substring between `open` and `close` delimiters.
fn extract_last_between(s: &str, open: char, close: char) -> Option<String> {
    let last_close = s.rfind(close)?;
    let before_close = &s[..last_close];
    let last_open = before_close.rfind(open)?;
    Some(s[last_open + 1..last_close].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_running_and_exited_sessions() {
        let raw = concat!(
            "ZELLIJ_AVAILABLE\t1\n",
            "ZELLIJ_VERSION\tzellij 0.42.0\n",
            "default [Created 2m ago] (EXITED - attach to resurrect)\n",
            "dev-session [Created 1h ago] (RUNNING)\n",
        );

        let overview = parse_zellij_overview_output(raw);

        assert!(overview.available);
        assert_eq!(overview.version, "zellij 0.42.0");
        assert_eq!(overview.sessions.len(), 2);
        assert_eq!(overview.sessions[0].name, "default");
        assert_eq!(overview.sessions[0].created, "2m ago");
        assert_eq!(overview.sessions[0].status, "EXITED");
        assert!(!overview.sessions[0].running);
        assert_eq!(overview.sessions[1].name, "dev-session");
        assert_eq!(overview.sessions[1].created, "1h ago");
        assert_eq!(overview.sessions[1].status, "RUNNING");
        assert!(overview.sessions[1].running);
    }

    #[test]
    fn parses_running_session_with_pane_count() {
        // zellij may show "RUNNING - 2 panes" for active sessions
        let raw = "dev-session [Created 1h ago] (RUNNING - 2 panes)\n";
        let overview = parse_zellij_overview_output(raw);
        assert_eq!(overview.sessions.len(), 1);
        assert!(overview.sessions[0].running);
        assert_eq!(overview.sessions[0].status, "RUNNING");
    }

    #[test]
    fn parses_no_sessions_found() {
        let raw = concat!(
            "ZELLIJ_AVAILABLE\t1\n",
            "ZELLIJ_VERSION\tzellij 0.42.0\n",
            "No sessions found.\n",
        );

        let overview = parse_zellij_overview_output(raw);
        assert!(overview.available);
        assert!(overview.sessions.is_empty());
    }

    #[test]
    fn parses_zellij_not_installed() {
        let overview = parse_zellij_overview_output("ZELLIJ_AVAILABLE\t0\n");
        assert!(!overview.available);
        assert!(overview.sessions.is_empty());
    }

    #[test]
    fn parses_session_without_created_time() {
        let raw = "test-session (RUNNING)\n";
        let overview = parse_zellij_overview_output(raw);
        assert_eq!(overview.sessions.len(), 1);
        assert_eq!(overview.sessions[0].name, "test-session");
        assert!(overview.sessions[0].running);
        assert!(overview.sessions[0].created.is_empty());
    }

    #[test]
    fn treats_unknown_status_as_running() {
        // Any status that is not explicitly EXITED should be treated as running
        let raw = "weird-session [Created 5m ago] (Attached - 3 panes)\n";
        let overview = parse_zellij_overview_output(raw);
        assert_eq!(overview.sessions.len(), 1);
        assert!(overview.sessions[0].running);
    }

    #[test]
    fn strips_ansi_color_codes_from_session_lines() {
        let esc = "\u{001b}";
        let raw = format!(
            "ZELLIJ_AVAILABLE\t1\nZELLIJ_VERSION\tzellij 0.42.0\n{esc}[32mdev-session{esc}[0m [Created 1h ago] ({esc}[32mRUNNING{esc}[0m)\n{esc}[31;1mdefault{esc}[0m [Created 2m ago] ({esc}[31;1mEXITED{esc}[0m - attach to resurrect)\n",
        );

        let overview = parse_zellij_overview_output(&raw);

        assert_eq!(overview.sessions.len(), 2);
        assert_eq!(overview.sessions[0].name, "dev-session");
        assert!(overview.sessions[0].running);
        assert_eq!(overview.sessions[1].name, "default");
        assert!(!overview.sessions[1].running);
    }
}
