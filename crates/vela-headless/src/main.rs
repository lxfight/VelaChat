use std::path::PathBuf;

use anyhow::Result;
use serde::Deserialize;
use tracing_subscriber::EnvFilter;
use vela_core::{CoreConfig, VelaCore};
use vela_protocol::BotConfig;

#[derive(Debug, Deserialize)]
struct HeadlessConfig {
    #[serde(default = "default_data_dir")]
    data_dir: PathBuf,
    #[serde(default = "default_nickname")]
    nickname: String,
    #[serde(default)]
    bots: Vec<HeadlessBotEntry>,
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

fn default_nickname() -> String {
    "Vela Headless Host".to_string()
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse()?))
        .init();

    let cfg_path = std::env::args().nth(1);
    let (core_cfg, bots) = if let Some(path) = cfg_path {
        let raw = std::fs::read_to_string(&path)?;
        let parsed: HeadlessConfig = toml::from_str(&raw)?;
        (
            CoreConfig {
                data_dir: parsed.data_dir,
                default_nickname: parsed.nickname,
                create_default_group: true,
            },
            parsed.bots,
        )
    } else {
        (
            CoreConfig {
                data_dir: default_data_dir(),
                default_nickname: default_nickname(),
                create_default_group: true,
            },
            Vec::new(),
        )
    };

    let core = VelaCore::start(core_cfg).await?;
    tracing::info!(
        numeric_id = core.profile().numeric_id,
        media_proxy = core.media_base_url(),
        "VelaChat headless daemon started"
    );

    for entry in bots {
        let num_id = core.resolve_numeric_id("user", &entry.id)?;
        let bot = BotConfig::new_astrbot_default(
            entry.id,
            num_id,
            entry.name,
            entry.ws_url,
            entry.access_token,
        );
        core.upsert_bot(bot).await?;
    }

    tokio::signal::ctrl_c().await?;
    tracing::info!("shutting down VelaChat headless daemon...");
    core.shutdown().await;
    Ok(())
}
