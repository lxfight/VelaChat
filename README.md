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

### 去中心化 P2P 通讯与安全治理
- **个性化身份初始化**：首次启动强制引导设置专属昵称、头像与签名（杜绝系统默认昵称），支持 Ed25519 密钥 JSON 一键备份与换机恢复。
- **好友码与双向好友验证**：基于本地 Ed25519 身份生成 `vela-peer1:` 好友码；默认开启好友验证审批，未通过验证的陌生人私聊消息自动拦截，支持备注管理与对称 1v1 加密私聊。
- **P2P 群聊、入群审批与断线追赶**：新升级的 P2P 群默认开启群主/管理员入群审批，分享的 `vela1:` 受控邀请码不包含频道 `topic_hex`，并基于 Iroh TLS 节点身份对历史同步与入站消息严格鉴权；获批或重连节点自动追赶历史消息、群资料、多条公告、精华消息与全员禁言状态。
- **实时状态感知**：支持在线 / 忙碌 / 离开状态同步、实时“正在输入中…”提示与自定义中继节点配置。

### 完整的即时通讯交互体验
- **富文本与多媒体消息**：支持图片（含灯箱缩放）、视频气泡、文件收发、浏览器原生 `MediaRecorder` 语音录制与 Markdown / 代码块高亮渲染。
- **消息管理**：支持已发送消息编辑（同步更新全文索引与 P2P 远端）、撤回、引用回复、表情回应、戳一戳、失败消息一键重发，以及多选逐条/合并转发。
- **群组治理体系**：支持群主/管理员权限、多条群公告与单条置顶、精华消息、全员禁言与单人禁言、成员名片与角色管理。
- **本地存储与全文检索**：基于 SQLite WAL + FTS5 实现高性能本地消息持久化与全局历史检索，配合内容寻址 Blob 缓存与 LRU 自动清理策略。

### 原生桌面体验与应用更新
- **跨平台桌面集成**：支持 **Windows、macOS（Apple Silicon / Intel）与 Linux（x64 / ARM64）**，内置单实例互斥唤醒、系统托盘菜单与未读角标、系统原生通知、柔和提示音、开机自启与静默驻留。
- **静默自动更新**：对接 GitHub Releases，支持按操作系统与 CPU 架构自动匹配安装包（含 macOS Universal 与 Windows ARM64 兼容回退）、后台定时静默下载、安装前二次 SHA-256 完整性校验，以及一键无向导静默重启更新或退出时自动静默应用。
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

## 安全边界与免责声明

VelaChat 是一个完全独立实现、面向开发者与开源社区的本地优先（Local-First）桌面即时通讯工具。使用、编译或二次分发本项目即表示您理解并同意以下条款：

1. **软件性质与无中心化服务**
   - 本项目仅作为开源本地客户端软件发布，**不提供任何开发者运营或托管的中心化消息服务器、账号系统、云端同步存储或内容生成服务**。
   - 本软件基于公开的 Iroh P2P 与标准 OneBot v11 协议实现，不附带亦不涉及任何商业即时通讯软件的私有协议或未经授权的接口。

2. **合法合规使用义务**
   - 使用者须严格遵守所在地及业务涉及国家/地区的适用法律法规（包括但不限于网络安全、数据合规、个人信息保护及知识产权相关规定）。
   - 严禁将本软件用于传播违法违规信息、实施未经授权的网络接入或其他侵犯他人合法权益的行为；因违反相关规定所产生的全部后果与法律责任均由使用者自行承担。

3. **数据自持、密钥安全与第三方服务**
   - 聊天记录、媒体缓存与 Ed25519 身份密钥默认仅保存在本地设备中，项目作者无法访问、审计、找回或恢复任何本地数据；请妥善保管导出的身份密钥备份并合理配置群组入群审批与好友验证策略。
   - 使用者自行连接的第三方对等节点、公共或自建中继服务器、OneBot 机器人框架及外部服务所产生的数据交换与内容，由相应服务提供方与使用者自行负责。

4. **按现状提供与责任限制（AS-IS）**
   - 本软件依据 [Apache-2.0](LICENSE) 协议按**“现状（AS IS）”**免费提供，不提供任何明示或暗示的担保（包括但不限于适销性、特定用途适用性、持续可用性或零缺陷保证）。
   - 当前 `0.x` 系列仍处于早期预览与快速迭代阶段；对于因使用、配置、升级或二次修改本软件所导致的任何直接或间接损失（包括但不限于数据丢失、服务中断或第三方组件异常），项目作者及贡献者均不承担赔偿或连带责任。

5. **安全问题反馈**
   - 如发现潜在安全漏洞，请避免在公开 Issue 中直接披露可利用细节，建议优先通过仓库的 **GitHub Security Advisories** 私密提交。

## 开源许可

本项目基于 [Apache-2.0](LICENSE) 开源协议发布。项目中集成的第三方开源依赖遵循其各自对应的开源许可证。
