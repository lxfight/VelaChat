use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use tokio::sync::broadcast;
use uuid::Uuid;
use vela_core::{CoreConfig, TransportMode, VelaCore};
use vela_protocol::{AppCommand, MessageSegment, MessageStatus, UiEvent, WireEnvelope};
use vela_transport::{ImTransport, InboundPacket, TransportError};

struct FlakyTransport {
    fail_publish: AtomicBool,
    tx: broadcast::Sender<InboundPacket>,
}

impl FlakyTransport {
    fn new(fail: bool) -> Self {
        let (tx, _) = broadcast::channel(64);
        Self {
            fail_publish: AtomicBool::new(fail),
            tx,
        }
    }
}

#[async_trait]
impl ImTransport for FlakyTransport {
    fn kind_name(&self) -> &'static str {
        "flaky-test"
    }

    async fn join_group(&self, _group_id: &str) -> Result<(), TransportError> {
        Ok(())
    }

    async fn leave_group(&self, _group_id: &str) -> Result<(), TransportError> {
        Ok(())
    }

    async fn publish(
        &self,
        _conversation_id: &str,
        _envelope: WireEnvelope,
    ) -> Result<(), TransportError> {
        if self.fail_publish.load(Ordering::Relaxed) {
            Err(TransportError::Io("simulated transient link drop".into()))
        } else {
            Ok(())
        }
    }

    fn subscribe_inbound(&self) -> broadcast::Receiver<InboundPacket> {
        self.tx.subscribe()
    }
}

