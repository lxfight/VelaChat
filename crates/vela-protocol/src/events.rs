use serde::{Deserialize, Serialize};

use crate::bot::{BotConfig, BotConnectionState, OneBotServerConfig, ProtocolLogEntry};
use crate::model::{
    ChatMessage, Conversation, GroupMember, MemberRole, MessageReaction, MessageSegment,
    MessageStatus, UserProfile,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GovernanceAction {
    UpdateGroupInfo {
        title: Option<String>,
        announcement: Option<String>,
    },
    SetMemberRole {
        target_user_id: String,
        role: MemberRole,
    },
    SetMemberCard {
        target_user_id: String,
        card: String,
    },
    BanMember {
        target_user_id: String,
        /// Duration in seconds; 0 clears the mute.
        duration_secs: u64,
    },
    KickMember {
        target_user_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AppCommand {
    SendMessage {
        conversation_id: String,
        segments: Vec<MessageSegment>,
    },
    RecallMessage {
        conversation_id: String,
        message_id: String,
    },
    CreateGroup {
        title: String,
        bot_ids: Vec<String>,
    },
    OpenPrivateBotChat {
        bot_id: String,
    },
    AddBotToGroup {
        group_id: String,
        bot_id: String,
    },
    RemoveBotFromGroup {
        group_id: String,
        bot_id: String,
    },
    UpsertBot(BotConfig),
    DeleteBot {
        bot_id: String,
    },
    SetBotEnabled {
        bot_id: String,
        enabled: bool,
    },
    MarkConversationRead {
        conversation_id: String,
    },
    UpdateProfile {
        nickname: String,
    },
    ImportBlobFile {
        conversation_id: String,
        path: String,
    },
    UpgradeGroupToP2p {
        group_id: String,
    },
    JoinGroupByTicket {
        ticket: String,
    },
    SyncGroupHistory {
        group_id: String,
    },
    SetConversationFlags {
        conversation_id: String,
        pinned: Option<bool>,
        muted: Option<bool>,
    },
    DeleteMessageLocal {
        conversation_id: String,
        message_id: String,
    },
    ToggleReaction {
        conversation_id: String,
        message_id: String,
        emoji: String,
    },
    SendPoke {
        conversation_id: String,
        target_id: String,
    },
    ApplyGovernance {
        group_id: String,
        action: GovernanceAction,
    },
    ConfigureOneBotServer(OneBotServerConfig),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum UiEvent {
    Initialized {
        profile: UserProfile,
        conversations: Vec<Conversation>,
        bots: Vec<(BotConfig, BotConnectionState)>,
    },
    ProfileUpdated(UserProfile),
    ConversationUpdated(Conversation),
    MessageAppended(ChatMessage),
    MessageDeleted {
        conversation_id: String,
        message_id: String,
    },
    MessageStatusUpdated {
        conversation_id: String,
        message_id: String,
        status: MessageStatus,
    },
    ReactionUpdated {
        conversation_id: String,
        message_id: String,
        reactions: Vec<MessageReaction>,
    },
    PokeReceived {
        conversation_id: String,
        sender_name: String,
        target_name: String,
    },
    GroupMembersUpdated {
        group_id: String,
        members: Vec<GroupMember>,
    },
    GroupTicketGenerated {
        group_id: String,
        ticket: String,
    },
    MediaReady {
        conversation_id: String,
        blob_hash: String,
    },
    BotStatusChanged {
        bot_id: String,
        state: BotConnectionState,
    },
    BotConfigUpdated(BotConfig),
    BotDeleted {
        bot_id: String,
    },
    OneBotServerStatus {
        running: bool,
        bind_addr: Option<String>,
    },
    ProtocolLog(ProtocolLogEntry),
    ErrorNotice {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum WireEnvelope {
    Message(ChatMessage),
    Recall {
        conversation_id: String,
        message_id: String,
        operator_id: String,
        timestamp: i64,
    },
    MemberAnnounce {
        group_id: String,
        member: GroupMember,
        peer_addr: Option<String>,
    },
    Governance {
        group_id: String,
        operator_id: String,
        action: GovernanceAction,
        timestamp: i64,
    },
    Reaction {
        conversation_id: String,
        message_id: String,
        user_id: String,
        emoji: String,
        add: bool,
        timestamp: i64,
    },
    Poke {
        conversation_id: String,
        sender_id: String,
        sender_numeric_id: i64,
        sender_name: String,
        target_id: String,
        target_numeric_id: i64,
        target_name: String,
        timestamp: i64,
    },
}
