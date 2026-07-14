# SSH Exec Channel 探测重连（Probe-then-Reconnect）方案总结

## 问题背景

NyaTerm 连接 SSH 服务器时需要打开一个 exec channel 来检测远程 shell 类型（bash/zsh/fish），
以便注入 OSC 7 跟踪脚本（用于 SFTP 文件浏览器跟随终端目录）。

某些非标准 SSH 服务器（如 CLOUDBILITY-4.14）在第二个 channel 被打开时会**直接关闭 TCP 连接**，
违反 RFC 4254 §5.1（应返回 `CHANNEL_OPEN_CONFIRMATION` 或 `CHANNEL_OPEN_FAILURE`），
导致 russh 收到 `UnexpectedEof`，整个 SSH transport 断开，终端随之死亡。

## 方案演进

### 第一阶段：白名单策略（过渡方案）

```rust
let supports_exec = server_version.contains("openssh");
```

- ✅ 安全简单，已验证可用
- ❌ 过度保守：Dropbear、libssh 等合规服务器也被禁用，永久丢失 OSC 7
- ❌ 依赖版本字符串匹配，不可扩展

### 第二阶段：探测后重连（最终方案）

纯运行时行为检测，不依赖版本字符串：

```
1. SSH 认证完成
2. 检查缓存（host:port → 是否支持 exec）
   ├─ 已知不支持 → 直接开 shell，跳过探测
   ├─ 已知支持 / 未知 → 尝试打开 exec channel（3s 超时）
   │   ├─ Ok(Some(shell)) → 传输确认存活 → 复用连接 → 开 shell + OSC 7
   │   ├─ Ok(None)        → 传输状态未知 → 尝试开 shell channel
   │   │                     ├─ 成功 → 传输活着（如 JumpServer）
   │   │                     └─ 失败 → 传输已死（如 CLOUDBILITY）
   │   │                              → 缓存"不支持" → 重连 → 开 shell（无 OSC 7）
   │   └─ Err(())         → 探测超时 → 缓存"不支持" → 重连 → 开 shell（无 OSC 7）
   └─ shell integration = Off → 跳过探测
3. 缓存结果（按 host:port），后续连接直接跳过探测
```

## 关键设计

### 1. 进程级缓存

```rust
static EXEC_SUPPORT_CACHE: LazyLock<RwLock<HashMap<String, bool>>> = ...;
```

- 按 `host:port` 缓存探测结果
- 进程生命周期内有效，退出后清除
- 同一服务器重复连接时直接跳过探测

### 2. 三种探测结果的处理

| 探测结果 | 含义 | 处理 |
|---------|------|------|
| `Ok(Some(shell))` | exec 成功且收到数据 → 传输确认存活 | 缓存"支持"，复用连接 |
| `Ok(None)` | exec 返回空 → 传输状态不明 | 尝试开 shell，失败则重连 |
| `Err(())` | 探测超时 → 传输可能已死 | 缓存"不支持"，重连 |

`Ok(None)` 的歧义是核心难点：
- **JumpServer/koko**：exec channel 能打开但 shell 是自定义的，返回空 → 传输活着
- **CLOUDBILITY-4.14**：exec channel 打开后服务器关闭 TCP → 传输已死

通过"先尝试开 shell channel，失败则重连"解决歧义。

### 3. 重连凭据复用

重连时复用 `SshConfig` 中已解析好的凭据（密码/密钥），
用户无需重新输入密码，重连过程对用户透明。

### 4. 多路复用会话

复用已有连接的会话（`create_multiplexed_ssh_session`）直接调用 `detect_shell_type`，
因为该连接已经验证过支持多 channel。

## 用户体验

| 服务器类型 | 首次连接 | 后续连接 | OSC 7 |
|-----------|---------|---------|-------|
| OpenSSH | 零额外开销 | 零额外开销 | ✅ 可用 |
| Dropbear / libssh | 零额外开销 | 零额外开销 | ✅ 可用 |
| CLOUDBILITY-4.14 | ~1-2s（探测→重连） | 零额外开销（缓存命中） | ❌ 不可用 |
| JumpServer | 零额外开销 | 零额外开销 | ❌ 不可用（无 shell 输出） |

## 代码变更

### `session.rs`

- 新增 `EXEC_SUPPORT_CACHE`：进程级缓存
- 新增 `probe_exec_channel()`：探测函数（3s 超时）
- 重构 `create_ssh_session_inner()`：探测→重连逻辑
- 重连路径：`open_shell_channel` 失败后自动重连

### `io.rs`

- `open_shell_channel()` 签名变更：`supports_exec: bool` → `detected_shell: Option<ShellKind>`
- 不再内部调用 `detect_shell_type`，由调用方预先探测
- `detect_shell_type` 改为 `pub(super)`

### `client.rs`

- 移除 `supports_exec` 日志字段（不再需要版本字符串判断）

## 对比白名单方案

| 维度 | 白名单 | 探测重连 |
|------|--------|---------|
| 正确性 | 依赖版本字符串 | 纯行为检测 |
| OpenSSH | ✅ 零开销 | ✅ 零开销 |
| Dropbear 等合规服务器 | ❌ 丢失 OSC 7 | ✅ 获得 OSC 7 |
| CLOUDBILITY | ✅ 安全跳过 | ✅ 安全重连 |
| 新合规服务器 | ❌ 需手动加白名单 | ✅ 自动工作 |
| 新不合规服务器 | ✅ 安全跳过 | ✅ 自动重连 |
| 代码复杂度 | 低 | 中 |

## 测试验证

- ✅ OpenSSH (port 22)：零开销，OSC 7 正常工作
- ✅ CLOUDBILITY-4.14 (port 8022)：首次 ~1-2s 延迟（探测→重连），后续缓存命中零延迟
- ✅ Linux + Windows 二进制均已验证
