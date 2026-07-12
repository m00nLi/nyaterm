pub const ZELLIJ_OVERVIEW_SCRIPT: &str = r#"sh -c '
if ! command -v zellij >/dev/null 2>&1; then
  printf "ZELLIJ_AVAILABLE\t0\n"
  exit 0
fi
printf "ZELLIJ_AVAILABLE\t1\n"
version=$(zellij --version 2>/dev/null | head -n1 || true)
version=$(printf "%s" "$version" | tr "\t\r\n" "   ")
printf "ZELLIJ_VERSION\t%s\n" "$version"
zellij list-sessions 2>/dev/null || true
'"#;
