use super::types::{ZellijOverview, ZellijSession};

/// Parse the output of `zellij list-sessions`.
///
/// Example input lines:
///   "default [Created 2m ago] (EXITED - attach to resurrect)"
///   "dev-session [Created 1h ago] (RUNNING)"
///   "No sessions found."  (zellij prints this when empty)
pub fn parse_zellij_overview_output(output: &str) -> ZellijOverview {
    let mut overview = ZellijOverview::default();

    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Control rows (tab-separated)
        if let Some(rest) = trimmed.strip_prefix("ZELLIJ_AVAILABLE\t") {
            overview.available = rest == "1";
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("ZELLIJ_VERSION\t") {
            overview.version = rest.to_string();
            continue;
        }

        // Skip "No sessions found." message
        if trimmed.to_lowercase().starts_with("no sessions") {
            continue;
        }

        // Session lines: "name [Created ...] (STATUS ...)" or "name (STATUS)"
        if let Some(session) = parse_session_line(trimmed) {
            overview.sessions.push(session);
        }
    }

    overview
}

fn parse_session_line(line: &str) -> Option<ZellijSession> {
    // Extract session name: everything before " [" or " ("
    let name_end = line
        .find(" [")
        .or_else(|| line.find(" ("))
        .unwrap_or(line.len());
    let name = line[..name_end].trim().to_string();
    if name.is_empty() {
        return None;
    }

    // Extract created time from "[Created ...]"
    let created = extract_between(line, '[', ']')
        .filter(|s| s.starts_with("Created "))
        .map(|s| s.trim_start_matches("Created ").to_string())
        .unwrap_or_default();

    // Extract status from "(...)"
    let status_raw = extract_between(line, '(', ')').unwrap_or_default();
    let status_raw = status_raw.split(" - ").next().unwrap_or("").trim();
    let running = status_raw.eq_ignore_ascii_case("RUNNING");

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
}
