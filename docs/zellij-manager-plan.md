# Zellij Session Manager 面板 — 实现规划

## 目标

在右侧栏添加一个 Zellij 会话管理面板，类似 Docker 面板，支持查看远程 SSH 服务器上的 Zellij 会话列表、创建/连接/杀死/删除会话。

## Zellij CLI 基础

| 命令 | 用途 | 输出格式 |
|------|------|----------|
| `zellij list-sessions` (alias `ls`) | 列出所有会话 | 文本，每行一个会话 |
| `zellij attach <name>` | 连接到会话 | 需要交互终端 |
| `zellij kill-session <name>` | 杀死运行中的会话 | 非交互 |
| `zellij delete-session <name>` | 删除已退出的会话 | 非交互 |
| `zellij setup --check` | 检查是否安装 | 非交互 |

### `zellij list-sessions` 输出示例

```
default [Created 2m ago] (EXITED - attach to resurrect)
dev-session [Created 1h ago] (RUNNING)
```

解析目标：
- 会话名: `default`
- 创建时间: `2m ago`
- 状态: `EXITED` 或 `RUNNING`

## 架构设计（参照 Docker 面板）

### 后端 (Rust)

#### 1. 数据类型 `src-tauri/src/core/monitoring/zellij/types.rs`

```rust
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct ZellijOverview {
    pub available: bool,
    pub version: String,
    pub sessions: Vec<ZellijSession>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ZellijSession {
    pub name: String,
    pub created: String,
    pub status: String,
    pub running: bool,
}
```

#### 2. Shell 脚本 `src-tauri/src/core/monitoring/zellij/scripts.rs`

```rust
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
```

#### 3. 解析器 `src-tauri/src/core/monitoring/zellij/parse.rs`

解析 `zellij list-sessions` 文本输出：
- 检测 `RUNNING` / `EXITED` 关键字确定状态
- 提取 `[Created ...]` 中的时间
- 行首到第一个空格或 `[` 为会话名

#### 4. Tauri 命令 `src-tauri/src/cmd/zellij.rs`

| 命令 | 用途 | 实现方式 |
|------|------|----------|
| `get_remote_zellij_overview` | 获取会话列表 | remote exec |
| `zellij_kill_session` | 杀死会话 | remote exec |
| `zellij_delete_session` | 删除会话 | remote exec |

> **attach/create** 操作不通过 remote exec，而是通过 `sendSessionInput` 发送到终端，因为需要交互式 PTY。

#### 5. 注册点

| 文件 | 修改 |
|------|------|
| `src-tauri/src/cmd/mod.rs` | `pub mod zellij;` |
| `src-tauri/src/core/monitoring/mod.rs` | `pub mod zellij;` |
| `src-tauri/src/lib.rs` | 注册 3 个命令 |
| `src-tauri/src/config/ui.rs` | `show_zellij_manager` + `zellij_manager_interval` |
| `src-tauri/src/config/settings/mod.rs` | 迁移：在 `dockerManager` 后插入 `zellijManager` |
| `src-tauri/src/core/portable_snapshot/types.rs` | 快照字段 + merge 逻辑 |
| `src-tauri/src/config/ui.rs` `default_right_top()` | 添加 `"zellijManager"` |

### 前端 (TypeScript/React)

#### 1. 类型定义 `src/types/global.d.ts`

```typescript
export interface ZellijSession {
  name: string;
  created: string;
  status: string;
  running: boolean;
}

export interface ZellijOverview {
  available: boolean;
  version: string;
  sessions: ZellijSession[];
}
```

#### 2. 面板组件 `src/components/panel/ZellijManager.tsx`

参照 `DockerManager.tsx` 结构：
- **Header**: 刷新按钮 + 会话计数
- **Session 列表**: 每行显示会话名、状态徽章、创建时间
- **右键/下拉菜单**:
  - `Attach` → `executeTerminalCommand("zellij attach <name>")`
  - `Kill` → invoke `zellij_kill_session` + 刷新
  - `Delete` → invoke `zellij_delete_session` + 刷新 (仅 EXITED)
- **新建按钮** → `executeTerminalCommand("zellij -s <name>")` 或 `zellij`
- **自动轮询**: 使用 `zellij_manager_interval` 间隔

#### 3. 注册点

| 文件 | 修改 |
|------|------|
| `src/components/app/AppPanelContent.tsx` | `case "zellijManager"` |
| `src/hooks/useActivityBarController.tsx` | 图标 + 迁移插入 |
| `src/lib/appWorkspace.ts` | `zellijManager: (ui) => ui.show_zellij_manager` |
| `src/context/AppContext.tsx` | `show_zellij_manager: false` + interval |
| `src/context/ChildAppProvider.tsx` | 同上 |
| `src/components/settings/TerminalTab.tsx` | 添加开关 |
| `src/i18n/locales/en.json` | 英文 |
| `src/i18n/locales/zh-CN.json` | 中文 |

#### 4. 图标选择

使用 `lucide-react` 的 `TerminalSquare` 图标。

## 文件清单

### 新建文件（6 个）

1. `src-tauri/src/core/monitoring/zellij/mod.rs`
2. `src-tauri/src/core/monitoring/zellij/types.rs`
3. `src-tauri/src/core/monitoring/zellij/scripts.rs`
4. `src-tauri/src/core/monitoring/zellij/parse.rs`
5. `src-tauri/src/cmd/zellij.rs`
6. `src/components/panel/ZellijManager.tsx`

### 修改文件（~15 个）

7. `src-tauri/src/cmd/mod.rs`
8. `src-tauri/src/core/monitoring/mod.rs`
9. `src-tauri/src/lib.rs`
10. `src-tauri/src/config/ui.rs`
11. `src-tauri/src/config/settings/mod.rs`
12. `src-tauri/src/core/portable_snapshot/types.rs`
13. `src/types/global.d.ts`
14. `src/components/app/AppPanelContent.tsx`
15. `src/hooks/useActivityBarController.tsx`
16. `src/lib/appWorkspace.ts`
17. `src/context/AppContext.tsx`
18. `src/context/ChildAppProvider.tsx`
19. `src/components/settings/TerminalTab.tsx`
20. `src/i18n/locales/en.json`
21. `src/i18n/locales/zh-CN.json`

## 实现顺序

1. **后端核心**: types → scripts → parse → mod → cmd
2. **后端注册**: cmd/mod → monitoring/mod → lib.rs → config/ui → settings/migration → snapshot
3. **前端核心**: global.d.ts → ZellijManager.tsx
4. **前端注册**: AppPanelContent → useActivityBarController → appWorkspace → AppContext → ChildAppProvider
5. **设置 + i18n**: TerminalTab → en.json → zh-CN.json
6. **编译验证**: `pnpm build` + `cargo build`
