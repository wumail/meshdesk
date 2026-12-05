# MeshDesk

**MeshDesk** 是一个跨平台多节点 **KVM / 剪贴板同步 / 文件直传 / 远程终端 PTY / 统一审计** 控制平面，支持 **macOS、Windows 和 Linux**。一套键盘与鼠标即可在多台电脑之间无缝跨屏切换控制，并提供跨系统快捷键矩阵映射、自动剪贴板（文本与截图 PNG）同步、点对点 TLS 文件直传、轻量菜单栏控制台与纯后台低内存运行模式。

---

## 核心特性

- **无感跨屏控制 (KVM)**
  - **屏幕边缘穿越**：鼠标移至本机虚拟屏幕外边缘（内置 48px 四角防误触死区）自动切换至拓扑图中对应方向的在线远端主机；回到边缘即平滑回到本机。
  - **全局快捷键秒切**：任意时刻按下 **`Option + 1..9`**（macOS）或 **`Alt + 1..9`**（Windows）直接将焦点切换至对应槽位的在线主机（也可在 Mini 控制台或主界面的拓扑图中拖拽排布屏幕与绑定槽位）。
  - **紧急释放 (Panic)**：随时按下 **`Ctrl + Alt + Shift + Esc`** 立即释放所有远端按住的修饰键/鼠标键、焦点切回本机并暂停 KVM 转发。
- **跨系统快捷键矩阵映射 (`Keymap Studio`)**：自动或自定义 macOS ⌘ / Windows Ctrl 等组合键映射规则，支持按应用前台进程匹配与实时热测试。
- **自动剪贴板双向同步**：复制文本或截图 PNG 后自动监听、去重（Lamport + SHA-256 防回环）并同步至所有在线节点，无需任何手动输入框；支持 **双向同步 / 仅发不收 / 暂停** 三态秒切。
- **点对点 TLS 加密文件直传**：在主界面拖放或直接**将文件拖到 Mini 轻量控制台的任意在线设备卡片上**，即可加密直传并端到端校验 SHA-256；支持一键**打开接收目录 / 在访达或资源管理器中定位文件**。
- **轻量控制台 (Mini) 与后台驻留**：
  - 点击系统托盘图标弹出 **Mini 轻量控制台**（macOS 原生毛玻璃 + 浅/深色自适应，Windows/Linux 磨砂卡片），支持窗口置顶、切换焦点 HUD 浮窗、剪贴板模式秒切、最近剪贴条目一键召回、文件拖拽直传与远程终端快速入口。
  - 关闭主窗口自动销毁重型 WebView、仅保留 Rust 核心后台与系统托盘（支持 **开机静默自启 `--lightweight`** 与单实例唤醒）。
- **休眠唤醒与 Wi-Fi 漫游自愈**：内置心跳/超时检测与指数退避重连，mDNS 发现节点 IP 变化后自动刷新并即时重建加密通道。
- **远程 PTY 终端与自定义任务**：内置 xterm.js 终端直连远端节点与守护任务管理，统一记录可检索的操作审计日志。

---

## 下载安装与首次运行说明