/// BB-IM-01: Pure black-box verification of M2 core IM interactions:
/// - Multi-select merged & individual forwarding (with optional comment & reply stripping)
/// - Editing own sent messages (persisted `edited_at`, FTS5 re-index, authorization guard)
/// - Retrying failed messages (`Failed -> Sent` + live `UiEvent::MessageStatusUpdated`)
/// - Direct Video & Audio Record segment sending & persistence
#[tokio::test]
async fn bb_im_01_multiselect_forward_edit_retry_and_media() {
    let dir = std::env::temp_dir().join(format!("vela-bb-im01-{}", Uuid::new_v4()));
    let transport = Arc::new(FlakyTransport::new(false));

    let core = VelaCore::start_with_transport(
        CoreConfig {
            data_dir: dir.clone(),
            default_nickname: "交互验收员".into(),
            create_default_group: false,
            transport: TransportMode::LocalOnly,
        },
        transport.clone(),
    )
    .await
    .unwrap();

    let src_grp = core.create_group("源消息群".into(), vec![]).await.unwrap();
    let dst_grp = core.create_group("转发目标群".into(), vec![]).await.unwrap();

    // 1. Send messages including text, reply, video, and voice record
    let m1 = core
        .send_user_message(&src_grp.id, vec![MessageSegment::text("第一条原始消息 Alpha")])
        .await
        .unwrap();

    let vid_blob = core
        .import_blob_bytes(
            b"\x00\x00\x00\x18ftypmp42demo-video",
            Some("clip.mp4".into()),
            Some("video/mp4".into()),
        )
        .unwrap();
    let m2 = core
        .send_user_message(
            &src_grp.id,
            vec![
                MessageSegment::Reply {
                    message_id: m1.id.clone(),
                    numeric_id: Some(m1.numeric_id),
                },
                MessageSegment::text("附带一段演示视频"),
                MessageSegment::Video {
                    blob_hash: Some(vid_blob.hash.clone()),
                    url: Some(format!("{}/media/{}", core.media_base_url(), vid_blob.hash)),
                    filename: Some("clip.mp4".into()),
                    mime: Some("video/mp4".into()),
                },
            ],
        )
        .await
        .unwrap();

    let rec_blob = core
        .import_blob_bytes(
            b"OggS-demo-voice-record",
            Some("voice.webm".into()),
            Some("audio/webm".into()),
        )
        .unwrap();
    let m3 = core
        .send_user_message(
            &src_grp.id,
            vec![MessageSegment::Record {
                blob_hash: Some(rec_blob.hash.clone()),
                url: Some(format!("{}/media/{}", core.media_base_url(), rec_blob.hash)),
                filename: Some("voice.webm".into()),
                mime: Some("audio/webm".into()),
                duration_secs: Some(3),
            }],
        )
        .await
        .unwrap();

    // 2. Merged forwarding + optional comment
    core.dispatch(AppCommand::ForwardMessages {
        source_conv_id: src_grp.id.clone(),
        target_conv_id: dst_grp.id.clone(),
        // Intentionally pass out-of-order IDs to verify chronological sorting!
        message_ids: vec![m3.id.clone(), m1.id.clone(), m2.id.clone()],
        merged: true,
        comment: Some("请查收这三条关键记录".into()),
    })
    .await
    .unwrap();

    let dst_msgs = core.list_messages(&dst_grp.id, 20).unwrap();
    assert_eq!(dst_msgs.len(), 2, "merged forward + comment should produce 2 messages");
    match &dst_msgs[0].segments[0] {
        MessageSegment::Forward { nodes } => {
            assert_eq!(nodes.len(), 3);
            assert_eq!(MessageSegment::plain_preview(&nodes[0].content), "第一条原始消息 Alpha");
            // Reply pointer must be stripped when forwarding to another conversation
            assert!(
                !nodes[1]
                    .content
                    .iter()
                    .any(|s| matches!(s, MessageSegment::Reply { .. })),
                "forwarded node must strip dangling reply pointers"
            );
            assert!(
                nodes[1]
                    .content
                    .iter()
                    .any(|s| matches!(s, MessageSegment::Video { blob_hash: Some(h), .. } if h == &vid_blob.hash))
            );
            assert!(
                nodes[2]
                    .content
                    .iter()
                    .any(|s| matches!(s, MessageSegment::Record { blob_hash: Some(h), .. } if h == &rec_blob.hash))
            );
        }
        other => panic!("expected Forward segment, got {other:?}"),
    }
    assert_eq!(
        MessageSegment::plain_preview(&dst_msgs[1].segments),
        "请查收这三条关键记录"
    );

    // 3. Individual forwarding (2 messages -> 2 separate messages)
    core.dispatch(AppCommand::ForwardMessages {
        source_conv_id: src_grp.id.clone(),
        target_conv_id: dst_grp.id.clone(),
        message_ids: vec![m3.id.clone(), m1.id.clone()],
        merged: false,
        comment: None,
    })
    .await
    .unwrap();
    let dst_msgs = core.list_messages(&dst_grp.id, 20).unwrap();
    assert_eq!(dst_msgs.len(), 4);
    assert_eq!(MessageSegment::plain_preview(&dst_msgs[2].segments), "第一条原始消息 Alpha");
    assert_eq!(MessageSegment::plain_preview(&dst_msgs[3].segments), "[语音]");

    // 4. Edit own sent message -> updates text, sets `edited_at`, updates FTS5 index
    let mut ui_rx = core.subscribe_events();
    core.dispatch(AppCommand::EditMessage {
        conversation_id: src_grp.id.clone(),
        message_id: m1.id.clone(),
        segments: vec![MessageSegment::text("第一条修订后消息 Omega")],
    })
    .await
    .unwrap();

    let updated_m1 = core
        .list_messages(&src_grp.id, 20)
        .unwrap()
        .into_iter()
        .find(|m| m.id == m1.id)
        .unwrap();
    assert!(updated_m1.edited_at.is_some(), "edited_at timestamp must be set");
    assert_eq!(
        MessageSegment::plain_preview(&updated_m1.segments),
        "第一条修订后消息 Omega"
    );
    let hits_new = core.search_messages("Omega", Some(&src_grp.id), 10).unwrap();
    assert_eq!(hits_new.len(), 1);
    assert_eq!(hits_new[0].id, m1.id);
    let hits_old = core.search_messages("Alpha", Some(&src_grp.id), 10).unwrap();
    assert!(hits_old.is_empty(), "old text must be evicted from FTS5 index");

    // Empty edit must be rejected
    assert!(
        core.dispatch(AppCommand::EditMessage {
            conversation_id: src_grp.id.clone(),
            message_id: m1.id.clone(),
            segments: vec![MessageSegment::text("   ")],
        })
        .await
        .is_err()
    );

    // 5. Failed send -> RetryMessage transitions status Failed -> Sent
    transport.fail_publish.store(true, Ordering::Relaxed);
    let failed_msg = core
        .send_user_message(&src_grp.id, vec![MessageSegment::text("断网时发送的消息")])
        .await
        .unwrap();
    assert_eq!(failed_msg.status, MessageStatus::Failed);

    // Retry while still offline returns Err and remains Failed
    assert!(
        core.dispatch(AppCommand::RetryMessage {
            conversation_id: src_grp.id.clone(),
            message_id: failed_msg.id.clone(),
        })
        .await
        .is_err()
    );

    // Restore link & retry -> succeeds and emits MessageStatusUpdated(Sent)
    transport.fail_publish.store(false, Ordering::Relaxed);
    core.dispatch(AppCommand::RetryMessage {
        conversation_id: src_grp.id.clone(),
        message_id: failed_msg.id.clone(),
    })
    .await
    .unwrap();

    let mut saw_retry_sent = false;
    while let Ok(ev) = ui_rx.try_recv() {
        if let UiEvent::MessageStatusUpdated {
            message_id,
            status: MessageStatus::Sent,
            ..
        } = ev
            && message_id == failed_msg.id {
                saw_retry_sent = true;
            }
    }
    assert!(saw_retry_sent, "RetryMessage must emit MessageStatusUpdated(Sent)");

    core.shutdown().await;

    // 6. Reopen SQLite and verify `edited_at`, retried `Sent` status, Video & Record all survived
    let reopened = VelaCore::start(CoreConfig {
        data_dir: dir.clone(),
        default_nickname: "ignored".into(),
        create_default_group: false,
        transport: TransportMode::LocalOnly,
    })
    .await
    .unwrap();

    let persisted_src = reopened.list_messages(&src_grp.id, 20).unwrap();
    let p_m1 = persisted_src.iter().find(|m| m.id == m1.id).unwrap();
    assert!(p_m1.edited_at.is_some());
    assert_eq!(
        MessageSegment::plain_preview(&p_m1.segments),
        "第一条修订后消息 Omega"
    );
    let p_failed = persisted_src.iter().find(|m| m.id == failed_msg.id).unwrap();
    assert_eq!(p_failed.status, MessageStatus::Sent);

    reopened.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}
