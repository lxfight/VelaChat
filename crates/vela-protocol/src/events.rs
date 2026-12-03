use serde::{Deserialize, Serialize};

use crate::bot::{BotConfig, BotConnectionState, OneBotServerConfig, ProtocolLogEntry};
use crate::model::{
    AccessRequest, AppSettings, ChatMessage, Contact, Conversation, GroupAnnouncement,
    GroupJoinPolicy, GroupMember, MemberRole, MessageReaction, MessageSegment, MessageStatus,
    UserPresence, UserProfile,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GovernanceAction {
    UpdateGroupInfo {
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        announcement: Option<String>,
        #[serde(default)]
        avatar_blob: Option<String>,
    },
    CreateAnnouncement {
        #[serde(default)]
        id: Option<String>,
        content: String,
        #[serde(default)]
        pinned: bool,
    },
    UpdateAnnouncement {
        id: String,
        content: String,
    },
    PinAnnouncement {
        id: String,
        pinned: bool,
    },
    DeleteAnnouncement {
        id: String,
    },
    SetWholeBan {
        enabled: bool,
    },
    SetJoinPolicy {
        policy: GroupJoinPolicy,
    },
    SetEssenceMessage {
        message_id: String,
        add: bool,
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
    EditMessage {
        conversation_id: String,
        message_id: String,
        segments: Vec<MessageSegment>,
    },
    RetryMessage {
        conversation_id: String,
        message_id: String,
    },
    ForwardMessages {
        source_conv_id: String,
        target_conv_id: String,
        message_ids: Vec<String>,
        merged: bool,
        #[serde(default)]
        comment: Option<String>,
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
        bio: String,
        presence: UserPresence,
        avatar_blob: Option<String>,
    },
    CompleteOnboarding {
        nickname: String,
        #[serde(default)]
        bio: String,
        #[serde(default)]
        avatar_blob: Option<String>,
        #[serde(default)]
        create_starter_group: bool,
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
    RequestJoinGroupByTicket {
        ticket: String,
        #[serde(default)]
        reason: String,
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
    ClearConversationMessages {
        conversation_id: String,
    },
    DeleteConversation {
        conversation_id: String,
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
    SendTyping {
        conversation_id: String,
        is_typing: bool,
    },
    AddContactByTicket {
        ticket: String,
    },
    RequestContactByTicket {
        ticket: String,
        #[serde(default)]
        reason: String,
    },
    ReviewAccessRequest {
        request_id: String,
        approve: bool,
        #[serde(default)]
        reject_reason: String,
    },
    PollOutgoingRequests,
    OpenContactChat {
        peer_id: String,
    },
    UpdateContactRemark {
        peer_id: String,
        remark: String,
    },
    DeleteContact {
        peer_id: String,
    },
    ApplyGovernance {
        group_id: String,
        action: GovernanceAction,
    },
    ConfigureOneBotServer(OneBotServerConfig),
    SaveSettings(AppSettings),
    PruneBlobsLru {
        max_mb: u64,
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
    MessageUpdated(ChatMessage),
    MessageDeleted {
        conversation_id: String,
        message_id: String,
    },
    ConversationCleared {
        conversation_id: String,
    },
    ConversationDeleted {
        conversation_id: String,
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
    TypingUpdated {
        conversation_id: String,
        user_id: String,
        user_name: String,
        is_typing: bool,
    },
    ContactUpdated(Contact),
    ContactDeleted {
        peer_id: String,
    },
    AccessRequestUpdated(AccessRequest),
    AccessRequestsSynced(Vec<AccessRequest>),
    GroupMembersUpdated {
        group_id: String,
        members: Vec<GroupMember>,
    },
    GroupAnnouncementsUpdated {
        group_id: String,
        announcements: Vec<GroupAnnouncement>,
    },
    GroupEssencesUpdated {
        group_id: String,
        message_ids: Vec<String>,
    },
    GroupWholeBanUpdated {
        group_id: String,
        enabled: bool,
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
    SettingsUpdated(AppSettings),
    ProtocolLog(ProtocolLogEntry),
    ErrorNotice {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum WireEnvelope {
    Message(ChatMessage),
    MessageEdit {
        conversation_id: String,
        message_id: String,
        segments: Vec<MessageSegment>,
        edited_at: i64,
    },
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
    Typing {
        conversation_id: String,
        user_id: String,
        user_name: String,
        is_typing: bool,
        timestamp: i64,
    },
}
