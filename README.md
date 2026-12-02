<p align="center">
  <img src="crates/vela-desktop/icons/icon.png" width="96" height="96" alt="VelaChat Logo" />
</p>

<h1 align="center">VelaChat</h1>

<p align="center">
  开源、本地优先（Local-First）的桌面即时通讯客户端，原生融合 <strong>Iroh 去中心化 P2P 通讯</strong> 与标准 <strong>OneBot v11 机器人协议</strong>。
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache--2.0-1D9BF0.svg" alt="License" /></a>
  <img src="https://img.shields.io/badge/Rust-2024%20Edition-orange.svg" alt="Rust" />
  <img src="https://img.shields.io/badge/Tauri-v2-24C8DB.svg" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/React-19-61DAFB.svg" alt="React 19" />
</p>

---

## 项目简介

VelaChat 是一款采用 **Rust + Tauri v2 + React 19** 构建的现代化桌面即时通讯软件。所有聊天记录、媒体缓存与身份密钥均优先持久化于本地设备，无需依赖开发者托管的中心化服务器；同时提供完整的去中心化点对点联机能力与标准 OneBot v11 协议接入能力，适用于个人日常点对点加密通讯、小团队去中心化群聊以及各类开源 AI / 自动化机器人的桌面交互与调试。

## 核心特性

### 去中心化 P2P 通讯与同步
- **好友码与对称 1v1 私聊**：基于本地 Ed25519 身份生成可分享的 `vela-peer1:` 好友码，支持联系人管理、备注编辑与端到端对称私聊通道。
- **P2P 群聊与断线追赶**：通过 `vela1:` 邀请口令快速加入基于 Iroh Gossip 的去中心化群组；后加入或重连节点自动追赶历史消息、群资料、多条公告、精华消息集合与全员禁言状态。
- **实时状态感知**：支持在线 / 忙碌 / 离开状态同步、实时“正在输入中…”提示与自定义中继节点配置。

### 完整的即时通讯交互体验
- **富文本与多媒体消息**：支持图片（含灯箱缩放）、视频气泡、文件收发、浏览器原生 `MediaRecorder` 语音录制与 Markdown / 代码块高亮渲染。
- **消息管理**：支持已发送消息编辑（同步更新全文索引与 P2P 远端）、撤回、引用回复、表情回应、戳一戳、失败消息一键重发，以及多选逐条/合并转发。
- **群组治理体系**：支持群主/管理员权限、多条群公告与单条置顶、精华消息、全员禁言与单人禁言、成员名片与角色管理。
- **本地存储与全文检索**：基于 SQLite WAL + FTS5 实现高性能本地消息持久化与全局历史检索，配合内容寻址 Blob 缓存与 LRU 自动清理策略。

### 原生桌面体验与应用更新
- **跨平台桌面集成**：支持 **Windows、macOS（Apple Silicon / Intel）与 Linux（x64 / ARM64）**，内置单实例互斥唤醒、系统托盘菜单与未读角标、系统原生通知、柔和提示音、开机自启与静默驻留。
- **应用内更新**：对接 GitHub Releases，支持按操作系统与 CPU 架构自动匹配安装包（含 macOS Universal 与 Windows ARM64 兼容回退）、后台静默检查、更新说明预览、流式进度下载、SHA-256 完整性校验与一键安装引导。
- **无界面守护端（`vela-headless`）**：提供轻量级命令行节点（支持 Linux x64 / ARM64），可部署于云服务器或树莓派保持群组同步与机器人常在线。

---

## 平台与架构支持矩阵

| 操作系统 | CPU 架构 | 发布格式 | 说明 |
|---|---|---|---|
| **Windows 10/11** | `x86_64` | NSIS (`.exe`) / MSI (`.msi`) | 完整支持 WinRT 可点击通知、Win11 主题同步、单实例与开机自启 |
| **Windows 11 ARM** | `aarch64` | 兼容 `x64` 安装包 | 通过 Windows Prism 无缝运行，应用内更新自动兼容回退 |
| **macOS 10.15+** | `aarch64` (Apple Silicon) / `x86_64` (Intel) | `.dmg` | 适配 macOS 标题栏与 `Cmd` 快捷键、LaunchAgent 自启与 Unix Socket 单实例 |
| **Linux** | `x86_64` / `aarch64` (ARM64) | `.AppImage` / `.deb` / `.rpm` + `vela-headless` | 支持 XDG autostart、Unix Socket 单实例与 ARM64 树莓派/服务器部署 |

