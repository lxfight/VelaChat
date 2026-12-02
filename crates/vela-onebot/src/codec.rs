use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vela_protocol::{ForwardNode, MessageSegment};
use vela_storage::Storage;

const MAX_REMOTE_MEDIA_BYTES: usize = 50 * 1024 * 1024; // 50 MB safety cap

fn shared_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(5))
            .user_agent("VelaChat-OneBot/11")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

#[derive(Debug, Clone)]
pub struct IngestedBlob {
    pub hash: String,
    pub url: Option<String>,
    pub filename: String,
    pub mime: Option<String>,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OneBotSegment {
    #[serde(rename = "type")]
    pub seg_type: String,
    pub data: Value,
}

/// Converts internal `MessageSegment` slice into OneBot v11 Array segments and CQ-code `raw_message`.
pub fn to_onebot_segments(
    segments: &[MessageSegment],
    media_base_url: Option<&str>,
) -> (Vec<OneBotSegment>, String) {
    let mut array = Vec::with_capacity(segments.len());
    let mut raw = String::new();

    for seg in segments {
        match seg {
            MessageSegment::Text { text } => {
                array.push(OneBotSegment {
                    seg_type: "text".into(),
                    data: json!({ "text": text }),
                });
                raw.push_str(&escape_cq_text(text));
            }
            MessageSegment::At {
                target_id,
                target_numeric_id,
                is_all,
                ..
            } => {
                let qq = if *is_all {
                    "all".to_string()
                } else if let Some(num) = target_numeric_id {
                    num.to_string()
                } else {
                    target_id.clone()
                };
                array.push(OneBotSegment {
                    seg_type: "at".into(),
                    data: json!({ "qq": qq }),
                });
                raw.push_str(&format!("[CQ:at,qq={}]", escape_cq_param(&qq)));
            }
            MessageSegment::Reply {
                message_id,
                numeric_id,
            } => {
                let id_str = numeric_id
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| message_id.clone());
                array.push(OneBotSegment {
                    seg_type: "reply".into(),
                    data: json!({ "id": id_str }),
                });
                raw.push_str(&format!("[CQ:reply,id={}]", escape_cq_param(&id_str)));
            }
            MessageSegment::Image {
                blob_hash,
                url,
                filename,
                ..
            } => {
                let resolved_url = resolve_media_url(blob_hash.as_deref(), url.as_deref(), media_base_url);
                let file_val = resolved_url
                    .clone()
                    .or_else(|| blob_hash.clone())
                    .or_else(|| filename.clone())
                    .unwrap_or_default();
                let mut data = json!({ "file": file_val });
                if let Some(u) = &resolved_url {
                    data["url"] = json!(u);
                }
                if let Some(h) = blob_hash {
                    data["file_id"] = json!(h);
                }
                array.push(OneBotSegment {
                    seg_type: "image".into(),
                    data,
                });
                raw.push_str(&format!("[CQ:image,file={}]", escape_cq_param(&file_val)));
            }
            MessageSegment::File {
                blob_hash,
                filename,
                size,
            } => {
                let file_url = resolve_media_url(blob_hash.as_deref(), None, media_base_url);
                let mut data = json!({
                    "file": file_url.as_deref().unwrap_or(filename),
                    "name": filename,
                    "file_size": size.to_string(),
                    "size": size,
                });
                if let Some(h) = blob_hash {
                    data["file_id"] = json!(h);
                }
                if let Some(u) = &file_url {
                    data["url"] = json!(u);
                }
                array.push(OneBotSegment {
                    seg_type: "file".into(),
                    data,
                });
                raw.push_str(&format!("[CQ:file,file={}]", escape_cq_param(filename)));
            }
            MessageSegment::Record {
                blob_hash,
                url,
                filename,
                ..
            } => {
                let resolved_url = resolve_media_url(blob_hash.as_deref(), url.as_deref(), media_base_url);
                let file_val = resolved_url
                    .clone()
                    .or_else(|| blob_hash.clone())
                    .or_else(|| filename.clone())
                    .unwrap_or_default();
                let mut data = json!({ "file": file_val });
                if let Some(u) = &resolved_url {
                    data["url"] = json!(u);
                }
                array.push(OneBotSegment {
                    seg_type: "record".into(),
                    data,
                });
                raw.push_str(&format!("[CQ:record,file={}]", escape_cq_param(&file_val)));
            }
            MessageSegment::Video {
                blob_hash,
                url,
                filename,
                ..
            } => {
                let resolved_url = resolve_media_url(blob_hash.as_deref(), url.as_deref(), media_base_url);
                let file_val = resolved_url
                    .clone()
                    .or_else(|| blob_hash.clone())
                    .or_else(|| filename.clone())
                    .unwrap_or_default();
                let mut data = json!({ "file": file_val });
                if let Some(u) = &resolved_url {
                    data["url"] = json!(u);
                }
                array.push(OneBotSegment {
                    seg_type: "video".into(),
                    data,
                });
                raw.push_str(&format!("[CQ:video,file={}]", escape_cq_param(&file_val)));
            }
            MessageSegment::Card {
                card_type,
                title,
                content,
                url,
                image_url,
                raw: card_raw,
            } => {
                let data = if !card_raw.is_null() {
                    card_raw.clone()
                } else {
                    json!({
                        "title": title,
                        "content": content,
                        "url": url,
                        "image": image_url,
                    })
                };
                array.push(OneBotSegment {
                    seg_type: card_type.clone(),
                    data,
                });
                raw.push_str(&format!("[CQ:{card_type}]"));
            }
            MessageSegment::Face { id } => {
                array.push(OneBotSegment {
                    seg_type: "face".into(),
                    data: json!({ "id": id }),
                });
                raw.push_str(&format!("[CQ:face,id={}]", escape_cq_param(id)));
            }
            MessageSegment::Poke { target_id } => {
                let qq = target_id.clone().unwrap_or_default();
                array.push(OneBotSegment {
                    seg_type: "poke".into(),
                    data: json!({ "qq": qq }),
                });
                raw.push_str(&format!("[CQ:poke,qq={}]", escape_cq_param(&qq)));
            }
            MessageSegment::Forward { nodes } => {
                array.push(OneBotSegment {
                    seg_type: "forward".into(),
                    data: json!({ "count": nodes.len() }),
                });
                raw.push_str(&format!("[合并转发 {} 条消息]", nodes.len()));
            }
            MessageSegment::Raw { kind, data } => {
                array.push(OneBotSegment {
                    seg_type: kind.clone(),
                    data: data.clone(),
                });
                raw.push_str(&format!("[CQ:{kind}]"));
            }
        }
    }

