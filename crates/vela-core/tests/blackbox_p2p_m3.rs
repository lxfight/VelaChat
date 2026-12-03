use std::time::Duration;

use tokio::time::timeout;
use uuid::Uuid;
use vela_core::{CoreConfig, IrohConfig, IrohRelayConfig, TransportMode, VelaCore};
use vela_protocol::{AppCommand, GovernanceAction, MessageSegment, UiEvent};

/// BB-P2P-02: Real two-node Iroh P2P black-box test verifying:
/// 1. Shareable `vela-peer1:...` contact codes + symmetric 1v1 P2P direct messaging + live message edit
/// 2. Real-time transient Typing indicator over Iroh Gossip
/// 3. Contact remark update & persistence
/// 4. Late-joining P2P group catch-up syncing multi-announcements (single-pin), essence messages,
///    group description, and whole-group ban state (with immediate member send-blocking enforcement!)
#[tokio::test]
async fn bb_p2p_02_direct_dm_governance_catchup_and_typing() {
    let dir_a = std::env::temp_dir().join(format!("vela-p2p-m3-a-{}", Uuid::new_v4()));
    let dir_b = std::env::temp_dir().join(format!("vela-p2p-m3-b-{}", Uuid::new_v4()));

    let iroh_local = || {
        TransportMode::Iroh(IrohConfig {
            relay_mode: IrohRelayConfig::Disabled,
            bind_port: 0,
        })
    };

    let node_a = VelaCore::start(CoreConfig {
        data_dir: dir_a.clone(),
        default_nickname: "Alice".into(),
        create_default_group: false,
        transport: iroh_local(),
    })
    .await
    .unwrap();

    let node_b = VelaCore::start(CoreConfig {
        data_dir: dir_b.clone(),
        default_nickname: "Bob".into(),
        create_default_group: false,
        transport: iroh_local(),
    })
    .await
    .unwrap();

    // -------------------------------------------------------------------------
    // Part 1: 1v1 P2P Contacts, Direct DM, Live Edit, Remark & Typing Indicator
    // -------------------------------------------------------------------------
    let ticket_a = node_a.export_contact_ticket().unwrap();
    let ticket_b = node_b.export_contact_ticket().unwrap();
    assert!(ticket_a.starts_with("vela-peer1:"));
    assert!(ticket_b.starts_with("vela-peer1:"));

    let (contact_a_on_b, dm_b) = node_b.add_contact_by_ticket(&ticket_a).await.unwrap();
    let (contact_b_on_a, dm_a) = node_a.add_contact_by_ticket(&ticket_b).await.unwrap();
    assert_eq!(dm_a.id, dm_b.id, "both peers must derive identical canonical 1v1 DM ID");
    assert_eq!(contact_a_on_b.nickname, "Alice");
    assert_eq!(contact_b_on_a.nickname, "Bob");

    // Allow gossip mesh brief settle
    tokio::time::sleep(Duration::from_millis(300)).await;

    let mut rx_b = node_b.subscribe_events();
    let mut rx_a = node_a.subscribe_events();

    // Alice sends a 1v1 DM -> Bob receives it live over Iroh Gossip
    let dm_msg = node_a
        .send_user_message(&dm_a.id, vec![MessageSegment::text("你好 Bob，这是端到端私聊！")])
        .await
        .unwrap();

    let mut got_dm = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(UiEvent::MessageAppended(m))) = timeout(Duration::from_millis(400), rx_b.recv()).await
            && m.id == dm_msg.id {
                assert_eq!(
                    MessageSegment::plain_preview(&m.segments),
                    "你好 Bob，这是端到端私聊！"
                );
                got_dm = true;
                break;
            }
    }
    assert!(got_dm, "Bob must receive Alice's 1v1 P2P DM");

    // Alice edits her sent DM -> Bob receives live WireEnvelope::MessageEdit
    node_a
        .dispatch(AppCommand::EditMessage {
            conversation_id: dm_a.id.clone(),
            message_id: dm_msg.id.clone(),
            segments: vec![MessageSegment::text("你好 Bob（已修订）")],
        })
        .await
        .unwrap();

    let mut got_edit = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(UiEvent::MessageUpdated(m))) = timeout(Duration::from_millis(400), rx_b.recv()).await
            && m.id == dm_msg.id && m.edited_at.is_some() {
                assert_eq!(MessageSegment::plain_preview(&m.segments), "你好 Bob（已修订）");
                got_edit = true;
                break;
            }
    }
    assert!(got_edit, "Bob must receive Alice's live message edit over P2P");

    // Bob sends Typing indicator -> Alice receives transient UiEvent::TypingUpdated
    node_b
        .dispatch(AppCommand::SendTyping {
            conversation_id: dm_b.id.clone(),
            is_typing: true,
        })
        .await
        .unwrap();

    let mut got_typing = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(UiEvent::TypingUpdated {
            conversation_id,
            user_name,
            is_typing,
            ..
        })) = timeout(Duration::from_millis(400), rx_a.recv()).await
            && conversation_id == dm_a.id && user_name == "Bob" && is_typing {
                got_typing = true;
                break;
            }
    }
    assert!(got_typing, "Alice must receive Bob's real-time Typing indicator");

    // Update contact remark on Node A
    node_a
        .dispatch(AppCommand::UpdateContactRemark {
            peer_id: contact_b_on_a.peer_id.clone(),
            remark: "好友小博".into(),
        })
        .await
        .unwrap();
    let updated_dm = node_a
        .list_conversations()
        .unwrap()
        .into_iter()
        .find(|c| c.id == dm_a.id)
        .unwrap();
    assert_eq!(updated_dm.title, "好友小博");

    // -------------------------------------------------------------------------
    // Part 2: Late-Joining P2P Group Governance Catch-Up Sync
    // -------------------------------------------------------------------------
    let grp = node_a.create_group("治理同步验证群".into(), vec![]).await.unwrap();
    let _ = node_a.upgrade_group_to_p2p(&grp.id).await.unwrap();
    node_a
        .apply_governance(
            &grp.id,
            GovernanceAction::SetJoinPolicy {
                policy: vela_protocol::GroupJoinPolicy::Open,
            },
        )
        .await
        .unwrap();
    let grp_ticket = node_a.upgrade_group_to_p2p(&grp.id).await.unwrap();

    // Alice configures group description, 2 announcements (1 pinned), 1 essence msg, and whole-ban BEFORE Bob joins
    node_a
        .apply_governance(
            &grp.id,
            GovernanceAction::UpdateGroupInfo {
                title: None,
                description: Some("全量治理同步群简介".into()),
                announcement: None,
                avatar_blob: None,
            },
        )
        .await
        .unwrap();
    node_a
        .apply_governance(
            &grp.id,
            GovernanceAction::CreateAnnouncement {
                id: Some("sync-ann-1".into()),
                content: "历史普通公告".into(),
                pinned: false,
            },
        )
        .await
        .unwrap();
    node_a
        .apply_governance(
            &grp.id,
            GovernanceAction::CreateAnnouncement {
                id: Some("sync-ann-2".into()),
                content: "关键置顶公告".into(),
                pinned: true,
            },
        )
        .await
        .unwrap();

    let ess_msg = node_a
        .send_user_message(&grp.id, vec![MessageSegment::text("入群必读精华文档")])
        .await
        .unwrap();
    node_a
        .apply_governance(
            &grp.id,
            GovernanceAction::SetEssenceMessage {
                message_id: ess_msg.id.clone(),
                add: true,
            },
        )
        .await
        .unwrap();
    node_a
        .apply_governance(&grp.id, GovernanceAction::SetWholeBan { enabled: true })
        .await
        .unwrap();

    // Now Bob joins via ticket -> catch-up sync must pull history + ALL governance state!
    let joined_grp = node_b.join_group_by_ticket(&grp_ticket).await.unwrap();
    assert_eq!(joined_grp.id, grp.id);
    assert_eq!(joined_grp.description, "全量治理同步群简介");

    let synced_anns = node_b.list_group_announcements(&grp.id).unwrap();
    assert_eq!(synced_anns.len(), 2, "Bob must catch up both group announcements");
    assert_eq!(synced_anns[0].id, "sync-ann-2");
    assert!(synced_anns[0].pinned);
    assert!(!synced_anns[1].pinned);

    let synced_essences = node_b.list_essence_message_ids(&grp.id).unwrap();
    assert_eq!(synced_essences, vec![ess_msg.id.clone()]);

    assert!(
        node_b.is_group_whole_banned(&grp.id).unwrap(),
        "Bob must catch up whole-group ban state"
    );

    // Since Bob joined as Member and whole-group ban synced, Bob must be blocked from sending!
    let blocked = node_b
        .send_user_message(&grp.id, vec![MessageSegment::text("禁言中发言测试")])
        .await
        .expect_err("Bob must be blocked by caught-up whole-group ban");
    assert!(blocked.to_string().contains("全员禁言"));

    node_b.shutdown().await;
    node_a.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}