从 [GitHub Releases](https://github.com/wumail/meshdesk/releases) 下载对应平台安装包（或前往 Actions 构建页下载 `meshdesk-macos` / `meshdesk-windows` / `meshdesk-linux-agent`）：

### 1. macOS（`.dmg` / `MeshDesk.app`）

#### ⚠️ 首次打开提示「“MeshDesk.app”已损坏，无法打开」怎么办？
目前 Release 包尚未配置付费 Apple Developer ID 公证证书，通过浏览器下载并拖入 `/Applications` 后会带有系统的 `com.apple.quarantine` 隔离属性，在 Apple Silicon Mac 上会触发 Gatekeeper 拦截提示。执行一次以下命令放行即可（**之后使用应用内自动更新不会再次触发该提示**）：

```bash
xattr -cr /Applications/MeshDesk.app
codesign --force --deep --sign - /Applications/MeshDesk.app
```

#### 辅助功能权限（零重启自动生效）
KVM 键鼠捕获与远端事件注入需要系统「辅助功能」权限：
1. 若左侧边栏底部显示 **「去授权 →」**，直接点击即可自动清理旧版本遗留的无签名权限缓存并弹出 **系统设置 → 隐私与安全性 → 辅助功能** 提示。
2. 勾选 **MeshDesk**（若列表中已有旧版残留且勾选仍无效，再点击一次「去授权 →」即会自动重置后重新登记当前版本）。
3. 后台每 3 秒自动检测权限变化，**授权后无需重启应用**即可立即启用跨屏捕获与注入；未授权前其余功能（查看状态、剪贴板、文件直传、远程终端）仍可正常运行。

---

### 2. Windows（`.msi` / `-setup.exe` / `MeshDesk.exe`）

- **SmartScreen 拦截提示**：由于安装包暂未购买商业 Authenticode 代码签名证书，首次双击时若出现“Windows 已保护你的电脑”，点击 **「更多信息」→「仍要运行」** 即可。
- **防火墙放行**：首次启动弹出 Windows Defender 防火墙提示时，请勾选 **「专用网络」** 并允许通信，确保局域网设备互连与自动发现正常：
  - 控制平面与文件传输：TCP **`29710`**
  - KVM 键鼠输入流：UDP **`29711`**
  - 局域网广播发现：UDP **`29712`** 与 mDNS UDP **`5353`**
  > MeshDesk 会自动过滤 Clash/Mihomo Fake-IP TUN (`198.18.x.x`)、Docker/WSL (`172.18.x.x`) 等虚拟网卡，仅使用真实物理局域网 IPv4 进行广播与互连。
- **控制管理员窗口（UAC）**：Windows 安全策略不允许普通权限进程向管理员权限窗口（如任务管理器、以管理员运行的终端、UAC 弹窗）注入键鼠输入。可直接点击左下角 **「提权重启 →」**，或右键 MeshDesk **「以管理员身份运行」**（支持自动接管已运行中的普通实例）。

---

### 3. Linux（无头节点 `meshdesk-agent`）

无桌面环境或只需作为被控端 / 终端 / 文件节点的 Linux 主机，可直接运行预编译的 `meshdesk-agent`：

```bash
# 查看所有参数
./meshdesk-agent --help

# 作为首台机器发起配对
./meshdesk-agent --name linux-box --pair

# 加入已有主机的 Mesh 网络
./meshdesk-agent --name gpu-server --join 192.168.1.10:29710 --code 123456
```

常用参数：`--name <名称>`、`--data-dir <数据目录>`、`--control-port <PORT>`（默认 `29710`）、`--input-port <PORT>`（默认 `29711`）。

---

## 快速上手指南

1. **局域网发现与安全配对**
   - 所有节点处于同一局域网时，左侧边栏 **「局域网发现」** 会通过物理网卡绑定的 mDNS (`_meshdesk._tcp`) 与 UDP 局域网广播 (`29712`) 双通道自动列出附近在线设备（自动跳过 Clash TUN / WSL 等虚拟网卡）。
   - 在主控端或被控端点击 **「配对」** 生成 6 位一次性配对码，在另一端输入 IP / 端口与配对码即可完成基于 TLS 指纹钉扎的双向信任配对。
2. **排布屏幕拓扑与快捷键槽位**
   - 进入 **拓扑视图 (`Cmd/Ctrl + 1`)**，拖拽屏幕卡片设置相邻边缘方向（上下左右对齐）。
   - 为每台设备分配快捷键槽位 **`1–9`** 后，无论鼠标当前停在何处，按下 `Option + 数字`（macOS）或 `Alt + 数字`（Windows）即可直接切换焦点。
3. **跨屏操作与防卡死保护**
   - 开启顶部 **KVM 开关**（或托盘菜单中的 **「开启键鼠跨屏」**），将鼠标移向配置的屏幕边缘（避开四角 48px 防误触区）即可进入远端机器；切屏时屏幕底部会短暂浮现透明状态胶囊（HUD），可在托盘菜单 **「偏好设置 → 切屏浮动提示」** 中开关。
   - 任何时候需要立刻收回控制权，按 **`Ctrl + Alt + Shift + Esc`** 触发 Panic。
4. **剪贴板同步与文件直传**
   - 默认处于 **「双向」** 自动同步模式：在任意一台信任节点复制文本或图片（`Cmd+C` / `Ctrl+C`），其余在线节点会自动同步。
   - **快捷直传**：直接从访达/桌面拖文件到 **Mini 控制台** 里某个在线远端设备卡片上松手即可发送；也可在主界面 **「剪贴板与传输」(`Cmd/Ctrl + 3`)** 中批量管理接收文件、校验哈希并一键打开接收目录。
5. **开机自启与后台轻量模式**
   - 可在 **Mini 控制台右上角火箭按钮**、**主界面右下角状态栏** 或 **右键托盘菜单 → 偏好设置** 一键开关 **「开机静默自启」**（以 `--lightweight` 参数直接启动到系统托盘，零弹窗打扰）。
   - 主界面状态栏与托盘菜单也支持开关 **「关闭窗口转轻量模式」**。

---

## 内存占用说明

MeshDesk 在桌面端展示的是系统真实 **物理内存占用（macOS `phys_footprint` / Windows & Linux RSS）**：

| 运行形态 | 典型内存占用 | 说明 |
| --- | --- | --- |
| 纯后台守护 (`meshdesk-agent` 或桌面端 `--lightweight` 静默自启，未打开过任何窗口) | ~20–30 MB | 不加载任何 WebKit / WebView 引擎，仅运行 Rust 网络/KVM/剪贴板核心 |
| 打开过完整控制台或 Mini 弹窗后收起 | ~70–100 MB (macOS) | 销毁窗口会立刻释放页面 DOM、`Canvas` 与缓存截图并触发 `malloc_zone_pressure_relief`；macOS 会保留已载入的 AppKit / WebKit 共享框架基线，因此高于 Linux 纯 Rust 进程属系统正常行为 |
| 完整主控制台开启中 | ~140–220 MB | 包含 5 个完整功能视图与 xterm.js 终端实例 |

---

## 常用快捷键一览

| 快捷键 | 作用 |
| --- | --- |
| `Option + 1..9` / `Alt + 1..9` | 全局快速切换 KVM 焦点至对应槽位设备 |
| `Ctrl + Alt + Shift + Esc` | 全局 Panic 紧急释放全部按键并切回本机 |
| `Cmd/Ctrl + Shift + M` | 显示 / 隐藏轻量控制台 (Mini) |
| `Cmd/Ctrl + K` | 打开主界面命令面板 |
| `Cmd/Ctrl + 1..5` | 切换拓扑 / 按键矩阵 / 剪贴板传输 / 终端 / 审计视图 |
| `Cmd/Ctrl + ,` | 从托盘菜单打开完整控制面板 |
| `Cmd/Ctrl + Q` | 彻底退出 MeshDesk |

---

## 本地开发与 CI 架构

| 层级 | 说明 |
| --- | --- |
| `src-tauri/` | Tauri v2 桌面外壳、原生系统托盘、Mini / HUD 毛玻璃浮窗、自启/单实例管理与全部 IPC 接口 |
| `frontend/` | React + TypeScript + Vite + Tailwind + xterm.js 前端界面（`npm --prefix frontend run dev` 使用内置 Mock 运行在浏览器中） |
| `crates/meshdesk-core` | 固定指纹 TLS 控制平面（TCP `29710`）、自动重连、剪贴板防回环同步、分块文件传输、PTY 会话、审计与 mDNS 发现 |
| `crates/meshdesk-input` | 多屏拓扑路由与边缘穿越、四角防误触死区、键位矩阵重映射、防卡键保护、macOS/Windows 原生捕获与注入 |
| `crates/meshdesk-proto` | 前后端及节点间共享的协议与状态快照结构（契约见 [`IPC_CONTRACT.md`](IPC_CONTRACT.md)） |
| `crates/meshdesk-agent` | 面向 Linux / 服务器或无 UI 节点的纯后台命令行守护进程 |

### 本地开发命令

前置条件：Rust stable、Node.js 22+（使用 **`npm`**）、macOS 13+ + Xcode Command Line Tools（或 Windows 10/11 + MSVC + WebView2）。

```bash
# 运行全部 Rust 单元测试与集成测试
cargo test --workspace

# 安装并构建前端
npm --prefix frontend ci
npm --prefix frontend run build

# 浏览器 Mock 调试前端
npm --prefix frontend run dev

# 启动完整 Tauri 桌面开发模式
npx --yes @tauri-apps/cli@^2 dev

# 构建桌面安装包与 headless agent
npx --yes @tauri-apps/cli@^2 build
cargo build --release -p meshdesk-agent
```

### CI 与签名说明

[`.github/workflows/build.yml`](.github/workflows/build.yml) 会在每次推送 `v*` 版本标签或手动触发 `workflow_dispatch` 时运行：
1. **Windows / macOS**：`npm ci`、`npm run build`、`cargo test --workspace`、`tauri build` 与 `meshdesk-agent`。若仓库配置了 `TAURI_SIGNING_PRIVATE_KEY` Secret，将生成带 Minisign 签名的自动更新产物及 `latest.json`。
2. **macOS 公证扩展（可选）**：如后续配置了 Apple 开发者账号 Secret（`APPLE_CERTIFICATE`、`APPLE_CERTIFICATE_PASSWORD`、`APPLE_SIGNING_IDENTITY`、`APPLE_ID`、`APPLE_PASSWORD`、`APPLE_TEAM_ID`），CI 将自动执行正式 Developer ID 签名与公证。
3. **Linux**：编译静态/发布版无头 `meshdesk-agent` 并运行全量测试。