    (array, raw)
}

fn resolve_media_url(
    blob_hash: Option<&str>,
    url: Option<&str>,
    media_base_url: Option<&str>,
) -> Option<String> {
    if let (Some(hash), Some(base)) = (blob_hash, media_base_url) {
        return Some(format!("{base}/media/{hash}"));
    }
    url.map(|u| u.to_string())
}

/// Synchronous inbound OneBot v11 message parser (local files / base64 only; kept for sync callers).
pub fn parse_onebot_message(
    value: &Value,
    storage: &Storage,
    media_base_url: Option<&str>,
) -> Vec<MessageSegment> {
    let ob_segments = extract_raw_segments(value, false);
    ob_segments
        .into_iter()
        .map(|seg| convert_inbound_segment_sync(seg, storage, media_base_url))
        .collect()
}

/// Full async inbound OneBot v11 message parser supporting remote `http(s)://` media caching,
/// `base64://`, `data:...;base64,...`, `file://`, local paths, `auto_escape`, `record`, `video`,
/// `file`, `share`/`json`/`xml`/`music`/`location` cards, and `markdown`.
pub async fn parse_onebot_message_async(
    value: &Value,
    storage: &Storage,
    media_base_url: Option<&str>,
    auto_escape: bool,
) -> Vec<MessageSegment> {
    let ob_segments = extract_raw_segments(value, auto_escape);
    let mut out = Vec::with_capacity(ob_segments.len());
    for seg in ob_segments {
        out.push(convert_inbound_segment_async(seg, storage, media_base_url).await);
    }
    out
}

