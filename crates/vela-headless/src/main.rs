use std::path::PathBuf;

use anyhow::Result;
use serde::Deserialize;
use tracing_subscriber::EnvFilter;
use vela_core::{CoreConfig, IrohConfig, IrohRelayConfig, TransportMode, VelaCore};
use vela_protocol::{BotConfig, OneBotServerConfig};

#[derive(Debug, Deserialize)]
struct HeadlessConfig {
    #[serde(default = "default_data_dir")]
    data_dir: PathBuf,
    #[serde(default)]
    nickname: String,
    #[serde(default)]
    relay_url: Option<String>,
    #[serde(default)]
    join_tickets: Vec<String>,
    #[serde(default)]
    bots: Vec<HeadlessBotEntry>,
    #[serde(default)]
    onebot_server: Option<OneBotServerConfig>,
    #[serde(default)]
    max_blob_cache_mb: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct HeadlessBotEntry {
    id: String,
    name: String,
    ws_url: String,
    access_token: Option<String>,
}

fn default_data_dir() -> PathBuf {
    PathBuf::from("./vela-headless-data")
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse()?))
        .init();

    let cfg_path = std::env::args().nth(1);
    let env_nickname = std::env::var("VELA_NICKNAME").unwrap_or_default();
    let (core_cfg, bots, join_tickets, onebot_server, max_blob_cache_mb) = if let Some(path) =
        cfg_path
    {
        let raw = std::fs::read_to_string(&path)?;
        let parsed: HeadlessConfig = toml::from_str(&raw)?;
        let effective_nick = if !parsed.nickname.trim().is_empty() {
            parsed.nickname.trim().to_string()
        } else {
            env_nickname.trim().to_string()
        };
        if effective_nick.is_empty() {
            anyhow::bail!("请在配置文件中设置非空 `nickname`，或通过环境变量 `VELA_NICKNAME` 指定节点昵称");
        }
        let relay_mode = match parsed.relay_url {
            Some(url) if !url.trim().is_empty() => IrohRelayConfig::Custom(url),
            _ => IrohRelayConfig::Default,
        };
        (
            CoreConfig {
                data_dir: parsed.data_dir,
                default_nickname: effective_nick,
                transport: TransportMode::Iroh(IrohConfig {
                    relay_mode,
                    bind_port: 0,
                }),
            },
            parsed.bots,
            parsed.join_tickets,
            parsed.onebot_server,
            parsed.max_blob_cache_mb,
        )
    } else {
        let effective_nick = env_nickname.trim().to_string();
        if effective_nick.is_empty() {
            anyhow::bail!("无界面守护端必须通过配置文件 `nickname` 或环境变量 `VELA_NICKNAME` 指定唯一节点昵称");
        }
        (
            CoreConfig {
                data_dir: default_data_dir(),
                default_nickname: effective_nick,
                transport: TransportMode::Iroh(IrohConfig::default()),
            },
            Vec::new(),
            Vec::new(),
            None,
            None,
        )
    };

    let core = VelaCore::start(core_cfg).await?;
    tracing::info!(
        numeric_id = core.profile().numeric_id,
        transport = core.transport_kind(),
        node_id = ?core.node_id(),
        media_proxy = core.media_base_url(),
        "VelaChat headless daemon started"
    );

    if let Some(mb) = max_blob_cache_mb {
        let evicted = core.prune_blobs_lru(mb * 1024 * 1024)?;
        if evicted > 0 {
            tracing::info!(evicted, "pruned cached blobs to satisfy LRU limit");
        }
    }

    let mut bot_ids = Vec::new();
    for entry in bots {
        let num_id = core.resolve_numeric_id("user", &entry.id)?;
        let bot = BotConfig::new_onebot_default(
            entry.id,
            num_id,
            entry.name,
            entry.ws_url,
            entry.access_token,
        );
        let saved = core.upsert_bot(bot).await?;
        bot_ids.push(saved.id);
    }

    if let Some(srv_cfg) = onebot_server
        && srv_cfg.enabled {
            let bound = core.configure_onebot_server(srv_cfg).await?;
            tracing::info!(addr = ?bound, "OneBot HTTP/Forward-WS server started");
        }

    for ticket in join_tickets {
        match core.join_group_by_ticket(&ticket).await {
            Ok(conv) => {
                tracing::info!(group_id = %conv.id, title = %conv.title, "joined P2P group from ticket");
                for bid in &bot_ids {
                    let _ = core.add_bot_to_group(&conv.id, bid).await;
                }
            }
            Err(err) => {
                tracing::error!("failed to join group ticket: {err}");
            }
        }
    }

    tokio::signal::ctrl_c().await?;
    tracing::info!("shutting down VelaChat headless daemon...");
    core.shutdown().await;
    Ok(())
}
