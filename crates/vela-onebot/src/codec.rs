use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vela_protocol::{ForwardNode, MessageSegment};
use vela_storage::Storage;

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
                let resolved_url = url.clone().or_else(|| {
                    match (blob_hash.as_deref(), media_base_url) {
                        (Some(hash), Some(base)) => Some(format!("{base}/media/{hash}")),
                        _ => None,
                    }
                });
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
                let file_url = match (blob_hash.as_deref(), media_base_url) {
                    (Some(hash), Some(base)) => Some(format!("{base}/media/{hash}")),
                    _ => None,
                };
                array.push(OneBotSegment {
                    seg_type: "file".into(),
                    data: json!({
                        "file": file_url.as_deref().unwrap_or(filename),
                        "name": filename,
                        "size": size,
                    }),
                });
                raw.push_str(&format!("[CQ:file,file={}]", escape_cq_param(filename)));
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

/// Parses an inbound OneBot v11 `message` field (either a JSON array of segments,
/// a single segment object, or a CQ-code string) into internal `MessageSegment`s.
pub fn parse_onebot_message(
    value: &Value,
    storage: &Storage,
    media_base_url: Option<&str>,
) -> Vec<MessageSegment> {
    let ob_segments: Vec<OneBotSegment> = match value {
        Value::String(s) => parse_cq_string(s),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|v| serde_json::from_value::<OneBotSegment>(v.clone()).ok())
            .collect(),
        Value::Object(_) => serde_json::from_value::<OneBotSegment>(value.clone())
            .into_iter()
            .collect(),
        _ => Vec::new(),
    };

    ob_segments
        .into_iter()
        .map(|seg| convert_inbound_segment(seg, storage, media_base_url))
        .collect()
}

/// Parses OneBot v11 `send_group_forward_msg` `messages` node array into `ForwardNode`s.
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

fn convert_inbound_segment(
    seg: OneBotSegment,
    storage: &Storage,
    media_base_url: Option<&str>,
) -> MessageSegment {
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
        "image" => {
            let file_ref = value_as_string(seg.data.get("file"))
                .or_else(|| value_as_string(seg.data.get("url")))
                .unwrap_or_default();
            ingest_image_segment(&file_ref, storage, media_base_url)
        }
        "face" => {
            let id = value_as_string(seg.data.get("id")).unwrap_or_default();
            MessageSegment::Face { id }
        }
        "poke" => {
            let target = value_as_string(seg.data.get("qq"));
            MessageSegment::Poke { target_id: target }
        }
        other => MessageSegment::Raw {
            kind: other.to_string(),
            data: seg.data,
        },
    }
}

fn ingest_image_segment(
    file_ref: &str,
    storage: &Storage,
    media_base_url: Option<&str>,
) -> MessageSegment {
    if let Some(b64) = file_ref.strip_prefix("base64://") {
        let cleaned: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&cleaned) {
            if let Ok(meta) = storage.put_blob_bytes(&bytes, Some("bot_image.png".into()), None) {
                let url = media_base_url.map(|base| format!("{base}/media/{}", meta.hash));
                return MessageSegment::Image {
                    blob_hash: Some(meta.hash),
                    url,
                    filename: meta.filename,
                    mime: meta.mime,
                };
            }
        }
    }

    if let Some(raw_path) = file_ref.strip_prefix("file://") {
        let local_path = raw_path
            .strip_prefix('/')
            .filter(|p| p.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(raw_path);
        if let Ok(meta) = storage.put_blob_file(local_path) {
            let url = media_base_url.map(|base| format!("{base}/media/{}", meta.hash));
            return MessageSegment::Image {
                blob_hash: Some(meta.hash),
                url,
                filename: meta.filename,
                mime: meta.mime,
            };
        }
    }

    let path = std::path::Path::new(file_ref);
    if path.is_file() {
        if let Ok(meta) = storage.put_blob_file(path) {
            let url = media_base_url.map(|base| format!("{base}/media/{}", meta.hash));
            return MessageSegment::Image {
                blob_hash: Some(meta.hash),
                url,
                filename: meta.filename,
                mime: meta.mime,
            };
        }
    }

    MessageSegment::Image {
        blob_hash: None,
        url: Some(file_ref.to_string()),
        filename: None,
        mime: None,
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
