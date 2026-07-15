# NyaTerm 编译打包指南

本文档记录了在 Linux 环境下编译 NyaTerm 二进制文件的完整流程，包括 Linux 原生构建和 Windows 交叉编译。

## 前置环境

### 1. Rust 工具链

```bash
# 安装 Rust（如尚未安装）
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# 确认版本
rustc --version   # 需要 1.75+
cargo --version
```

### 2. pnpm（前端依赖）

```bash
# 通过 corepack 安装（推荐，随 Node.js 附带）
corepack enable
corepack prepare pnpm@latest --activate

# 或手动安装
curl -fsSL https://get.pnpm.io/install.sh | sh -

# 确认
pnpm --version
```

### 3. 系统依赖（Linux 构建）

```bash
# Ubuntu / Debian
sudo apt install -y \
  build-essential \
  pkg-config \
  libssl-dev \
  libwebkit2gtk-4.1-dev \
  libgtk-3-dev \
  libayatana-appindicator3-dev \
  librsvg2-dev \
  libxdo-dev

# Fedora
sudo dnf install -y \
  gcc-c++ \
  pkgconfig \
  openssl-devel \
  webkit2gtk4.1-devel \
  gtk3-devel \
  libappindicator-gtk3-devel \
  librsvg2-devel \
  libxdo-devel
```

### 4. Windows 交叉编译工具链

```bash
# 安装 cargo-xwin（用于 Windows MSVC 交叉编译）
cargo install cargo-xwin

# 下载 xwin 工具（用于获取 Windows SDK 头文件和库）
mkdir -p /tmp/xwin-bin
# 从 https://github.com/Jake-Shadle/xwin/releases 下载最新版
# 放置到 /tmp/xwin-bin/xwin

# 初始化 xwin 缓存（首次需要，会下载 Windows SDK）
XWIN_CACHE_DIR=/tmp/xwin-cache xwin --accept-license splat \
  --output /tmp/xwin-cache/splat

# 添加 Windows MSVC target
rustup target add x86_64-pc-windows-msvc
```

## 构建步骤

### 第一步：安装前端依赖

```bash
cd /home/cxl/Workspace/rust/git/repos/nyaterm
pnpm install
```

### 第二步：构建前端

```bash
pnpm build
```

这会运行 `tsc` + Vite 构建，输出到 `dist/` 目录。

### 第三步：构建 Linux 二进制

```bash
# 设置 PATH（确保 cargo、pnpm 等可用）
export PATH="$HOME/.local/share/pnpm:$HOME/.local/share/pnpm/bin:$HOME/.cargo/bin:$PATH"

# Release 构建（启用 Tauri custom-protocol）
cargo build --release \
  --manifest-path src-tauri/Cargo.toml \
  --features "tauri/custom-protocol"

# 复制到 release 目录
cp src-tauri/target/release/nyaterm release/nyaterm-linux
```

**构建时间**：约 3-5 分钟（取决于 CPU）。

**产物**：`release/nyaterm-linux`（约 35MB ELF 二进制）

### 第四步：构建 Windows 二进制（交叉编译）

```bash
# 设置 PATH（包含 xwin 工具）
export PATH="/tmp/xwin-bin:$HOME/.local/share/pnpm:$HOME/.local/share/pnpm/bin:$HOME/.cargo/bin:$PATH"

# 使用 cargo-xwin 交叉编译
XWIN_CACHE_DIR=/tmp/xwin-cache cargo xwin build --release \
  --manifest-path src-tauri/Cargo.toml \
  --features "tauri/custom-protocol" \
  --target x86_64-pc-windows-msvc

# 复制到 release 目录
cp src-tauri/target/x86_64-pc-windows-msvc/release/nyaterm.exe release/nyaterm-windows.exe
```

**构建时间**：约 3-5 分钟。

**产物**：`release/nyaterm-windows.exe`（约 29MB PE 二进制）

> **注意**：Windows 版需要目标机器安装 [WebView2 Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/)。

