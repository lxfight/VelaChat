use serde::{Deserialize, Serialize};

use crate::bot::{BotConfig, BotConnectionState, ProtocolLogEntry};
use crate::model::{
    ChatMessage, Conversation, GroupMember, MessageSegment, MessageStatus, UserProfile,
};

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
    MessageStatusUpdated {
        conversation_id: String,
        message_id: String,
        status: MessageStatus,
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
}
