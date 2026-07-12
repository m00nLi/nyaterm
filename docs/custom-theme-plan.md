# 自定义主题导入功能 — 实现规划

## 一、现状分析

### 当前主题系统架构

```
src/lib/themes.ts                    ← 所有主题硬编码（17个），导出 themeList + themes(map)
src/context/ThemeContext.tsx         ← 从 themes[id] 查找主题，应用到 DOM CSS 变量
src/components/settings/AppearanceTab.tsx ← 下拉框从 themeList 渲染
src/hooks/useTerminalSettings.ts     ← 终端使用 terminalTheme.colors.terminal
src/components/terminal/XTerminal.tsx ← 从 useTheme() 获取 terminalTheme
```

### 数据流

```
用户选择主题 → appSettings.appearance.theme (持久化到 redb)
            → ThemeContext 读取 themes[id]
            → applyThemeToDOM() 注入 CSS 变量
            → XTerminal 读取 terminalTheme.colors.terminal 更新 xterm.js
```

### 后端存储

- redb 数据库 `~/.nyaterm/nyaterm.redb`
- `SettingsDocKey` 枚举定义文档键（AppSettings, QuickCommands, CloudSync...）
- `load_settings_doc<T>()` / `save_settings_doc<T>()` 读写 JSON 文档
- 自定义主题需新增一个 `SettingsDocKey::CustomThemes`

### 关键约束

1. `themes` 是 `Record<ThemeId, Theme | undefined>`，ThemeId 是 themeList 的联合类型
2. `ThemeContext.tsx` 第 74/77/98/114/124 行直接用 `themes[id]` 查找，需支持自定义主题
3. `AppearanceTab.tsx` 第 538/556 行从 `themeList.map()` 渲染下拉项，需合并自定义主题
4. 终端主题 `terminal_theme` 可以独立于 UI 主题，也需要支持自定义
5. 云同步 `portable_snapshot` 需要包含自定义主题

## 二、导入格式设计

### 支持的格式

#### 1. NyaTerm 原生格式（完整）

```json
{
  "name": "My Custom Theme",
  "colors": {
    "bg": "#1e1e1e",
    "bgPanel": "#252526",
    "bgTerminal": "#000000",
    "bgHover": "#2a2d2e",
    "bgInput": "#3c3c3c",
    "bgSectionHeader": "#2d2d2d",
    "border": "#3c3c3c",
    "text": "#cccccc",
    "textMuted": "#858585",
    "textDimmed": "#6a6a6a",
    "primary": "#0e639c",
    "primaryHover": "#1177bb",
    "onPrimary": "#ffffff",
    "focusRing": "#0e639c",
    "danger": "#e05555",
    "dangerHover": "#c64545",
    "success": "#5fc26a",
    "warning": "#d9a441",
    "link": "#5599d5",
    "shadow": "rgb(0 0 0 / 0.5)",
    "scrollThumb": "#4e4e4e",
    "accent": "#5599d5",
    "terminal": {
      "background": "#000000",
      "foreground": "#cccccc",
      "cursor": "#ffffff",
      "selectionBackground": "#264f78",
      "lineHighlight": "#1a1a1a",
      "findMatchBackground": "rgba(217, 164, 65, 0.25)",
      "findMatchBorder": "#d9a441",
      "black": "#000000",
      "red": "#e22b2b",
      "green": "#00d900",
      "yellow": "#d9d900",
      "blue": "#0064d9",
      "magenta": "#d900d9",
      "cyan": "#00d9d9",
      "white": "#cccccc",
      "brightBlack": "#666666",
      "brightRed": "#ff8080",
      "brightGreen": "#00ff00",
      "brightYellow": "#ffff00",
      "brightBlue": "#4a8ee8",
      "brightMagenta": "#ff80ff",
      "brightCyan": "#4dffff",
      "brightWhite": "#ffffff"
    }
  }
}
```

#### 2. Windows Terminal 格式（自动转换）

```json
{
  "name": "Campbell Powershell",
  "background": "#012456",
  "foreground": "#ffffff",
  "cursorColor": "#ffffff",
  "selectionBackground": "#ffffff",
  "black": "#0c0c0c",
  "red": "#c50f1f",
  "green": "#13a10e",
  "yellow": "#c19c00",
  "blue": "#0037da",
  "purple": "#881798",
  "cyan": "#3a96dd",
  "white": "#cccccc",
  "brightBlack": "#767676",
  "brightRed": "#e74856",
  "brightGreen": "#16c60c",
  "brightYellow": "#f9f1a5",
  "brightBlue": "#3b78ff",
  "brightPurple": "#b4009e",
  "brightCyan": "#61d6d6",
  "brightWhite": "#f2f2f2"
}
```