### 开放机器人协议（OneBot v11）
- 原生实现标准 **OneBot v11** 协议网关，支持反向 WebSocket、正向 WebSocket 与 HTTP 上报模式，内置多实例管理、流式消息输出、循环防护路由、本地媒体代理以及实时协议调试工作台。

---

## 技术栈与 Workspace 架构

VelaChat 采用前后端清晰解耦的模块化多 Crate 架构：

```text
vela-chat/
├── apps/
│   └── desktop-web/        # React 19 + TypeScript + Tailwind CSS v4 + Vite 6 桌面前端
├── crates/
│   ├── vela-protocol/      # 领域模型、消息段、事件契约、邀请码/好友码与签名规范
│   ├── vela-storage/       # SQLite WAL 持久化（7 个领域子模块）、FTS5 检索与 Blob 缓存
│   ├── vela-transport/     # 可插拔传输层抽象（LocalTransport / IrohTransport）
│   ├── vela-onebot/        # 标准 OneBot v11 协议编解码、网关与本地媒体代理
│   ├── vela-core/          # 无 UI 依赖的核心引擎（消息、治理、P2P 同步、OneBot 桥接、更新器）
│   ├── vela-desktop/       # Tauri v2 桌面宿主（单实例、托盘、通知、IPC、更新与平台集成）
│   └── vela-headless/      # 无界面常在线守护节点 CLI
└── .github/workflows/      # GitHub Actions 自动化构建与 Release 发布流水线
```

---

## 开发与构建

### 环境要求
- **Rust**：Stable 工具链（Edition 2024），Windows 下需安装 MSVC Build Tools
- **Node.js**：v20+ 与 **pnpm** v9+
- **Tauri CLI**（仅打包安装包时需要）：`cargo install tauri-cli --locked`

### 本地开发与编译

```bash
# 1. 安装前端依赖并构建静态资源
cd apps/desktop-web
pnpm install
pnpm build

# 2. 返回仓库根目录运行桌面客户端
cd ../..
cargo run -p vela-desktop

# 3. 编译 Release 桌面端可执行文件
cargo build --release -p vela-desktop
```

### 打包跨平台安装包

```bash
cd crates/vela-desktop
cargo tauri build
```

根据当前宿主平台自动输出 Windows（`nsis/`、`msi/`）、macOS（`dmg/`）或 Linux（`appimage/`、`deb/`、`rpm/`）安装包。推送符合 `v*.*.*` 格式的 Git Tag 时，[release.yml](.github/workflows/release.yml) 会自动构建 Windows x64、macOS ARM64/x64、Linux x64/ARM64 全平台安装包与 `vela-headless`，并生成统一的 `SHA256SUMS.txt` 发布至 GitHub Releases。

### 质量门禁与纯黑盒测试

本项目核心测试套件全部采用**端到端纯黑盒集成测试**（覆盖多节点真实 Iroh P2P 通讯、OneBot v11 完整协议矩阵、消息互动与治理、更新校验与持久化恢复）：

```bash
# 运行全工作区纯黑盒测试
cargo test --workspace

# 运行全工作区严格 Clippy 检查（零警告门禁）
cargo clippy --workspace --all-targets -- -D warnings
```

---

## 架构说明与开源许可

VelaChat 为完全独立实现的开源本地优先桌面客户端与开放协议工具：

1. **本地优先与隐私边界**：客户端不依赖开发者托管的中心化聊天或内容生成服务器，用户数据与身份密钥默认保存于本地设备。
2. **开放协议定位**：网络与机器人接入均基于公开的 Iroh P2P 及标准 OneBot v11 规范实现。
3. **第三方服务责任**：使用者自行连接的外部对等节点、中继服务或第三方机器人服务所产生的数据与内容，由相应服务提供方与使用者自行负责。

本项目基于 [Apache-2.0](LICENSE) 开源协议发布。
