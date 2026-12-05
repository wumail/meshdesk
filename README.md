# MeshDesk

MeshDesk is a multi-node KVM / clipboard / terminal control plane for macOS, Windows, and Linux.
It lets one keyboard and mouse drive several machines, remaps shortcuts across operating
systems, syncs clipboards, transfers files, and gives you a remote PTY plus an audit trail.

MeshDesk 是一个多节点 KVM / 剪贴板 / 终端控制平台，支持 macOS、Windows 和 Linux。
一套键鼠即可跨屏控制多台机器，并提供跨系统快捷键矩阵、剪贴板同步、文件传输、
远程 PTY 和统一审计。

## Architecture / 架构

| Layer | Components |
| --- | --- |
| Desktop shell | `src-tauri/` — Tauri v2 app, tray menu, all 27 IPC commands, event bridge |
| Frontend | `frontend/` — React + Vite + xterm UI (`npm run dev` uses a mock backend in a browser) |
| Core runtime | `crates/meshdesk-core` — TLS control plane (TCP `29710`), clipboard, transfers, PTY, audit, telemetry, mDNS `_meshdesk._tcp` |
| Input plane | `crates/meshdesk-input` — topology router, remap matrix, stuck-key guard, native capture/injection |
| Protocol | `crates/meshdesk-proto` — frozen serde wire/IPC structs shared by frontend types and Rust |
| Headless agent | `crates/meshdesk-agent` — daemon for Linux/Windows/macOS nodes without the desktop UI |

Control traffic is framed over pinned TLS; input events travel as UDP datagrams on `29711`.
The frontend contract is documented in [`IPC_CONTRACT.md`](IPC_CONTRACT.md).

## Local development on macOS / macOS 本地开发

Prerequisites: macOS 13+, Xcode Command Line Tools, Rust stable, Node.js 22+.

```bash
cargo test --workspace
npm --prefix frontend ci
npm --prefix frontend run dev        # browser UI with mock backend
npx --yes @tauri-apps/cli@^2 dev     # full desktop app (Tauri dev server on :1420)
```

To build bundles locally:

```bash
npx --yes @tauri-apps/cli@^2 build
cargo build --release -p meshdesk-agent
```

### macOS Accessibility / 辅助功能权限

KVM capture and injection require Accessibility permission:

1. Open **System Settings → Privacy & Security → Accessibility**.
2. Add **MeshDesk** (or your terminal when running `tauri dev`) and enable it.
3. Quit and relaunch MeshDesk after granting permission.

KVM 键鼠捕获与注入需要「系统设置 → 隐私与安全性 → 辅助功能」权限；授权后请重启应用。
未授权时界面仍可运行，但本机捕获/注入不可用。

### Windows Administrator / Windows 管理员权限

Run MeshDesk **as Administrator** to control elevated windows (UAC prompts, admin apps).
A non-elevated instance cannot inject input into higher-integrity processes.

如需控制 UAC 提权窗口或管理员程序，请右键以「以管理员身份运行」启动 MeshDesk。

## Download / 下载安装

- **GitHub Releases**：打上 `v*` 标签后，CI 会发布 `.msi`、`-setup.exe`（NSIS）、
  `MeshDesk.exe`、macOS `.dmg` / `.app` 以及各平台 `meshdesk-agent`。
- **GitHub Actions**：每次 `main` 推送或手动 `workflow_dispatch` 都会生成
  `meshdesk-windows` / `meshdesk-macos` / `meshdesk-linux-agent` 构建产物，可在
  run 页面下载。
- 下载 Windows 的 `.exe` 或 `.msi` 后直接安装/运行；macOS 打开 `.dmg` 拖入
  Applications。

## Panic hotkey / 紧急释放

Press **`Ctrl + Alt + Shift + Esc`** at any time to release every held key and mouse
button, focus the local machine, and disable KVM forwarding. The tray menu also exposes
**紧急释放控制 (Panic)** and **切换键鼠跨屏 (KVM)**.

按下 `Ctrl + Alt + Shift + Esc` 会立即释放所有按键/鼠标按钮、切回本机并关闭跨屏转发；
托盘菜单同样提供紧急释放与 KVM 开关。

## CI / 持续集成

`.github/workflows/build.yml` runs Rust tests, `npm ci`, Tauri bundles on Windows and
macOS, and a headless agent build on Linux. Tagged `v*` builds publish a GitHub Release.