/// Synchronous forward node parser.
pub fn parse_forward_nodes(
    value: &Value,
    storage: &Storage,
    media_base_url: Option<&str>,
) -> Vec<ForwardNode> {
    let Some(arr) = value.as_array() else {
        return Vec::new();
    };
    let mut nodes = Vec::new();
    for item in arr {
        let data = item.get("data").unwrap_or(item);
        if let Some(ref_node) = resolve_referenced_forward_node(data, storage) {
            nodes.push(ref_node);
            continue;
        }
        let sender_name = data
            .get("name")
            .or_else(|| data.get("nickname"))
            .and_then(|v| v.as_str())
            .unwrap_or("转发用户")
            .to_string();
        let sender_numeric_id = data
            .get("uin")
            .or_else(|| data.get("user_id"))
            .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(0);
        let content = data
            .get("content")
            .map(|c| parse_onebot_message(c, storage, media_base_url))
            .unwrap_or_default();
        nodes.push(ForwardNode {
            sender_name,
            sender_numeric_id,
            content,
        });
    }
    nodes
}

/// Async forward node parser supporting BOTH custom nodes (`name`/`uin`/`content`) AND
/// ID-referenced historical message nodes (`{"type":"node","data":{"id":"123"}}`).
pub async fn parse_forward_nodes_async(
    value: &Value,
    storage: &Storage,
    media_base_url: Option<&str>,
) -> Vec<ForwardNode> {
    let Some(arr) = value.as_array() else {
        return Vec::new();
    };
    let mut nodes = Vec::new();
    for item in arr {
        let data = item.get("data").unwrap_or(item);
        if let Some(ref_node) = resolve_referenced_forward_node(data, storage) {
            nodes.push(ref_node);
            continue;
        }
        let sender_name = data
            .get("name")
            .or_else(|| data.get("nickname"))
            .and_then(|v| v.as_str())
            .unwrap_or("转发用户")
            .to_string();
        let sender_numeric_id = data
            .get("uin")
            .or_else(|| data.get("user_id"))
            .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(0);
        let content = match data.get("content") {
            Some(c) => parse_onebot_message_async(c, storage, media_base_url, false).await,
            None => Vec::new(),
        };
        nodes.push(ForwardNode {
            sender_name,
            sender_numeric_id,
            content,
        });
    }
    nodes
}

fn resolve_referenced_forward_node(data: &Value, storage: &Storage) -> Option<ForwardNode> {
    let id_val = data.get("id")?;
    if data.get("content").is_some() {
        return None;
    }
    let numeric_id = value_as_string(Some(id_val))?.parse::<i32>().ok()?;
    let msg = storage.get_message_by_numeric_id(numeric_id).ok()??;
    Some(ForwardNode {
        sender_name: msg.sender_name,
        sender_numeric_id: msg.sender_numeric_id,
        content: msg.segments,
    })
}