#### 3. iTerm2 格式（自动转换）

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Ansi 0 Color</key>
  <dict>
    <key>Red Component</key><real>0.0</real>
    <key>Green Component</key><real>0.0</real>
    <key>Blue Component</key><real>0.0</real>
  </dict>
  ...
</dict>
</plist>
```

### 格式转换规则（Windows Terminal / iTerm2 → NyaTerm）

当导入的颜色只有终端部分时，UI 颜色从终端色自动推导：

| UI 属性 | 推导规则 |
|---------|---------|
| `bg` | `terminal.background` |
| `bgPanel` | `terminal.background` 亮 +5% |
| `bgTerminal` | `terminal.background` |
| `bgHover` | `terminal.background` 亮 +10% |
| `bgInput` | `terminal.background` 亮 +5% |
| `bgSectionHeader` | `terminal.background` 亮 +8% |
| `border` | `terminal.foreground` 暗 60% |
| `text` | `terminal.foreground` |
| `textMuted` | `terminal.foreground` 暗 60% |
| `textDimmed` | `terminal.foreground` 暗 45% |
| `primary` | `terminal.blue` 或 `terminal.cyan` |
| `primaryHover` | `primary` 暗 10% |
| `onPrimary` | `terminal.foreground` |
| `focusRing` | `primary` |
| `danger` | `terminal.red` |
| `success` | `terminal.green` |
| `warning` | `terminal.yellow` |
| `link` | `terminal.blue` |
| `accent` | `terminal.magenta` 或 `terminal.cyan` |
| `scrollThumb` | `terminal.foreground` 暗 40% |
| `shadow` | `"rgb(0 0 0 / 0.5)"` |

## 三、实现方案

### 阶段 1: 后端存储层

#### 文件: `src-tauri/src/storage/mod.rs`

1. `SettingsDocKey` 枚举新增 `CustomThemes` 变体
2. `storage_key()` 返回 `"settings/doc/custom-themes"`
3. `legacy_key()` 返回 `None`（新功能，无遗留）

#### 文件: `src-tauri/src/config/settings/theme.rs`（新建）

新增结构体：

```rust
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CustomThemesConfig {
    pub themes: Vec<CustomThemeEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomThemeEntry {
    pub id: String,           // "custom-{uuid}"
    pub name: String,
    pub label: String,
    pub swatch: String,
    pub colors: ThemeColorsSerde,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemeColorsSerde {
    // 完全镜像 TypeScript ThemeColors + TerminalColors
    pub bg: String,
    pub bg_panel: String,
    // ... 所有字段
    pub terminal: TerminalColorsSerde,
}
```

#### 文件: `src-tauri/src/cmd/settings.rs`

新增命令：

```rust
#[tauri::command]
pub fn list_custom_themes() -> AppResult<Vec<CustomThemeEntry>> { ... }

#[tauri::command]
pub fn save_custom_theme(theme: CustomThemeEntry) -> AppResult<String> { ... }

#[tauri::command]
pub fn delete_custom_theme(id: String) -> AppResult<()> { ... }

#[tauri::command]
pub fn import_theme_file(path: String) -> AppResult<CustomThemeEntry> { ... }
```

#### 文件: `src-tauri/src/lib.rs`

注册新命令到 `generate_handler![]`

### 阶段 2: 前端主题加载层

#### 文件: `src/lib/themes.ts`

1. 导出 `ThemeColors` 和 `TerminalColors` 接口（已有）
2. 新增运行时缓存 `customThemes: Theme[]`
3. 新增 `loadCustomThemes(): Promise<Theme[]>` — 调用 `list_custom_themes` 命令
4. 新增 `getAllThemes(): Theme[]` — 返回 `themeList + customThemes`
5. 新增 `getThemeById(id): Theme | undefined` — 从内置+自定义中查找
6. 导出 `convertWindowsTerminalScheme(json): ThemeColors` 转换函数
7. 导出 `convertIterm2Plist(xml): ThemeColors` 转换函数
8. 导出 `inferUiColorsFromTerminal(terminal: TerminalColors): ThemeColors` 推导函数

#### 文件: `src/context/ThemeContext.tsx`

1. 启动时调用 `loadCustomThemes()` 加载自定义主题
2. `themes` 查找改为 `getThemeById(id)`
3. `themeList` 渲染改为 `getAllThemes()`
4. `setTheme` / `setTerminalTheme` 验证改为 `getThemeById(id)` 查找
5. 新增 `reloadThemes()` 方法供导入/删除后刷新

#### 文件: `src/types/global.d.ts`

无需修改 — `appearance.theme` 已经是 `string` 类型，天然支持自定义 ID

### 阶段 3: 前端 UI 层

#### 文件: `src/components/settings/AppearanceTab.tsx`

在主题下拉框旁边新增按钮组：

```
[主题: WindTerm Dark ▼]  [📁 导入]  [✏️ 编辑]  [🗑️ 删除]
```

- **导入按钮**: 打开文件选择对话框 → 支持 `.json` / `.plist` → 自动识别格式 → 转换 → 保存
- **编辑按钮**: 当选中自定义主题时可用，打开编辑器子窗口
- **删除按钮**: 当选中自定义主题时可用，确认后删除

#### 新建: `src/components/settings/ThemeEditor.tsx`

颜色编辑器组件：

- 分两组：UI 颜色 / 终端颜色
- 每个颜色字段：`<input type="color">` + hex 文本框
- 实时预览
- 保存 / 另存为 / 取消

#### 新建: `src/components/settings/ThemeImportDialog.tsx`

导入对话框：

- 文件选择（拖拽 + 点击）
- 格式自动检测（JSON / plist）
- 预览效果
- 确认导入

#### i18n 更新

`src/i18n/locales/en.json` 和 `zh-CN.json` 新增键：

```json
{
  "settings.importTheme": "Import Theme" / "导入主题",
  "settings.editTheme": "Edit Theme" / "编辑主题",
  "settings.deleteTheme": "Delete Theme" / "删除主题",
  "settings.customTheme": "Custom Theme" / "自定义主题",
  "settings.themeImported": "Theme imported successfully" / "主题导入成功",
  "settings.themeDeleted": "Theme deleted" / "主题已删除",
  "settings.themeImportError": "Failed to import theme" / "导入主题失败",
  "settings.confirmDeleteTheme": "Are you sure?" / "确定删除此主题？"
}
```

### 阶段 4: 云同步支持

#### 文件: `src-tauri/src/core/portable_snapshot/`

1. `PortableSnapshot` 结构体新增 `custom_themes: Option<String>` 字段
2. `build_portable_snapshot()` — 包含自定义主题
3. `apply_portable_snapshot()` — 合并自定义主题（按 ID 去重）
4. `hash.rs` — 包含自定义主题到哈希计算

## 四、文件变更清单

### 新建文件

| 文件 | 说明 |
|------|------|
| `src-tauri/src/config/settings/theme.rs` | 自定义主题 Rust 数据结构 + 存储逻辑 |
| `src/components/settings/ThemeEditor.tsx` | 主题颜色编辑器 |
| `src/components/settings/ThemeImportDialog.tsx` | 导入对话框 |

### 修改文件

| 文件 | 改动 |
|------|------|
| `src-tauri/src/storage/mod.rs` | 新增 `SettingsDocKey::CustomThemes` |
| `src-tauri/src/cmd/settings.rs` | 新增 4 个 Tauri 命令 |
| `src-tauri/src/lib.rs` | 注册新命令 |
| `src-tauri/src/config/settings/mod.rs` | 导出 `theme` 模块 |
| `src/lib/themes.ts` | 新增自定义主题加载/转换/推导函数 |
| `src/context/ThemeContext.tsx` | 集成自定义主题到运行时 |
| `src/components/settings/AppearanceTab.tsx` | 新增导入/编辑/删除 UI |
| `src/i18n/locales/en.json` | 新增翻译键 |
| `src/i18n/locales/zh-CN.json` | 新增翻译键 |
| `src-tauri/src/core/portable_snapshot/codec.rs` | 云同步包含自定义主题 |

## 五、实现顺序

1. **后端**: 存储 + 命令（`theme.rs`, `mod.rs`, `settings.rs`, `lib.rs`）
2. **前端核心**: `themes.ts` 转换函数 + `ThemeContext.tsx` 集成
3. **前端 UI**: `AppearanceTab.tsx` 按钮 + `ThemeImportDialog.tsx` + `ThemeEditor.tsx`
4. **i18n**: 翻译键
5. **云同步**: `portable_snapshot` 支持
6. **测试**: Rust 单元测试 + 前端手动测试

## 六、技术风险与对策

| 风险 | 对策 |
|------|------|
| 自定义主题 ID 与内置冲突 | 使用 `custom-` 前缀 |
| 导入格式解析失败 | 前端预检 + 友好错误提示 |
| 颜色值格式不合法 | 后端/前端双重校验 hex 格式 |
| 云同步冲突 | 按 ID 去重，后写入者优先 |
| ThemeContext 性能 | 自定义主题数量通常 <20，无需虚拟化 |
