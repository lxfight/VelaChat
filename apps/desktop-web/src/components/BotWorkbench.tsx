import { useEffect, useMemo, useRef, useState } from 'react';
import { ChevronDown, ChevronRight, Copy, Pause, Play, Search } from 'lucide-react';
import {
  type BotConfig,
  type BotConnectionState,
  type BotProtocolMode,
  type Conversation,
  type GroupMember,
  type ProtocolLogEntry,
  formatTimeHMS,
  protocolBadge,
} from '../types';
import { BotDraftMapper, type BotEditorDraft } from '../entities';
import { dispatchCommand } from '../api';
import { Avatar } from './Avatar';
import { AvatarCropModal } from './AvatarCropModal';
import { SplitHandle } from './SplitHandle';
import { LAYOUT_LIMITS, type PanelLayoutState } from '../hooks/usePanelLayout';
import type { ConfirmDialogState } from './ConfirmModal';

interface BotWorkbenchProps {
  bots: [BotConfig, BotConnectionState][];
  selectedBotId: string | null;
  onSelectBot: (id: string) => void;
  conversations: Conversation[];
  membersByGroup: Record<string, GroupMember[]>;
  protocolLogs: ProtocolLogEntry[];
  onClearBotLogs: (botId: string) => void;
  mediaBaseUrl: string;
  sidebarWidth: number;
  configHeight: number;
  configCollapsed: boolean;
  onUpdateLayout: (patch: Partial<PanelLayoutState>) => void;
  onOpenAddBot: () => void;
  onOpenDmChat: (botId: string) => void;
  onConfirm: (cfg: ConfirmDialogState) => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

const EMPTY_DRAFT: BotEditorDraft = {
  name: '',
  selfId: '',
  bio: '',
  protocolMode: 'reverse_ws',
  wsUrl: '',
  httpPostUrl: '',
  accessToken: '',
  heartbeatMs: '15000',
  streamEnabled: true,
};

function prettyJson(raw: string): string {
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}

export function BotWorkbench({
  bots,
  selectedBotId,
  onSelectBot,
  conversations,
  membersByGroup,
  protocolLogs,
  onClearBotLogs,
  mediaBaseUrl,
  sidebarWidth,
  configHeight,
  configCollapsed,
  onUpdateLayout,
  onOpenAddBot,
  onOpenDmChat,
  onConfirm,
  onToast,
}: BotWorkbenchProps) {
  const sidebarDragStartRef = useRef(sidebarWidth);
  const configDragStartRef = useRef(configHeight);
  const currentPair = bots.find(([b]) => b.id === selectedBotId) || bots[0] || null;
  const bot = currentPair?.[0] || null;
  const connState = currentPair?.[1] || null;

  const [botSearch, setBotSearch] = useState('');
  const [draft, setDraft] = useState<BotEditorDraft>(() => (bot ? BotDraftMapper.fromBot(bot) : EMPTY_DRAFT));
  const [saving, setSaving] = useState(false);

  const [showAvatarCrop, setShowAvatarCrop] = useState(false);
  const [logFilter, setLogFilter] = useState<'ALL' | 'outbound' | 'inbound'>('ALL');
  const [logQuery, setLogQuery] = useState('');
  const [logPaused, setLogPaused] = useState(false);
  const [frozenLogs, setFrozenLogs] = useState<ProtocolLogEntry[] | null>(null);
  const [expandedLogKey, setExpandedLogKey] = useState<string | null>(null);

  // Only reset form draft when switching to a DIFFERENT bot — never clobber in-progress user edits!
  const syncedBotIdRef = useRef<string | null>(bot?.id ?? null);
  useEffect(() => {
    if (!bot) {
      syncedBotIdRef.current = null;
      setDraft(EMPTY_DRAFT);
      return;
    }
    if (syncedBotIdRef.current !== bot.id) {
      syncedBotIdRef.current = bot.id;
      setDraft(BotDraftMapper.fromBot(bot));
      setExpandedLogKey(null);
    }
  }, [bot]);

  const updateDraft = <K extends keyof BotEditorDraft>(key: K, value: BotEditorDraft[K]) => {
    setDraft((prev) => ({ ...prev, [key]: value }));
  };

  const isDirty = useMemo(() => (bot ? BotDraftMapper.isDirty(bot, draft) : false), [bot, draft]);

  const commitBotUpdate = async (
    avatarOverride?: { set: true; value: string | null },
    successMessage?: string
  ) => {
    if (!bot || saving) return;
    if (!draft.name.trim()) {
      onToast('端点名称不能为空', 'error');
      return;
    }
    if (!draft.wsUrl.trim()) {
      onToast('请填写端点连接或监听地址', 'error');
      return;
    }
    setSaving(true);
    try {
      const updated = BotDraftMapper.toBotConfig(bot, draft, avatarOverride);
      await dispatchCommand({ UpsertBot: updated });
      // Align draft cleanly with the saved values
      setDraft(BotDraftMapper.fromBot(updated));
      onToast(successMessage || 'Bot 资料与 OneBot v11 配置已保存并全界面同步', 'success');
    } catch (err) {
      onToast(`保存配置失败: ${String(err)}`, 'error');
    } finally {
      setSaving(false);
    }
  };

  const handleSave = () => void commitBotUpdate();

  const handleSaveAvatar = async (hash: string | null) => {
    await commitBotUpdate(
      { set: true, value: hash },
      hash ? 'Bot 头像与资料已裁剪保存并全界面同步' : '已恢复 Bot 默认首字头像并全界面同步'
    );
  };

  const handleProfileEnterKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === 'Enter' && isDirty) {
      e.preventDefault();
      handleSave();
    }
  };

  const statusMeta = (st: BotConnectionState | null) => {
    if (!st) return { dot: '#9ca3af', text: '未连接', pillBg: 'var(--v-input-bg)', pillFg: 'var(--v-text-muted)' };
    switch (st.state) {
      case 'connected':
        return { dot: '#10b981', text: '在线 · 已连接', pillBg: 'rgba(16,185,129,0.14)', pillFg: '#10b981' };
      case 'connecting':
        return { dot: '#f59e0b', text: '正在连接...', pillBg: 'rgba(245,158,11,0.14)', pillFg: '#d97706' };
      case 'error':
        return {
          dot: '#ef4444',
          text: `异常: ${st.detail.slice(0, 36)}`,
          pillBg: 'rgba(239,68,68,0.14)',
          pillFg: '#ef4444',
        };
      default:
        return { dot: '#9ca3af', text: '未连接', pillBg: 'var(--v-input-bg)', pillFg: 'var(--v-text-muted)' };
    }
  };

  const filteredBots = useMemo(() => {
    const q = botSearch.trim().toLowerCase();
    if (!q) return bots;
    return bots.filter(
      ([b]) =>
        b.name.toLowerCase().includes(q) ||
        b.ws_url.toLowerCase().includes(q) ||
        String(b.numeric_id).includes(q)
    );
  }, [bots, botSearch]);

  const groups = conversations.filter((c) => c.kind === 'group');
  const activeLogSource = logPaused && frozenLogs ? frozenLogs : protocolLogs;
  const botLogs = useMemo(() => {
    if (!bot) return [];
    const q = logQuery.trim().toLowerCase();
    return activeLogSource
      .filter((l) => l.bot_id === bot.id)
      .filter((l) => logFilter === 'ALL' || l.direction === logFilter)
      .filter((l) => !q || l.payload.toLowerCase().includes(q));
  }, [bot, activeLogSource, logFilter, logQuery]);

  const togglePauseLogs = () => {
    if (!logPaused) {
      setFrozenLogs(protocolLogs);
      setLogPaused(true);
    } else {
      setFrozenLogs(null);
      setLogPaused(false);
    }
  };

  return (
    <div className="flex-1 min-w-0 h-full flex overflow-hidden v-view-enter">
      {/* Left Resizable OneBot v11 Endpoint List */}
      <section
        className="v-panel-smooth shrink-0 h-full flex flex-col overflow-hidden"
        style={{
          width: sidebarWidth,
          background: 'var(--v-sidebar)',
          borderRight: '1px solid var(--v-border)',
        }}
      >
        <div
          className="h-14 shrink-0 px-3.5 flex items-center justify-between"
          style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
        >
          <span className="text-sm font-semibold">OneBot v11 端点</span>
          <button
            type="button"
            onClick={onOpenAddBot}
            className="px-2.5 py-1 rounded-lg text-xs font-medium text-white cursor-pointer hover:opacity-90"
            style={{ background: 'var(--v-accent)' }}
          >
            + 新建
          </button>
        </div>

        {bots.length > 2 && (
          <div className="px-2.5 pt-2 shrink-0">
            <div
              className="h-7 px-2 rounded-lg flex items-center gap-1.5"
              style={{ background: 'var(--v-input-bg)' }}
            >
              <Search size={12} style={{ color: 'var(--v-text-muted)' }} className="shrink-0" />
              <input
                value={botSearch}
                onChange={(e) => setBotSearch(e.target.value)}
                placeholder="筛选端点..."
                className="w-full bg-transparent outline-none text-xs select-text"
                style={{ color: 'var(--v-text)' }}
              />
            </div>
          </div>
        )}

        <div className="flex-1 min-h-0 overflow-y-auto vela-scroll p-2 space-y-1">
          {filteredBots.length === 0 ? (
            <div className="px-3 py-8 text-xs text-center" style={{ color: 'var(--v-text-muted)' }}>
              暂无 OneBot v11 端点
            </div>
          ) : (
            filteredBots.map(([b, st]) => {
              const active = bot?.id === b.id;
              const sm = statusMeta(st);
              return (
                <div
                  key={b.id}
                  onClick={() => onSelectBot(b.id)}
                  className="h-[60px] px-2.5 rounded-xl flex items-center gap-2.5 cursor-pointer transition hover:bg-black/[0.03]"
                  style={{ background: active ? 'var(--v-surface-active)' : undefined }}
                >
                  <Avatar
                    blobHash={b.avatar_blob}
                    mediaBaseUrl={mediaBaseUrl}
                    seed={b.id}
                    name={b.name}
                    size={38}
                    dotColor={sm.dot}
                  />
                  <div className="flex-1 min-w-0">
                    <div className="flex items-center justify-between gap-1.5">
                      <span className="text-[13px] font-medium truncate">{b.name}</span>
                      <span
                        className="px-1.5 py-0.5 rounded text-[9.5px] shrink-0"
                        style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                      >
                        {protocolBadge(b.protocol_mode)}
                      </span>
                    </div>
                    <div className="text-[11px] truncate mt-0.5" style={{ color: 'var(--v-text-muted)' }}>
                      {sm.text}
                    </div>
                  </div>
                </div>
              );
            })
          )}
        </div>
      </section>

      <SplitHandle
        orientation="vertical"
        ariaLabel="调整端点列表宽度"
        onDragStart={() => {
          sidebarDragStartRef.current = sidebarWidth;
        }}
        onDrag={(delta) => {
          const next = Math.max(
            LAYOUT_LIMITS.botSidebar.min,
            Math.min(LAYOUT_LIMITS.botSidebar.max, sidebarDragStartRef.current + delta)
          );
          onUpdateLayout({ botSidebarWidth: Math.round(next) });
        }}
        onDoubleClickReset={() =>
          onUpdateLayout({ botSidebarWidth: LAYOUT_LIMITS.botSidebar.default })
        }
        onKeyStep={(step) =>
          onUpdateLayout({
            botSidebarWidth: Math.max(
              LAYOUT_LIMITS.botSidebar.min,
              Math.min(LAYOUT_LIMITS.botSidebar.max, sidebarWidth + step)
            ),
          })
        }
      />

      {/* Right Full-Bleed Workbench */}
      <main className="flex-1 min-w-0 h-full flex flex-col overflow-hidden" style={{ background: 'var(--v-canvas)' }}>
        {!bot ? (
          <div className="flex-1 flex flex-col items-center justify-center gap-3 p-8 text-center">
            <div className="text-base font-semibold">尚未配置 OneBot v11 端点</div>
            <div className="text-xs max-w-md" style={{ color: 'var(--v-text-muted)' }}>
              协议中立：支持反向 WebSocket 客户端、正向 WebSocket 服务端与 HTTP API + Post 上报，兼容各类外部 Bot 框架。
            </div>
            <button
              type="button"
              onClick={onOpenAddBot}
              className="mt-1 px-4 py-2 rounded-lg text-xs font-medium text-white cursor-pointer"
              style={{ background: 'var(--v-accent)' }}
            >
              + 新建 OneBot v11 端点
            </button>
          </div>
        ) : (
          <>
            {/* Top Full-Width Action Header */}
            <div
              className="h-16 shrink-0 px-5 flex items-center justify-between gap-4"
              style={{ background: 'var(--v-surface)', borderBottom: '1px solid var(--v-border)' }}
            >
              <div className="flex items-center gap-3.5 min-w-0">
                <Avatar
                  blobHash={bot.avatar_blob}
                  mediaBaseUrl={mediaBaseUrl}
                  seed={bot.id}
                  name={draft.name || bot.name}
                  size={44}
                  editable
                  onClick={() => setShowAvatarCrop(true)}
                  title="点击自定义裁剪 Bot 头像"
                />
                <div className="min-w-0">
                  <div className="flex items-center gap-2">
                    <span className="text-[15px] font-semibold truncate">{draft.name || bot.name}</span>
                    <span
                      className="px-2 py-0.5 rounded-full text-[10.5px] shrink-0"
                      style={{ background: statusMeta(connState).pillBg, color: statusMeta(connState).pillFg }}
                    >
                      {statusMeta(connState).text}
                    </span>
                  </div>
                  <div className="text-[11.5px] truncate mt-0.5" style={{ color: 'var(--v-text-muted)' }}>
                    OneBot v11 · self_id: {draft.selfId || bot.numeric_id} · {draft.bio || '编辑下方资料后回车或点击「保存修改」即刻同步'}
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-2 shrink-0 text-xs">
                <button
                  type="button"
                  onClick={() => onOpenDmChat(bot.id)}
                  className="px-3.5 py-1.5 rounded-lg text-white font-medium cursor-pointer hover:opacity-90"
                  style={{ background: 'var(--v-accent)' }}
                >
                  发消息
                </button>
                <button
                  type="button"
                  onClick={() =>
                    void dispatchCommand({ SetBotEnabled: { bot_id: bot.id, enabled: !bot.enabled } })
                      .catch((err) => onToast(`切换连接失败: ${String(err)}`, 'error'))
                  }
                  className="px-3 py-1.5 rounded-lg cursor-pointer hover:opacity-85"
                  style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                >
                  {bot.enabled ? '断开' : '连接'}
                </button>
                <button
                  type="button"
                  disabled={saving}
                  onClick={handleSave}
                  className="relative px-3.5 py-1.5 rounded-lg font-medium cursor-pointer hover:opacity-90 transition disabled:opacity-50"
                  style={{
                    background: isDirty ? 'var(--v-accent)' : 'var(--v-accent-soft)',
                    color: isDirty ? '#ffffff' : 'var(--v-accent-text)',
                  }}
                >
                  {isDirty && (
                    <span className="absolute -top-1 -right-1 w-2.5 h-2.5 rounded-full bg-amber-400 border-2 border-white" />
                  )}
                  {saving ? '保存中...' : isDirty ? '保存修改' : '保存配置'}
                </button>
                <button
                  type="button"
                  onClick={() =>
                    onConfirm({
                      title: '删除 OneBot v11 端点',
                      description: `确定删除端点「${bot.name}」吗？删除后将断开连接并从已加入群聊中移除该 Bot。`,
                      confirmText: '确认删除',
                      danger: true,
                      onConfirm: async () => {
                        try {
                          await dispatchCommand({ DeleteBot: { bot_id: bot.id } });
                          onToast(`已删除端点「${bot.name}」`, 'success');
                        } catch (err) {
                          onToast(`删除端点失败: ${String(err)}`, 'error');
                        }
                      },
                    })
                  }
                  className="px-2.5 py-1.5 rounded-lg cursor-pointer hover:opacity-85"
                  style={{ background: 'rgba(239,68,68,0.12)', color: '#ef4444' }}
                >
                  删除
                </button>
              </div>
            </div>

            {/* Middle Resizable & Collapsible 2-Column Inline Editable Panels */}
            {configCollapsed ? (
              <div
                className="v-panel-smooth h-[42px] shrink-0 px-5 flex items-center justify-between text-xs"
                style={{ background: 'var(--v-surface)', borderBottom: '1px solid var(--v-border)' }}
              >
                <div className="flex items-center gap-2.5 min-w-0">
                  <span className="font-semibold">Bot 资料与 OneBot 连接配置</span>
                  <span className="truncate" style={{ color: 'var(--v-text-muted)' }}>
                    {protocolBadge(bot.protocol_mode)} · {bot.ws_url}
                  </span>
                </div>
                <button
                  type="button"
                  onClick={() => onUpdateLayout({ botConfigCollapsed: false })}
                  className="v-pressable px-2.5 py-1 rounded-lg text-[11px] font-medium cursor-pointer shrink-0"
                  style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                >
                  展开配置面板
                </button>
              </div>
            ) : (
              <div
                className="v-panel-smooth shrink-0 overflow-y-auto vela-scroll p-4 grid grid-cols-2 gap-4"
                style={{
                  height: configHeight,
                  borderBottom: '1px solid var(--v-border)',
                }}
              >
              {/* Left Card: Bot Profile & Joined Groups */}
              <div
                className="p-4 rounded-xl space-y-2.5 text-xs min-w-0"
                style={{ background: 'var(--v-surface)', border: '1px solid var(--v-border-subtle)' }}
              >
                <div className="flex items-center justify-between">
                  <span className="font-semibold text-[13px]">Bot 个人资料</span>
                  <div className="flex items-center gap-3">
                    {isDirty && (
                      <button
                        type="button"
                        onClick={handleSave}
                        className="text-[11.5px] font-medium cursor-pointer hover:underline"
                        style={{ color: '#10b981' }}
                      >
                        立即应用资料
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => setShowAvatarCrop(true)}
                      className="text-[11.5px] cursor-pointer hover:underline"
                      style={{ color: 'var(--v-accent-text)' }}
                    >
                      自定义裁剪头像
                    </button>
                  </div>
                </div>

                <div className="grid grid-cols-2 gap-2.5">
                  <div>
                    <label className="block mb-1" style={{ color: 'var(--v-text-muted)' }}>
                      显示名称
                    </label>
                    <input
                      value={draft.name}
                      onChange={(e) => updateDraft('name', e.target.value)}
                      onKeyDown={handleProfileEnterKey}
                      className="w-full h-8 px-2.5 rounded-lg outline-none select-text"
                      style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                    />
                  </div>
                  <div>
                    <label className="block mb-1" style={{ color: 'var(--v-text-muted)' }}>
                      OneBot self_id
                    </label>
                    <input
                      value={draft.selfId}
                      onChange={(e) => updateDraft('selfId', e.target.value)}
                      onKeyDown={handleProfileEnterKey}
                      className="w-full h-8 px-2.5 rounded-lg outline-none font-mono select-text"
                      style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                    />
                  </div>
                </div>

                <div>
                  <label className="block mb-1" style={{ color: 'var(--v-text-muted)' }}>
                    Bot 简介 / 备注
                  </label>
                  <input
                    value={draft.bio}
                    onChange={(e) => updateDraft('bio', e.target.value)}
                    onKeyDown={handleProfileEnterKey}
                    placeholder="简介与用途说明..."
                    className="w-full h-8 px-2.5 rounded-lg outline-none select-text"
                    style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                  />
                </div>

                <div className="flex items-center flex-wrap gap-1.5 pt-0.5">
                  <span style={{ color: 'var(--v-text-muted)' }}>所在群聊:</span>
                  {groups.length === 0 ? (
                    <span className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                      暂无群聊
                    </span>
                  ) : (
                    groups.map((g) => {
                      const inGrp = (membersByGroup[g.id] || []).some((m) => m.user_id === bot.id);
                      return (
                        <button
                          key={g.id}
                          type="button"
                          onClick={() =>
                            void dispatchCommand(
                              inGrp
                                ? { RemoveBotFromGroup: { group_id: g.id, bot_id: bot.id } }
                                : { AddBotToGroup: { group_id: g.id, bot_id: bot.id } }
                            ).catch((err) => onToast(`更新群成员失败: ${String(err)}`, 'error'))
                          }
                          className="px-2 py-0.5 rounded-full text-[10.5px] cursor-pointer transition"
                          style={{
                            background: inGrp ? 'var(--v-accent-soft)' : 'var(--v-input-bg)',
                            color: inGrp ? 'var(--v-accent-text)' : 'var(--v-text-muted)',
                            border: `1px solid ${inGrp ? 'var(--v-accent)' : 'var(--v-border-subtle)'}`,
                          }}
                        >
                          {inGrp ? '✓' : '+'} {g.title}
                        </button>
                      );
                    })
                  )}
                </div>
              </div>

              {/* Right Card: Pure Standard OneBot v11 Connection */}
              <div
                className="p-4 rounded-xl space-y-2.5 text-xs min-w-0"
                style={{ background: 'var(--v-surface)', border: '1px solid var(--v-border-subtle)' }}
              >
                <div className="font-semibold text-[13px]">OneBot v11 连接与协议配置</div>

                <div className="grid grid-cols-2 gap-2.5">
                  <div>
                    <label className="block mb-1" style={{ color: 'var(--v-text-muted)' }}>
                      接入协议模式
                    </label>
                    <select
                      value={draft.protocolMode}
                      onChange={(e) => updateDraft('protocolMode', e.target.value as BotProtocolMode)}
                      className="w-full h-8 px-2 rounded-lg outline-none"
                      style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                    >
                      <option value="reverse_ws">反向 WebSocket 客户端</option>
                      <option value="forward_ws">正向 WebSocket 服务端</option>
                      <option value="http_api">HTTP API + Post 上报</option>
                    </select>
                  </div>
                  <div>
                    <label className="block mb-1" style={{ color: 'var(--v-text-muted)' }}>
                      地址 / 本地监听端口
                    </label>
                    <input
                      value={draft.wsUrl}
                      onChange={(e) => updateDraft('wsUrl', e.target.value)}
                      onKeyDown={handleProfileEnterKey}
                      className="w-full h-8 px-2.5 rounded-lg outline-none font-mono select-text"
                      style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                    />
                  </div>
                </div>

                <div className="grid grid-cols-2 gap-2.5">
                  <div>
                    <label className="block mb-1" style={{ color: 'var(--v-text-muted)' }}>
                      Access Token（可选）
                    </label>
                    <input
                      value={draft.accessToken}
                      onChange={(e) => updateDraft('accessToken', e.target.value)}
                      onKeyDown={handleProfileEnterKey}
                      placeholder="留空表示无鉴权"
                      className="w-full h-8 px-2.5 rounded-lg outline-none select-text"
                      style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                    />
                  </div>
                  <div>
                    <label className="block mb-1" style={{ color: 'var(--v-text-muted)' }}>
                      心跳间隔 (ms)
                    </label>
                    <input
                      type="number"
                      min={3000}
                      step={1000}
                      value={draft.heartbeatMs}
                      onChange={(e) => updateDraft('heartbeatMs', e.target.value)}
                      onKeyDown={handleProfileEnterKey}
                      className="w-full h-8 px-2.5 rounded-lg outline-none font-mono select-text"
                      style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                    />
                  </div>
                </div>

                {draft.protocolMode === 'http_api' && (
                  <div>
                    <label className="block mb-1" style={{ color: 'var(--v-text-muted)' }}>
                      HTTP Post 上报地址（可选 Webhook）
                    </label>
                    <input
                      value={draft.httpPostUrl}
                      onChange={(e) => updateDraft('httpPostUrl', e.target.value)}
                      onKeyDown={handleProfileEnterKey}
                      placeholder="例如 http://127.0.0.1:8080/onebot/v11/http"
                      className="w-full h-8 px-2.5 rounded-lg outline-none font-mono select-text"
                      style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
                    />
                  </div>
                )}

                <div className="flex items-center justify-between gap-2 pt-0.5">
                  <label className="flex items-center gap-1.5 cursor-pointer shrink-0" style={{ color: 'var(--v-text-sec)' }}>
                    <input
                      type="checkbox"
                      checked={draft.streamEnabled}
                      onChange={(e) => updateDraft('streamEnabled', e.target.checked)}
                      className="accent-[#0099ff]"
                    />
                    启用流式输出扩展
                  </label>
                  <span
                    className="text-[11px] truncate"
                    style={{ color: 'var(--v-text-muted)' }}
                    title="标准 OneBot v11 全量上报：群内全部消息（含其他 Bot）忠实推送，回复策略交由外部框架自主决定"
                  >
                    标准全量上报 · 触发由外部框架接管
                  </span>
                </div>
              </div>
            </div>
            )}

            <SplitHandle
              orientation="horizontal"
              ariaLabel="调整配置区与协议日志高度比例"
              title="上下拖动调整日志区高度 · 拖到顶折叠配置 · 双击恢复默认"
              onDragStart={() => {
                configDragStartRef.current = configCollapsed ? 42 : configHeight;
              }}
              onDrag={(delta) => {
                const raw = configDragStartRef.current + delta;
                if (!configCollapsed && raw < LAYOUT_LIMITS.botConfig.snapCollapseAt) {
                  onUpdateLayout({ botConfigCollapsed: true });
                } else if (configCollapsed && raw >= LAYOUT_LIMITS.botConfig.snapCollapseAt + 24) {
                  onUpdateLayout({
                    botConfigCollapsed: false,
                    botConfigHeight: Math.max(
                      LAYOUT_LIMITS.botConfig.min,
                      Math.min(LAYOUT_LIMITS.botConfig.max, Math.round(raw))
                    ),
                  });
                } else if (!configCollapsed) {
                  onUpdateLayout({
                    botConfigHeight: Math.max(
                      LAYOUT_LIMITS.botConfig.min,
                      Math.min(LAYOUT_LIMITS.botConfig.max, Math.round(raw))
                    ),
                  });
                }
              }}
              onDoubleClickReset={() =>
                onUpdateLayout({
                  botConfigCollapsed: false,
                  botConfigHeight: LAYOUT_LIMITS.botConfig.default,
                })
              }
              onKeyStep={(step) =>
                onUpdateLayout({
                  botConfigCollapsed: false,
                  botConfigHeight: Math.max(
                    LAYOUT_LIMITS.botConfig.min,
                    Math.min(LAYOUT_LIMITS.botConfig.max, configHeight + step)
                  ),
                })
              }
            />

            {/* Bottom Full-Height Dedicated Per-Bot Real-Time Protocol Log Console */}
            <div className="flex-1 min-h-0 flex flex-col p-4 overflow-hidden">
              <div className="flex flex-wrap items-center justify-between gap-2 mb-2 text-xs shrink-0">
                <div className="flex items-center gap-2">
                  <span className="font-semibold">实时协议日志 · {bot.name}</span>
                  <span className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                    ({botLogs.length} 条帧)
                  </span>
                </div>

                <div className="flex items-center gap-1.5">
                  <div
                    className="h-6 px-2 rounded-md flex items-center gap-1 w-40"
                    style={{ background: 'var(--v-surface)', border: '1px solid var(--v-border-subtle)' }}
                  >
                    <Search size={11} style={{ color: 'var(--v-text-muted)' }} className="shrink-0" />
                    <input
                      value={logQuery}
                      onChange={(e) => setLogQuery(e.target.value)}
                      placeholder="过滤日志关键词..."
                      className="w-full bg-transparent outline-none text-[11px] select-text"
                      style={{ color: 'var(--v-text)' }}
                    />
                  </div>

                  {([
                    ['ALL', '全部'],
                    ['outbound', 'OUT 上报'],
                    ['inbound', 'IN 回调'],
                  ] as const).map(([f, lbl]) => (
                    <button
                      key={f}
                      type="button"
                      onClick={() => setLogFilter(f)}
                      className="px-2 py-0.5 rounded-md text-[11px] cursor-pointer"
                      style={{
                        background: logFilter === f ? 'var(--v-accent-soft)' : 'var(--v-surface)',
                        color: logFilter === f ? 'var(--v-accent-text)' : 'var(--v-text-sec)',
                        border: '1px solid var(--v-border-subtle)',
                      }}
                    >
                      {lbl}
                    </button>
                  ))}

                  <button
                    type="button"
                    onClick={togglePauseLogs}
                    title={logPaused ? '恢复实时日志滚动' : '暂停日志流以便检查'}
                    className="px-2 py-0.5 rounded-md text-[11px] flex items-center gap-1 cursor-pointer"
                    style={{
                      background: logPaused ? 'rgba(245,158,11,0.16)' : 'var(--v-surface)',
                      color: logPaused ? '#d97706' : 'var(--v-text-sec)',
                      border: '1px solid var(--v-border-subtle)',
                    }}
                  >
                    {logPaused ? <Play size={11} /> : <Pause size={11} />}
                    {logPaused ? '继续' : '暂停'}
                  </button>

                  <button
                    type="button"
                    onClick={() => {
                      onClearBotLogs(bot.id);
                      setFrozenLogs(null);
                    }}
                    className="px-2.5 py-0.5 rounded-md text-[11px] cursor-pointer"
                    style={{
                      background: 'var(--v-surface)',
                      color: 'var(--v-text-sec)',
                      border: '1px solid var(--v-border-subtle)',
                    }}
                  >
                    清空
                  </button>
                </div>
              </div>

              <div
                className="flex-1 min-h-0 overflow-y-auto vela-scroll rounded-xl p-3 space-y-1.5 font-mono text-[11.5px]"
                style={{ background: 'var(--v-surface)', border: '1px solid var(--v-border-subtle)' }}
              >
                {botLogs.length === 0 ? (
                  <div
                    className="h-full flex items-center justify-center text-xs font-sans"
                    style={{ color: 'var(--v-text-muted)' }}
                  >
                    暂无日志，连接端点或发消息后此处实时输出 OneBot v11 通信帧（点击可展开 Pretty JSON 或复制）
                  </div>
                ) : (
                  botLogs.map((l, i) => {
                    const isOut = l.direction === 'outbound';
                    const rowKey = `${l.timestamp}-${l.direction}-${i}`;
                    const expanded = expandedLogKey === rowKey;
                    return (
                      <div
                        key={rowKey}
                        className="rounded-lg overflow-hidden"
                        style={{ background: 'var(--v-canvas)', border: '1px solid var(--v-border-subtle)' }}
                      >
                        <div
                          onClick={() => setExpandedLogKey(expanded ? null : rowKey)}
                          className="px-2.5 py-1.5 flex items-center gap-1.5 cursor-pointer hover:opacity-85"
                        >
                          <span style={{ color: 'var(--v-text-muted)' }} className="shrink-0">
                            {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
                          </span>
                          <span
                            className="px-1.5 py-0.5 rounded text-[10px] text-white shrink-0"
                            style={{ background: isOut ? '#0099ff' : '#16a34a' }}
                          >
                            {isOut ? 'OUT' : 'IN'}
                          </span>
                          <span className="shrink-0" style={{ color: 'var(--v-text-muted)' }}>
                            {formatTimeHMS(l.timestamp)}
                          </span>
                          <span className="truncate flex-1 min-w-0 ml-1" style={{ color: 'var(--v-text-sec)' }}>
                            {l.payload}
                          </span>
                          <button
                            type="button"
                            title="复制原始 JSON"
                            onClick={(e) => {
                              e.stopPropagation();
                              void navigator.clipboard.writeText(prettyJson(l.payload));
                              onToast('已复制该条 OneBot 协议帧 JSON', 'success');
                            }}
                            className="p-1 rounded hover:bg-black/10 shrink-0 cursor-pointer"
                            style={{ color: 'var(--v-text-muted)' }}
                          >
                            <Copy size={12} />
                          </button>
                        </div>

                        {expanded && (
                          <pre
                            className="px-3 py-2 m-0 text-[11px] leading-relaxed overflow-x-auto vela-scroll select-text"
                            style={{
                              borderTop: '1px solid var(--v-border-subtle)',
                              background: 'var(--v-code-bg)',
                              color: 'var(--v-code-text)',
                            }}
                          >
                            {prettyJson(l.payload)}
                          </pre>
                        )}
                      </div>
                    );
                  })
                )}
              </div>
            </div>
          </>
        )}
      </main>

      {showAvatarCrop && bot && (
        <AvatarCropModal
          title={`裁剪 Bot 头像 · ${draft.name || bot.name}`}
          currentBlobHash={bot.avatar_blob}
          mediaBaseUrl={mediaBaseUrl}
          seed={bot.id}
          name={draft.name || bot.name}
          onSave={handleSaveAvatar}
          onClose={() => setShowAvatarCrop(false)}
          onToast={onToast}
        />
      )}
    </div>
  );
}