fn extract_raw_segments(value: &Value, auto_escape: bool) -> Vec<OneBotSegment> {
    match value {
        Value::String(s) => {
            if auto_escape {
                vec![OneBotSegment {
                    seg_type: "text".into(),
                    data: json!({ "text": s }),
                }]
            } else {
                parse_cq_string(s)
            }
        }
        Value::Array(arr) => arr
            .iter()
            .filter_map(|v| serde_json::from_value::<OneBotSegment>(v.clone()).ok())
            .collect(),
        Value::Object(_) => serde_json::from_value::<OneBotSegment>(value.clone())
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

fn convert_inbound_segment_sync(
    seg: OneBotSegment,
    storage: &Storage,
    media_base_url: Option<&str>,
) -> MessageSegment {
    match seg.seg_type.as_str() {
        "image" => {
            let file_ref = value_as_string(seg.data.get("file"))
                .or_else(|| value_as_string(seg.data.get("url")))
                .unwrap_or_default();
            if let Some(b) = ingest_media_local_or_b64(
                &file_ref,
                "bot_image.png",
                Some("image/png"),
                storage,
                media_base_url,
            ) {
                MessageSegment::Image {
                    blob_hash: Some(b.hash),
                    url: b.url,
                    filename: Some(b.filename),
                    mime: b.mime,
                }
            } else {
                MessageSegment::Image {
                    blob_hash: None,
                    url: Some(file_ref),
                    filename: None,
                    mime: None,
                }
            }
        }
        "file" => {
            let file_ref = value_as_string(seg.data.get("file"))
                .or_else(|| value_as_string(seg.data.get("url")))
                .unwrap_or_default();
            let name = value_as_string(seg.data.get("name"))
                .unwrap_or_else(|| infer_filename(&file_ref, "file.bin"));
            if let Some(b) =
                ingest_media_local_or_b64(&file_ref, &name, None, storage, media_base_url)
            {
                MessageSegment::File {
                    blob_hash: Some(b.hash),
                    filename: name,
                    size: b.size,
                }
            } else {
                MessageSegment::File {
                    blob_hash: None,
                    filename: name,
                    size: 0,
                }
            }
        }
        "record" => {
            let file_ref = value_as_string(seg.data.get("file"))
                .or_else(|| value_as_string(seg.data.get("url")))
                .unwrap_or_default();
            if let Some(b) = ingest_media_local_or_b64(
                &file_ref,
                "voice.mp3",
                Some("audio/mpeg"),
                storage,
                media_base_url,
            ) {
                MessageSegment::Record {
                    blob_hash: Some(b.hash),
                    url: b.url,
                    filename: Some(b.filename),
                    mime: b.mime,
                    duration_secs: None,
                }
            } else {
                MessageSegment::Record {
                    blob_hash: None,
                    url: Some(file_ref),
                    filename: None,
                    mime: Some("audio/mpeg".into()),
                    duration_secs: None,
                }
            }
        }
        "video" => {
            let file_ref = value_as_string(seg.data.get("file"))
                .or_else(|| value_as_string(seg.data.get("url")))
                .unwrap_or_default();
            if let Some(b) = ingest_media_local_or_b64(
                &file_ref,
                "video.mp4",
                Some("video/mp4"),
                storage,
                media_base_url,
            ) {
                MessageSegment::Video {
                    blob_hash: Some(b.hash),
                    url: b.url,
                    filename: Some(b.filename),
                    mime: b.mime,
                }
            } else {
                MessageSegment::Video {
                    blob_hash: None,
                    url: Some(file_ref),
                    filename: None,
                    mime: Some("video/mp4".into()),
                }
            }
        }
        _ => convert_common_segment(seg, storage),
    }
}

async fn convert_inbound_segment_async(
    seg: OneBotSegment,
    storage: &Storage,
    media_base_url: Option<&str>,
) -> MessageSegment {
    match seg.seg_type.as_str() {
        "image" => {
            let file_ref = value_as_string(seg.data.get("file"))
                .or_else(|| value_as_string(seg.data.get("url")))
                .unwrap_or_default();
            let name = value_as_string(seg.data.get("name"))
                .unwrap_or_else(|| infer_filename(&file_ref, "bot_image.png"));
            if let Some(b) = ingest_media_source_async(
                &file_ref,
                &name,
                Some("image/png"),
                storage,
                media_base_url,
            )
            .await
            {
                MessageSegment::Image {
                    blob_hash: Some(b.hash),
                    url: b.url,
                    filename: Some(b.filename),
                    mime: b.mime,
                }
            } else {
                MessageSegment::Image {
                    blob_hash: None,
                    url: Some(file_ref),
                    filename: None,
                    mime: None,
                }
            }
        }
        "file" => {
            let file_ref = value_as_string(seg.data.get("file"))
                .or_else(|| value_as_string(seg.data.get("url")))
                .unwrap_or_default();
            let name = value_as_string(seg.data.get("name"))
                .unwrap_or_else(|| infer_filename(&file_ref, "file.bin"));
            if let Some(b) =
                ingest_media_source_async(&file_ref, &name, None, storage, media_base_url).await
            {
                MessageSegment::File {
                    blob_hash: Some(b.hash),
                    filename: name,
                    size: b.size,
                }
            } else {
                MessageSegment::File {
                    blob_hash: None,
                    filename: name,
                    size: 0,
                }
            }
        }
        "record" => {
            let file_ref = value_as_string(seg.data.get("file"))
                .or_else(|| value_as_string(seg.data.get("url")))
                .unwrap_or_default();
            let name = value_as_string(seg.data.get("name"))
                .unwrap_or_else(|| infer_filename(&file_ref, "voice.mp3"));
            let duration_secs = seg
                .data
                .get("duration")
                .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                .map(|d| d as u32);
            if let Some(b) = ingest_media_source_async(
                &file_ref,
                &name,
                Some("audio/mpeg"),
                storage,
                media_base_url,
            )
            .await
            {
                MessageSegment::Record {
                    blob_hash: Some(b.hash),
                    url: b.url,
                    filename: Some(b.filename),
                    mime: b.mime,
                    duration_secs,
                }
            } else {
                MessageSegment::Record {
                    blob_hash: None,
                    url: Some(file_ref),
                    filename: Some(name),
                    mime: Some("audio/mpeg".into()),
                    duration_secs,
                }
            }
        }
        "video" => {
            let file_ref = value_as_string(seg.data.get("file"))
                .or_else(|| value_as_string(seg.data.get("url")))
                .unwrap_or_default();
            let name = value_as_string(seg.data.get("name"))
                .unwrap_or_else(|| infer_filename(&file_ref, "video.mp4"));
            if let Some(b) = ingest_media_source_async(
                &file_ref,
                &name,
                Some("video/mp4"),
                storage,
                media_base_url,
            )
            .await
            {
                MessageSegment::Video {
                    blob_hash: Some(b.hash),
                    url: b.url,
                    filename: Some(b.filename),
                    mime: b.mime,
                }
            } else {
                MessageSegment::Video {
                    blob_hash: None,
                    url: Some(file_ref),
                    filename: Some(name),
                    mime: Some("video/mp4".into()),
                }
            }
        }
        _ => convert_common_segment(seg, storage),
    }
}

fn convert_common_segment(seg: OneBotSegment, storage: &Storage) -> MessageSegment {
    match seg.seg_type.as_str() {
        "text" => {
            let text = seg
                .data
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            MessageSegment::Text { text }
        }
        "markdown" => {
            let text = seg
                .data
                .get("content")
                .or_else(|| seg.data.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            MessageSegment::Text { text }
        }
        "at" => {
            let qq = value_as_string(seg.data.get("qq")).unwrap_or_default();
            if qq.eq_ignore_ascii_case("all") {
                MessageSegment::At {
                    target_id: "all".into(),
                    target_numeric_id: None,
                    display: Some("全体成员".into()),
                    is_all: true,
                }
            } else {
                let numeric = qq.parse::<i64>().ok();
                let raw_id = numeric
                    .and_then(|n| storage.resolve_raw_id_by_numeric("user", n).ok().flatten())
                    .unwrap_or_else(|| qq.clone());
                let display = seg
                    .data
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .or_else(|| {
                        numeric
                            .and_then(|n| storage.find_actor_display_by_numeric_id(n).ok().flatten())
                            .map(|(_, name)| name)
                    })
                    .or_else(|| Some(qq));
                MessageSegment::At {
                    target_id: raw_id,
                    target_numeric_id: numeric,
                    display,
                    is_all: false,
                }
            }
        }
        "reply" => {
            let id_str = value_as_string(seg.data.get("id")).unwrap_or_default();
            let numeric = id_str.parse::<i32>().ok();
            let msg_id = numeric
                .and_then(|n| storage.get_message_by_numeric_id(n).ok().flatten())
                .map(|m| m.id)
                .unwrap_or(id_str);
            MessageSegment::Reply {
                message_id: msg_id,
                numeric_id: numeric,
            }
        }
        "face" => {
            let id = value_as_string(seg.data.get("id")).unwrap_or_default();
            MessageSegment::Face { id }
        }
        "poke" => {
            let target = value_as_string(seg.data.get("qq"))
                .or_else(|| value_as_string(seg.data.get("id")));
            MessageSegment::Poke { target_id: target }
        }
        "share" => {
            let title = value_as_string(seg.data.get("title")).unwrap_or_else(|| "链接分享".into());
            let content = value_as_string(seg.data.get("content"));
            let url = value_as_string(seg.data.get("url"));
            let image_url = value_as_string(seg.data.get("image"));
            MessageSegment::Card {
                card_type: "share".into(),
                title,
                content,
                url,
                image_url,
                raw: seg.data,
            }
        }
        "music" => {
            let title = value_as_string(seg.data.get("title"))
                .or_else(|| value_as_string(seg.data.get("type")).map(|t| format!("音乐分享 ({t})")))
                .unwrap_or_else(|| "音乐分享".into());
            let content = value_as_string(seg.data.get("content"))
                .or_else(|| value_as_string(seg.data.get("singer")));
            let url = value_as_string(seg.data.get("url"))
                .or_else(|| value_as_string(seg.data.get("audio")));
            let image_url = value_as_string(seg.data.get("image"));
            MessageSegment::Card {
                card_type: "music".into(),
                title,
                content,
                url,
                image_url,
                raw: seg.data,
            }
        }
        "location" => {
            let title = value_as_string(seg.data.get("title")).unwrap_or_else(|| "位置分享".into());
            let lat = value_as_string(seg.data.get("lat")).unwrap_or_default();
            let lon = value_as_string(seg.data.get("lon")).unwrap_or_default();
            let content = value_as_string(seg.data.get("content"))
                .or_else(|| Some(format!("坐标: {lat}, {lon}")));
            MessageSegment::Card {
                card_type: "location".into(),
                title,
                content,
                url: None,
                image_url: None,
                raw: seg.data,
            }
        }
        "json" => parse_json_card_segment(seg.data),
        "xml" => {
            let xml_str = value_as_string(seg.data.get("data")).unwrap_or_default();
            MessageSegment::Card {
                card_type: "xml".into(),
                title: "XML 卡片消息".into(),
                content: Some(xml_str.chars().take(180).collect()),
                url: None,
                image_url: None,
                raw: seg.data,
            }
        }
        other => MessageSegment::Raw {
            kind: other.to_string(),
            data: seg.data,
        },
    }
}

fn parse_json_card_segment(data: Value) -> MessageSegment {
    let raw_str = data
        .get("data")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if let Ok(parsed) = serde_json::from_str::<Value>(raw_str) {
        let prompt = parsed
            .get("prompt")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let meta = parsed.get("meta");
        let detail = meta
            .and_then(|m| m.as_object())
            .and_then(|obj| obj.values().next());
        let title = detail
            .and_then(|d| d.get("title").or_else(|| d.get("desc")).and_then(|v| v.as_str()))
            .map(|s| s.to_string())
            .or(prompt)
            .unwrap_or_else(|| "JSON 卡片消息".into());
        let content = detail
            .and_then(|d| d.get("desc").or_else(|| d.get("summary")).and_then(|v| v.as_str()))
            .map(|s| s.to_string());
        let url = detail
            .and_then(|d| {
                d.get("qqdocurl")
                    .or_else(|| d.get("jumpUrl"))
                    .or_else(|| d.get("url"))
                    .and_then(|v| v.as_str())
            })
            .map(|s| s.to_string());
        let image_url = detail
            .and_then(|d| d.get("preview").or_else(|| d.get("icon")).and_then(|v| v.as_str()))
            .map(|s| s.to_string());
        return MessageSegment::Card {
            card_type: "json".into(),
            title,
            content,
            url,
            image_url,
            raw: data,
        };
    }
    MessageSegment::Card {
        card_type: "json".into(),
        title: "JSON 卡片消息".into(),
        content: if raw_str.is_empty() {
            None
        } else {
            Some(raw_str.chars().take(180).collect())
        },
        url: None,
        image_url: None,
        raw: data,
    }
}

/// Ingests any OneBot media source (`base64://`, `data:...;base64,...`, `file://`, local path,
/// or remote `http(s)://`) directly into local `BlobStore` so WebView CSP never blocks it.
pub async fn ingest_media_source_async(
    file_ref: &str,
    default_filename: &str,
    fallback_mime: Option<&str>,
    storage: &Storage,
    media_base_url: Option<&str>,
) -> Option<IngestedBlob> {
    if let Some(local) =
        ingest_media_local_or_b64(file_ref, default_filename, fallback_mime, storage, media_base_url)
    {
        return Some(local);
    }

    // Remote HTTP(S) download & local BlobStore caching
    if file_ref.starts_with("http://") || file_ref.starts_with("https://") {
        // Avoid self-fetching if already pointing to our own LocalMediaProxy `/media/{hash}`
        if let Some(base) = media_base_url {
            if let Some(rest) = file_ref.strip_prefix(&format!("{base}/media/")) {
                let hash = rest.split(['?', '#']).next().unwrap_or(rest);
                if let Ok(Some(meta)) = storage.get_blob_meta(hash) {
                    return Some(IngestedBlob {
                        hash: meta.hash.clone(),
                        url: Some(format!("{base}/media/{}", meta.hash)),
                        filename: meta
                            .filename
                            .unwrap_or_else(|| default_filename.to_string()),
                        mime: meta.mime,
                        size: meta.size,
                    });
                }
            }
        }

        let resp = match shared_http_client().get(file_ref).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                tracing::warn!(url = %file_ref, status = %r.status(), "OneBot remote media HTTP error");
                return None;
            }
            Err(err) => {
                tracing::warn!(url = %file_ref, "OneBot remote media fetch failed: {err}");
                return None;
            }
        };

        if let Some(len) = resp.content_length() {
            if len as usize > MAX_REMOTE_MEDIA_BYTES {
                tracing::warn!(url = %file_ref, len, "OneBot remote media exceeds 50MB limit");
                return None;
            }
        }

        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.split(';').next().unwrap_or(s).trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| fallback_mime.map(|s| s.to_string()));

        let bytes = match resp.bytes().await {
            Ok(b) if b.len() <= MAX_REMOTE_MEDIA_BYTES => b,
            _ => return None,
        };

        let inferred_name = infer_filename(file_ref, default_filename);
        if let Ok(meta) = storage.put_blob_bytes(&bytes, Some(inferred_name.clone()), content_type)
        {
            let url = media_base_url.map(|base| format!("{base}/media/{}", meta.hash));
            return Some(IngestedBlob {
                hash: meta.hash,
                url,
                filename: meta.filename.unwrap_or(inferred_name),
                mime: meta.mime,
                size: meta.size,
            });
        }
    }

    None
}

