# VelaChat

VelaChat 是一个基于 **Rust + GPUI** 构建的开源、跨平台、无中心服务端桌面即时通讯与 AI Bot 互动平台，原生将 **OneBot v11** 协议作为一等公民设计，方便零门槛接入 **AstrBot** 等开源机器人框架。

## 核心特性

- **本地优先（Local-First）**：零注册开箱即用，消息与媒体全部本地 SQLite + 内容寻址 Blob 持久化。
- **OneBot v11 一等公民**：内置反向 WebSocket 客户端、多 Bot 实例管理、防死循环路由与本地回环媒体代理，30 秒直连 AstrBot。
- **无中心服务端多人互动**：架构支持单机多 Bot 虚拟群，并平滑扩展至基于 Iroh 的去中心化 P2P 联机群与无界面常在线守护端（`vela-headless`）。
- **高性能原生桌面**：GPUI GPU 硬件加速渲染，Tokio 后台异步隔离。

## Workspace 结构

- `crates/vela-protocol`：领域模型、消息段、事件契约与签名/ID 映射规范
- `crates/vela-storage`：SQLite WAL 持久化、FTS5 检索与 Blob 媒体缓存
- `crates/vela-transport`：可插拔传输层抽象（`LocalTransport` / 后续 `IrohTransport`）
- `crates/vela-onebot`：OneBot v11 协议网关与本地媒体代理
- `crates/vela-core`：无 UI 依赖的核心业务状态机、事件总线与 Bot 路由引擎
- `crates/vela-desktop`：GPUI 跨平台桌面客户端
- `crates/vela-headless`：无界面常在线守护端 CLI

## 快速运行

```bash
# 运行桌面客户端
cargo run -p vela-desktop

# 运行黑盒集成测试
cargo test --workspace
```

## 合规与免责声明

VelaChat 是一款完全独立自研、面向开发者与开源社区的本地桌面客户端与协议适配工具：

1. 本软件**不提供任何开发者托管的云端聊天服务或 AI 内容生成服务**。
2. 本软件仅实现公开中立的 OneBot v11 接口规范，**不包含也不涉及任何商业即时通讯软件的逆向、注入或私有协议**。
3. 使用者自行连接的第三方网络节点、机器人框架或大模型 API 所产生的内容及合规责任由使用者自行承担。

## License

Licensed under the [Apache-2.0](LICENSE) License.
