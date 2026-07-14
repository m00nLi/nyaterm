# SSH Exec Channel 策略分析与优化方案

## 背景

NyaTerm 在连接 SSH 服务器时，需要打开一个 exec channel 来检测远程 shell 类型（bash/zsh/fish），
以便注入 OSC 7 跟踪脚本（用于 SFTP 文件浏览器跟随终端目录）。

**问题**：某些非标准 SSH 服务器（如 CLOUDBILITY-4.14）在第二个 channel 被打开时会直接关闭 TCP 连接，
违反 RFC 4254 §5.1（应返回 `CHANNEL_OPEN_CONFIRMATION` 或 `CHANNEL_OPEN_FAILURE`），
导致 russh 收到 `UnexpectedEof`，整个 SSH transport 断开，终端随之死亡。

## 当前策略：白名单（OpenSSH only）

```rust
let supports_exec = server_version.contains("openssh");
```

### 优点
- ✅ **安全** — 不会触发任何非标准服务器的 bug
- ✅ **简单** — 一行代码，零额外开销
- ✅ **已验证** — 用户确认 OpenSSH (port 22) 和 CLOUDBILITY (port 8022) 均工作正常

### 缺点
- ❌ **过度保守** — Dropbear（支持 1000 个 channel）、libssh、Tectia、Bitvise 等合规服务器也被禁用
- ❌ **依赖版本字符串匹配** — 脆弱，新服务器或 fork 可能不匹配
- ❌ **不可扩展** — 每出现一个新合规服务器就需手动加白名单
- ❌ **用户体验** — 非 OpenSSH 用户永久失去 CWD 跟踪 / OSC 7 功能

## 更好的方案分析

### 方案 A：探测后重连（Probe-then-Reconnect）⭐ 推荐

**原理**：先探测 exec channel 是否可用，失败则重连并跳过 exec。

```
1. SSH 认证完成
2. 尝试打开 exec channel（3s 超时）
   ├─ 成功 → 检测 shell 类型 → 关闭 exec channel → 打开 shell channel → 注入 OSC 7
   └─ 失败/传输死亡 → 重新建立 SSH 连接 → 仅打开 shell channel（无 OSC 7）
3. 缓存结果（按 host:port），后续连接直接跳过探测
```

| 维度 | 评价 |
|------|------|
| 正确性 | ✅ 纯行为检测，不依赖版本字符串 |
| 兼容性 | ✅ 所有合规服务器都能获得 OSC 7 |
| 性能 | ✅ OpenSSH/Dropbear 等合规服务器零额外开销 |
| 劣势 | ⚠️ 不合规服务器（CLOUDBILITY）需双倍连接时间（~1-2s） |
| 复杂度 | ⚠️ 需要干净的错误处理和重连逻辑 |
| 风险 | ⚠️ 密码认证需要重新输入（除非缓存凭据） |

**凭据缓存**：SshConfig 在认证后已包含解析好的凭据，重连时可复用，无需用户重新输入密码。

**结果缓存**：探测结果可按 `host:port` 缓存在内存中，同一服务器重连时直接跳过探测。

### 方案 B：独立辅助连接

**原理**：shell channel 和 exec channel 分别在两个独立的 SSH 连接上。

```
1. 主连接：打开 shell channel（终端立即可用）
2. 辅助连接：打开 exec channel → 检测 shell 类型
3. 在主连接的 shell channel 上注入 OSC 7
4. 关闭辅助连接
```

| 维度 | 评价 |
|------|------|
| 正确性 | ✅ shell 传输永远不会被 exec 影响 |
| 兼容性 | ✅ 所有服务器都能获得 OSC 7 |
| 性能 | ❌ 每个会话都增加一次完整 SSH 连接（~300ms+） |
| 劣势 | ❌ ProxyJump 场景下开销翻倍 |
| 复杂度 | ❌ 需要管理辅助连接生命周期 |

### 方案 C：Shell Channel 内检测（无 exec）

**原理**：通过 shell channel 本身发送检测命令，不打开 exec channel。

```
1. 打开 shell channel
2. 发送检测命令：printf '\033]1337;ShellDetect;%s\033\\' "$SHELL"
3. 在 IO loop 中解析响应
4. 注入对应的 OSC 7 脚本
```

| 维度 | 评价 |
|------|------|
| 正确性 | ⚠️ 依赖 shell 行为，可能误判 |
| 性能 | ✅ 无额外连接 |
| 劣势 | ❌ 污染终端输出，不同 shell 兼容性差 |
| 复杂度 | ❌ 需要处理各种 shell 的边缘情况 |

### 方案 D：黑名单（CLOUDBILITY only）

**原理**：默认开启 exec，仅黑名单已知有问题的服务器。

| 维度 | 评价 |
|------|------|
| 兼容性 | ✅ 大多数服务器获得 OSC 7 |
| 风险 | ❌ 每个新的不合规服务器都会导致崩溃，直到被加入黑名单 |
| 安全性 | ❌ 不可接受 — 用户遇到新服务器时会断连 |

## 推荐方案：A（探测后重连）

### 理由

1. **零开销**：90%+ 的服务器（OpenSSH）无任何额外开销
2. **普适性**：Dropbear 等合规服务器也能获得 OSC 7
3. **自愈性**：新的不合规服务器自动处理，无需更新代码
4. **仅惩罚坏服务器**：只有 CLOUDBILITY 等不合规服务器需要重连，且 ~1-2s 延迟可接受

### 实现要点

```
create_ssh_session_inner:
  1. 认证完成
  2. 检查缓存：该 host:port 是否已知不支持 exec？
     ├─ 已知不支持 → 直接打开 shell channel（无 OSC 7）
     └─ 未知/已知支持 → 尝试探测：
        a. 打开 exec channel（3s 超时）
        b. 成功 → detect_shell_type → 关闭 exec → 缓存"支持"
        c. 失败/传输死亡 → 缓存"不支持" → 重新认证 → 打开 shell（无 OSC 7）
  3. 打开 shell channel
  4. 如有检测结果 → 注入 OSC 7
```

### 缓存策略

```rust
// 进程级缓存，按 host:port 记忆
// key: "192.168.1.100:8022"
// value: ExecSupport { Supported, Unsupported }
// 生命周期：进程退出后清除
static EXEC_SUPPORT_CACHE: Lazy<RwLock<HashMap<String, ExecSupport>>> = ...;
```

### 风险控制

- 探测超时：3s（足够慢速服务器响应）
- 重连失败处理：如果重连也失败，返回错误（与当前行为一致）
- 密码认证：SshConfig 中已包含凭据，无需重新输入
- 日志：清晰记录"探测失败，正在重连"

## 总结对比

| 方案 | 安全性 | 兼容性 | 性能 | 复杂度 | 推荐 |
|------|--------|--------|------|--------|------|
| 当前白名单 | ⭐⭐⭐ | ⭐ | ⭐⭐⭐ | ⭐⭐⭐ | 过渡方案 |
| A 探测重连 | ⭐⭐⭐ | ⭐⭐⭐ | ⭐⭐ | ⭐⭐ | ✅ **推荐** |
| B 独立连接 | ⭐⭐⭐ | ⭐⭐⭐ | ⭐ | ⭐ | 备选 |
| C Shell检测 | ⭐⭐ | ⭐⭐ | ⭐⭐⭐ | ⭐ | 不推荐 |
| D 黑名单 | ⭐ | ⭐⭐⭐ | ⭐⭐⭐ | ⭐⭐⭐ | 不推荐 |