## 一键构建脚本

以下脚本同时构建 Linux 和 Windows 二进制：

```bash
#!/bin/bash
set -e

PROJECT_DIR="/home/cxl/Workspace/rust/git/repos/nyaterm"
cd "$PROJECT_DIR"

# 前端构建
export PATH="$HOME/.local/share/pnpm:$HOME/.local/share/pnpm/bin:$HOME/.cargo/bin:$PATH"
echo "=== Installing frontend dependencies ==="
pnpm install
echo "=== Building frontend ==="
pnpm build

# Linux 构建
echo "=== Building Linux binary ==="
cargo build --release \
  --manifest-path src-tauri/Cargo.toml \
  --features "tauri/custom-protocol"
mkdir -p release
rm -f release/nyaterm-linux
cp src-tauri/target/release/nyaterm release/nyaterm-linux
echo "=== Linux binary: release/nyaterm-linux ==="

# Windows 交叉编译
echo "=== Building Windows binary ==="
export PATH="/tmp/xwin-bin:$PATH"
XWIN_CACHE_DIR=/tmp/xwin-cache cargo xwin build --release \
  --manifest-path src-tauri/Cargo.toml \
  --features "tauri/custom-protocol" \
  --target x86_64-pc-windows-msvc
rm -f release/nyaterm-windows.exe
cp src-tauri/target/x86_64-pc-windows-msvc/release/nyaterm.exe release/nyaterm-windows.exe
echo "=== Windows binary: release/nyaterm-windows.exe ==="

echo ""
echo "=== Build complete ==="
ls -lh release/nyaterm-linux release/nyaterm-windows.exe
```

## 常见问题

### Q: 构建时报 `Text file busy` 无法复制文件？

旧进程仍在运行，先终止再复制：
```bash
# 查找并终止旧进程
pkill -f nyaterm-linux || true
# 等待 1 秒后重试
sleep 1 && cp src-tauri/target/release/nyaterm release/nyaterm-linux
```

### Q: Windows 构建报找不到 xwin？

确保 `xwin` 二进制已下载到 `/tmp/xwin-bin/`，且缓存已初始化：
```bash
ls /tmp/xwin-bin/xwin    # 确认 xwin 存在
ls /tmp/xwin-cache/splat # 确认 SDK 已拆包
```

### Q: 构建很慢？

首次构建需要编译所有依赖，后续增量构建会快很多。如果只改了 Rust 代码没改前端，可以跳过 `pnpm build`。如果只改了单个文件，`cargo build` 会只重编译受影响的部分。

### Q: Linux 上运行报 XCB 崩溃？

如果通过 SSH X11 Forwarding 运行，需要设置环境变量：
```bash
WEBKIT_DISABLE_COMPOSITING_MODE=1 \
WEBKIT_DISABLE_DMABUF_RENDERER=1 \
LIBGL_ALWAYS_SOFTWARE=1 \
GDK_BACKEND=x11 \
./nyaterm-linux
```

### Q: Windows 上双击无反应？

确保系统已安装 [WebView2 Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/)。Windows Server 需要通过 Server Manager 安装桌面体验功能。

## 构建产物说明

| 文件 | 平台 | 大小 | 说明 |
|------|------|------|------|
| `release/nyaterm-linux` | Linux x86_64 | ~35MB | ELF 二进制，无需额外依赖（除系统 WebView） |
| `release/nyaterm-windows.exe` | Windows x86_64 | ~29MB | PE 二进制，需要 WebView2 Runtime |

两个二进制都是独立可执行文件，不需要安装，直接双击/运行即可。

## Git 提交规范

提交构建相关代码时，使用 Conventional Commits 格式：

```
fix(ssh): fix race condition and exec cache check
feat(zellij): use official logo icon
chore: restore vendored russh feature flags
```

提交者信息：
```bash
git commit --author="m00nLi <registerlogin@qq.com>" -m "commit message"
```