fn ingest_media_local_or_b64(
    file_ref: &str,
    default_filename: &str,
    fallback_mime: Option<&str>,
    storage: &Storage,
    media_base_url: Option<&str>,
) -> Option<IngestedBlob> {
    if let Some(b64) = file_ref.strip_prefix("base64://") {
        let cleaned: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&cleaned) {
            if let Ok(meta) = storage.put_blob_bytes(
                &bytes,
                Some(default_filename.to_string()),
                fallback_mime.map(|s| s.to_string()),
            ) {
                let url = media_base_url.map(|base| format!("{base}/media/{}", meta.hash));
                return Some(IngestedBlob {
                    hash: meta.hash,
                    url,
                    filename: meta
                        .filename
                        .unwrap_or_else(|| default_filename.to_string()),
                    mime: meta.mime,
                    size: meta.size,
                });
            }
        }
        return None;
    }

    // Also accept RFC 2397 data URLs (`data:image/png;base64,...`)
    if let Some(rest) = file_ref.strip_prefix("data:") {
        if let Some((header, b64)) = rest.split_once(";base64,") {
            let cleaned: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
            let mime = if header.trim().is_empty() {
                fallback_mime.map(|s| s.to_string())
            } else {
                Some(header.trim().to_string())
            };
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&cleaned) {
                if let Ok(meta) =
                    storage.put_blob_bytes(&bytes, Some(default_filename.to_string()), mime)
                {
                    let url = media_base_url.map(|base| format!("{base}/media/{}", meta.hash));
                    return Some(IngestedBlob {
                        hash: meta.hash,
                        url,
                        filename: meta
                            .filename
                            .unwrap_or_else(|| default_filename.to_string()),
                        mime: meta.mime,
                        size: meta.size,
                    });
                }
            }
        }
        return None;
    }

    if let Some(raw_path) = file_ref.strip_prefix("file://") {
        let decoded = percent_decode_path(raw_path);
        let local_path = decoded
            .strip_prefix('/')
            .filter(|p| p.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(&decoded);
        if let Ok(meta) = storage.put_blob_file(local_path) {
            let url = media_base_url.map(|base| format!("{base}/media/{}", meta.hash));
            return Some(IngestedBlob {
                hash: meta.hash,
                url,
                filename: meta
                    .filename
                    .unwrap_or_else(|| default_filename.to_string()),
                mime: meta.mime,
                size: meta.size,
            });
        }
        return None;
    }

    // Already a known blob hash in BlobStore
    if file_ref.len() == 64 && file_ref.chars().all(|c| c.is_ascii_hexdigit()) {
        if let Ok(Some(meta)) = storage.get_blob_meta(file_ref) {
            let url = media_base_url.map(|base| format!("{base}/media/{}", meta.hash));
            return Some(IngestedBlob {
                hash: meta.hash,
                url,
                filename: meta
                    .filename
                    .unwrap_or_else(|| default_filename.to_string()),
                mime: meta.mime,
                size: meta.size,
            });
        }
    }

    let path = Path::new(file_ref);
    if path.is_file() {
        if let Ok(meta) = storage.put_blob_file(path) {
            let url = media_base_url.map(|base| format!("{base}/media/{}", meta.hash));
            return Some(IngestedBlob {
                hash: meta.hash,
                url,
                filename: meta
                    .filename
                    .unwrap_or_else(|| default_filename.to_string()),
                mime: meta.mime,
                size: meta.size,
            });
        }
    }

    None
}

