//! Pure black-box integration tests for:
//! 1. Mandatory personalized onboarding (zero hardcoded default nickname, empty-name rejection, persistence).
//! 2. Cryptographically enforced P2P group join approval (controlled topic-less ticket, history-sync block,
//!    approve/reject delivery, offline polling) and mutual friend verification.

use std::time::Duration;

use tokio::time::timeout;
use vela_core::{CoreConfig, IrohConfig, IrohRelayConfig, TransportMode, VelaCore};
use vela_protocol::{
    AccessRequestDirection, AccessRequestKind, AccessRequestStatus, GroupInviteTicket,
    GroupJoinPolicy, MessageSegment, UiEvent,
};

#[tokio::test]
async fn bb_onboarding_01_mandatory_personalized_init() {
    let dir = std::env::temp_dir().join(format!("vela-bb-onboard-{}", uuid::Uuid::new_v4()));

    // 1. Fresh install with empty default_nickname (matching desktop default) MUST NOT invent a default name
    let core = VelaCore::start(CoreConfig {
        data_dir: dir.clone(),
        default_nickname: String::new(),
        transport: TransportMode::LocalOnly,
    })
    .await
    .expect("start fresh VelaCore");

    let initial = core.profile();
    assert!(!initial.profile_initialized);
    assert_eq!(initial.nickname, "");
    assert!(
        core.list_conversations().unwrap().is_empty(),
        "must not auto-create starter group before onboarding finishes"
    );

    // 2. Whitespace-only or empty nicknames must be rejected
    assert!(
        core.complete_onboarding("   ".into(), String::new(), None)
            .await
            .is_err()
    );

    // 3. Valid onboarding completes profile, sets initialized=true, and does NOT auto-create hardcoded default groups
    let completed = core
        .complete_onboarding("林晚".into(), "本地优先 IM 用户".into(), None)
        .await
        .expect("complete onboarding");
    assert!(completed.profile_initialized);
    assert_eq!(completed.nickname, "林晚");
    assert_eq!(completed.bio, "本地优先 IM 用户");
    assert!(
        core.list_conversations().unwrap().is_empty(),
        "must not auto-create any hardcoded starter group"
    );

    // 4. Creating a custom group leaves member.card strictly empty (no default card = nickname)
    let grp = core.create_group("研发讨论组".into(), vec![]).await.unwrap();
    let members = core.list_group_members(&grp.id).unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].nickname, "林晚");
    assert_eq!(
        members[0].card, "",
        "group card must default to empty rather than duplicating nickname"
    );

    // Updating global nickname updates member.nickname while keeping unset card strictly empty
    core.update_profile(
        "林晚Pro".into(),
        "本地优先 IM 用户".into(),
        vela_protocol::UserPresence::Online,
        None,
    )
    .await
    .unwrap();
    let updated_members = core.list_group_members(&grp.id).unwrap();
    assert_eq!(updated_members[0].nickname, "林晚Pro");
    assert_eq!(updated_members[0].card, "");

    // Empty bot name, empty bot endpoint, and empty enabled OneBot server bind_addr must all be rejected
    assert!(
        core.upsert_bot(vela_protocol::BotConfig::new_onebot_default(
            "empty-name",
            0,
            "   ",
            "ws://127.0.0.1:6199/ws",
            None,
        ))
        .await
        .is_err()
    );
    assert!(
        core.upsert_bot(vela_protocol::BotConfig::new_onebot_default(
            "empty-url",
            0,
            "ValidBot",
            "   ",
            None,
        ))
        .await
        .is_err()
    );
    assert!(
        core.configure_onebot_server(vela_protocol::OneBotServerConfig {
            enabled: true,
            bind_addr: "   ".into(),
            access_token: None,
            self_bot_id: None,
        })
        .await
        .is_err()
    );

    core.shutdown().await;

    // 5. Restarting with empty default_nickname keeps the persisted initialized profile
    let reopened = VelaCore::start(CoreConfig {
        data_dir: dir.clone(),
        default_nickname: String::new(),
        transport: TransportMode::LocalOnly,
    })
    .await
    .expect("reopen VelaCore");
    let reloaded = reopened.profile();
    assert!(reloaded.profile_initialized);
    assert_eq!(reloaded.nickname, "林晚Pro");
    assert_eq!(reloaded.bio, "本地优先 IM 用户");

    reopened.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn bb_p2p_03_group_and_friend_approval() {
    let dir_a = std::env::temp_dir().join(format!("vela-bb-appr-a-{}", uuid::Uuid::new_v4()));
    let dir_b = std::env::temp_dir().join(format!("vela-bb-appr-b-{}", uuid::Uuid::new_v4()));
    let dir_c = std::env::temp_dir().join(format!("vela-bb-appr-c-{}", uuid::Uuid::new_v4()));

    let start_node = |dir: std::path::PathBuf, nick: &str| {
        VelaCore::start(CoreConfig {
            data_dir: dir,
            default_nickname: nick.into(),
            transport: TransportMode::Iroh(IrohConfig {
                relay_mode: IrohRelayConfig::Disabled,
                bind_port: 0,
            }),
        })
    };

    let node_a = start_node(dir_a.clone(), "群主Alice").await.unwrap();
    let node_b = start_node(dir_b.clone(), "成员Bob").await.unwrap();
    let node_c = start_node(dir_c.clone(), "访客Charlie").await.unwrap();

    // -------------------------------------------------------------------------
    // Part 1: P2P Group Approval Security (Default ApprovalRequired)
    // -------------------------------------------------------------------------
    let grp = node_a.create_group("安全审批群".into(), vec![]).await.unwrap();
    let controlled_ticket = node_a.upgrade_group_to_p2p(&grp.id).await.unwrap();

    let decoded = GroupInviteTicket::decode(&controlled_ticket).unwrap();
    assert!(decoded.requires_approval);
    assert!(
        decoded.topic_hex.is_empty(),
        "controlled ticket MUST NOT expose gossip topic key before approval"
    );
    assert_eq!(
        node_a
            .list_conversations()
            .unwrap()
            .into_iter()
            .find(|c| c.id == grp.id)
            .unwrap()
            .join_policy,
        GroupJoinPolicy::ApprovalRequired
    );

    // Owner sends a private historical message before anyone joins
    node_a
        .send_user_message(&grp.id, vec![MessageSegment::text("群内机密历史消息")])
        .await
        .unwrap();

    // Unapproved Bob CANNOT bypass approval with direct join_group_by_ticket
    assert!(node_b.join_group_by_ticket(&controlled_ticket).await.is_err());

    // Bob submits a real P2P join request over VELA_SYNC_ALPN
    let mut rx_a = node_a.subscribe_events();
    let mut rx_b = node_b.subscribe_events();
    let status_b = node_b
        .request_join_group_by_ticket(&controlled_ticket, "你好，我是研发成员 Bob")
        .await
        .unwrap();
    assert_eq!(status_b, AccessRequestStatus::Pending);

    // Alice receives incoming Pending AccessRequest
    let req_b = timeout(Duration::from_secs(8), async {
        loop {
            if let Ok(UiEvent::AccessRequestUpdated(r)) = rx_a.recv().await
                && r.direction == AccessRequestDirection::Incoming
                && r.kind == AccessRequestKind::GroupJoin
                && r.requester_id == node_b.profile().id
            {
                return r;
            }
        }
    })
    .await
    .expect("Alice should receive Bob's join request");
    assert_eq!(req_b.status, AccessRequestStatus::Pending);
    assert_eq!(req_b.reason, "你好，我是研发成员 Bob");

    // Charlie also applies, and Alice REJECTS Charlie
    let status_c = node_c
        .request_join_group_by_ticket(&controlled_ticket, "路过看看")
        .await
        .unwrap();
    assert_eq!(status_c, AccessRequestStatus::Pending);
    let req_c = timeout(Duration::from_secs(8), async {
        loop {
            if let Ok(UiEvent::AccessRequestUpdated(r)) = rx_a.recv().await
                && r.direction == AccessRequestDirection::Incoming
                && r.requester_id == node_c.profile().id
            {
                return r;
            }
        }
    })
    .await
    .expect("Alice should receive Charlie's join request");
    let rejected_c = node_a
        .review_access_request(&req_c.id, false, "仅限内部成员")
        .await
        .unwrap();
    assert_eq!(rejected_c.status, AccessRequestStatus::Rejected);

    // Charlie polls or receives rejection and still has ZERO access to the group
    let _ = node_c.poll_outgoing_requests().await.unwrap();
    assert!(
        node_c
            .list_conversations()
            .unwrap()
            .iter()
            .all(|c| c.id != grp.id),
        "rejected peer must never enter the group"
    );

    // Alice APPROVES Bob -> Bob automatically receives DeliverApproval + real topic_hex + history catch-up
    let approved_b = node_a
        .review_access_request(&req_b.id, true, "")
        .await
        .unwrap();
    assert_eq!(approved_b.status, AccessRequestStatus::Approved);

    timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(UiEvent::MessageAppended(msg)) = rx_b.recv().await
                && msg.conversation_id == grp.id
                && MessageSegment::plain_preview(&msg.segments).contains("群内机密历史消息")
            {
                break;
            }
        }
    })
    .await
    .expect("approved Bob should automatically join group and catch up historical message");

    // -------------------------------------------------------------------------
    // Part 2: Mutual P2P Friend Verification Approval
    // -------------------------------------------------------------------------
    let contact_ticket_a = node_a.export_contact_ticket().unwrap();
    let friend_status = node_b
        .request_contact_by_ticket(&contact_ticket_a, "加个好友方便私聊")
        .await
        .unwrap();
    assert_eq!(friend_status, AccessRequestStatus::Pending);

    // Before approval, neither side has the other in contacts
    assert!(node_a.list_contacts().unwrap().is_empty());
    assert!(node_b.list_contacts().unwrap().is_empty());

    let friend_req = timeout(Duration::from_secs(8), async {
        loop {
            if let Ok(UiEvent::AccessRequestUpdated(r)) = rx_a.recv().await
                && r.direction == AccessRequestDirection::Incoming
                && r.kind == AccessRequestKind::Friend
                && r.requester_id == node_b.profile().id
            {
                return r;
            }
        }
    })
    .await
    .expect("Alice should receive Bob's friend request");

    node_a
        .review_access_request(&friend_req.id, true, "")
        .await
        .unwrap();

    // Wait for Bob to receive DeliverApproval and activate contact
    timeout(Duration::from_secs(8), async {
        loop {
            if let Ok(UiEvent::ContactUpdated(c)) = rx_b.recv().await
                && c.peer_id == node_a.profile().id
            {
                break;
            }
        }
    })
    .await
    .expect("Bob should automatically activate Alice contact upon approval");

    let contacts_a = node_a.list_contacts().unwrap();
    let contacts_b = node_b.list_contacts().unwrap();
    assert_eq!(contacts_a.len(), 1);
    assert_eq!(contacts_b.len(), 1);
    assert_eq!(contacts_a[0].conversation_id, contacts_b[0].conversation_id);

    node_a.shutdown().await;
    node_b.shutdown().await;
    node_c.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
    let _ = std::fs::remove_dir_all(&dir_c);
}