fn infer_filename(source: &str, fallback: &str) -> String {
    if source.starts_with("base64://") || source.starts_with("data:") {
        return fallback.to_string();
    }
    let clean = source.split(['?', '#']).next().unwrap_or(source);
    let last = clean.rsplit(['/', '\\']).next().unwrap_or("");
    if !last.is_empty() && last.len() <= 128 && last.contains('.') {
        percent_decode_path(last)
    } else {
        fallback.to_string()
    }
}

fn percent_decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_string())
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Converts a NapCat / OneBot `emoji_id` (either QQ face ID like `"76"`, Unicode codepoint
/// integer like `"128077"`, or raw Unicode emoji `"👍"`) into a clean display emoji.
pub fn onebot_emoji_id_to_unicode(emoji_id: &str) -> String {
    let trimmed = emoji_id.trim();
    if trimmed.is_empty() {
        return "👍".to_string();
    }
    // Common QQ system face IDs used by NapCat / Lagrange / AstrBot
    match trimmed {
        "76" | "201" => return "👍".to_string(),
        "66" | "319" => return "❤️".to_string(),
        "4" | "182" | "282" => return "😂".to_string(),
        "424" | "297" => return "🔥".to_string(),
        "144" | "318" => return "🎉".to_string(),
        "285" | "128064" => return "👀".to_string(),
        "63" => return "🌹".to_string(),
        "124" => return "👌".to_string(),
        "123" => return "👏".to_string(),
        _ => {}
    }
    // NapCat also uses decimal Unicode codepoints >= 0x1F000 (e.g. "128077" -> '👍')
    if let Ok(cp) = trimmed.parse::<u32>() {
        if cp >= 0x2600 {
            if let Some(ch) = char::from_u32(cp) {
                return ch.to_string();
            }
        }
        return format!("[face:{cp}]");
    }
    trimmed.to_string()
}

/// Maps a VelaChat Unicode emoji back to a NapCat-compatible `emoji_id`.
pub fn unicode_to_onebot_emoji_id(emoji: &str) -> String {
    match emoji.trim() {
        "👍" => "76".to_string(),
        "❤️" | "❤" => "66".to_string(),
        "😂" => "182".to_string(),
        "🔥" => "424".to_string(),
        "🎉" => "144".to_string(),
        other => other
            .chars()
            .next()
            .map(|c| (c as u32).to_string())
            .unwrap_or_else(|| "76".to_string()),
    }
}

fn parse_cq_string(input: &str) -> Vec<OneBotSegment> {
    let mut out = Vec::new();
    let mut cursor = 0;

    while let Some(rel_start) = input[cursor..].find("[CQ:") {
        let start = cursor + rel_start;
        if start > cursor {
            let text = unescape_cq(&input[cursor..start]);
            if !text.is_empty() {
                out.push(OneBotSegment {
                    seg_type: "text".into(),
                    data: json!({ "text": text }),
                });
            }
        }
        if let Some(rel_end) = input[start..].find(']') {
            let end = start + rel_end;
            let body = &input[start + 4..end];
            let mut parts = body.split(',');
            if let Some(seg_type) = parts.next() {
                let mut map = serde_json::Map::new();
                for kv in parts {
                    if let Some((k, v)) = kv.split_once('=') {
                        map.insert(k.trim().to_string(), Value::String(unescape_cq(v)));
                    }
                }
                out.push(OneBotSegment {
                    seg_type: seg_type.trim().to_string(),
                    data: Value::Object(map),
                });
            }
            cursor = end + 1;
        } else {
            break;
        }
    }

    if cursor < input.len() {
        let text = unescape_cq(&input[cursor..]);
        if !text.is_empty() {
            out.push(OneBotSegment {
                seg_type: "text".into(),
                data: json!({ "text": text }),
            });
        }
    }

    out
}

fn value_as_string(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn escape_cq_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('[', "&#91;")
        .replace(']', "&#93;")
}

fn escape_cq_param(s: &str) -> String {
    escape_cq_text(s).replace(',', "&#44;")
}

fn unescape_cq(s: &str) -> String {
    s.replace("&#44;", ",")
        .replace("&#91;", "[")
        .replace("&#93;", "]")
        .replace("&amp;", "&")
}
