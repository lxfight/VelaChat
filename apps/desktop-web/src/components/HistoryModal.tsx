import React, { useMemo, useRef, useState } from 'react';
import { Download, ExternalLink, Search, X } from 'lucide-react';
import {
  type ChatMessage,
  type Conversation,
  type MessageSegment,
  formatDateYMD,
  formatTimeHM,
  formatTimeHMS,
  plainPreview,
} from '../types';
import type { EntityRegistry } from '../entities';
import { openBlobFile, pickSaveFilePath, saveBlobToFile } from '../api';
import { Avatar } from './Avatar';
import { SplitHandle } from './SplitHandle';
import { LAYOUT_LIMITS } from '../hooks/usePanelLayout';
import { MarkdownView } from '../markdown';
import type { LightboxImageItem } from './ChatView';

interface HistoryModalProps {
  conversation: Conversation;
  messages: ChatMessage[];
  essenceMsgIds?: string[];
  entities: EntityRegistry;
  mediaBaseUrl: string;
  splitRatio: number;
  onChangeSplitRatio: (ratio: number) => void;
  isExiting?: boolean;
  onClose: () => void;
  onJumpToMessage: (msgId: string) => void;
  onOpenLightbox: (items: LightboxImageItem[], index: number) => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

type HistoryTab = 'all' | 'essence' | 'image' | 'file' | 'link' | 'bot';
type DateRange = 'all' | 'today' | 'week';

function highlightMatch(text: string, q: string): React.ReactNode {
  if (!q.trim()) return text;
  const escaped = q.trim().replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const parts = text.split(new RegExp(`(${escaped})`, 'gi'));
  return parts.map((part, i) =>
    part.toLowerCase() === q.trim().toLowerCase() ? (
      <mark key={i} className="px-0.5 rounded" style={{ background: '#fde047', color: '#111827' }}>
        {part}
      </mark>
    ) : (
      <React.Fragment key={i}>{part}</React.Fragment>
    )
  );
}

export function HistoryModal({
  conversation,
  messages,
  essenceMsgIds = [],
  entities,
  mediaBaseUrl,
  splitRatio,
  onChangeSplitRatio,
  isExiting = false,
  onClose,
  onJumpToMessage,
  onOpenLightbox,
  onToast,
}: HistoryModalProps) {
  const splitContainerRef = useRef<HTMLDivElement | null>(null);
  const splitDragStartRatioRef = useRef(splitRatio);
  const [tab, setTab] = useState<HistoryTab>('all');
  const [query, setQuery] = useState('');
  const [senderFilter, setSenderFilter] = useState('all');
  const [dateFilter, setDateFilter] = useState<DateRange>('all');
  const [selectedMsgId, setSelectedMsgId] = useState<string | null>(null);

  const essenceSet = useMemo(() => new Set(essenceMsgIds), [essenceMsgIds]);

  const resolvedConv = useMemo(
    () => entities.resolveConversation(conversation),
    [entities, conversation]
  );

  const senders = useMemo(() => {
    const map = new Map<string, { name: string; kind: ChatMessage['sender_kind'] }>();
    for (const m of messages) {
      if (!map.has(m.sender_id)) {
        const actor = entities.resolveMessageSender(m);
        map.set(m.sender_id, { name: actor.displayName, kind: actor.kind });
      }
    }
    return Array.from(map.entries());
  }, [messages, entities]);

  const filtered = useMemo(() => {
    const qLow = query.trim().toLowerCase();
    const todayStr = formatDateYMD(Date.now());
    const nowMs = Date.now();
    return messages
      .filter((m) => {
        if (tab === 'essence' && !essenceSet.has(m.id)) return false;
        if (tab === 'image' && !m.segments.some((s) => s.type === 'image')) return false;
        if (tab === 'file' && !m.segments.some((s) => s.type === 'file')) return false;
        if (tab === 'link') {
          const p = plainPreview(m.segments);
          if (!/https?:\/\//.test(p)) return false;
        }
        if (tab === 'bot' && m.sender_kind !== 'bot') return false;
        if (senderFilter !== 'all' && m.sender_id !== senderFilter) return false;
        if (dateFilter === 'today' && formatDateYMD(m.timestamp) !== todayStr) return false;
        if (dateFilter === 'week' && nowMs - m.timestamp > 7 * 86400 * 1000) return false;
        if (qLow) {
          const actor = entities.resolveMessageSender(m);
          const hay = `${actor.displayName} ${actor.nickname} ${plainPreview(m.segments)}`.toLowerCase();
          if (!hay.includes(qLow)) return false;
        }
        return true;
      })
      .slice()
      .reverse();
  }, [messages, entities, essenceSet, tab, query, senderFilter, dateFilter]);

  const grouped = useMemo(() => {
    const groups: { date: string; items: ChatMessage[] }[] = [];
    for (const m of filtered) {
      const d = formatDateYMD(m.timestamp);
      let g = groups.find((x) => x.date === d);
      if (!g) {
        g = { date: d, items: [] };
        groups.push(g);
      }
      g.items.push(m);
    }
    return groups;
  }, [filtered]);

  const allFilteredImages = useMemo<LightboxImageItem[]>(() => {
    const out: LightboxImageItem[] = [];
    for (const m of filtered) {
      for (const s of m.segments) {
        if (s.type === 'image') {
          const url = s.blob_hash ? `${mediaBaseUrl}/media/${s.blob_hash}` : s.url || '';
          if (url) {
            out.push({ title: s.filename || `图片_${m.numeric_id}`, url, blobHash: s.blob_hash });
          }
        }
      }
    }
    return out;
  }, [filtered, mediaBaseUrl]);

  const activeMsg = useMemo(() => {
    const id = selectedMsgId && filtered.some((m) => m.id === selectedMsgId) ? selectedMsgId : filtered[0]?.id;
    return id ? filtered.find((m) => m.id === id) || null : null;
  }, [filtered, selectedMsgId]);

  const contextSlice = useMemo(() => {
    if (!activeMsg) return [];
    const idx = messages.findIndex((m) => m.id === activeMsg.id);
    if (idx < 0) return [activeMsg];
    return messages.slice(Math.max(0, idx - 1), Math.min(messages.length, idx + 2));
  }, [messages, activeMsg]);

  const handleExportFiltered = () => {
    let md = `# 聊天记录导出 · ${resolvedConv.title}\n\n`;
    for (const m of filtered.slice().reverse()) {
      const actor = entities.resolveMessageSender(m);
      md += `- **${actor.displayName}** (${formatDateYMD(m.timestamp)} ${formatTimeHMS(m.timestamp)}): ${plainPreview(m.segments)}\n`;
    }
    void navigator.clipboard.writeText(md);
    onToast(`已将当前 ${filtered.length} 条记录导出并复制为 Markdown`, 'success');
  };

  const handleOpenFile = async (blobHash: string | null, filename: string) => {
    if (!blobHash) {
      onToast('该文件尚未缓存到本地', 'error');
      return;
    }
    try {
      await openBlobFile(blobHash, filename);
    } catch (err) {
      onToast(`打开文件失败: ${String(err)}`, 'error');
    }
  };

  const handleSaveFile = async (blobHash: string | null, filename: string) => {
    if (!blobHash) {
      onToast('该文件尚未缓存到本地', 'error');
      return;
    }
    try {
      const dest = await pickSaveFilePath(filename);
      if (!dest) return;
      await saveBlobToFile(blobHash, dest);
      onToast(`已保存到 ${dest}`, 'success');
    } catch (err) {
      onToast(`保存文件失败: ${String(err)}`, 'error');
    }
  };

  return (
    <div
      className={`w-[94%] max-w-[960px] h-[84vh] max-h-[660px] flex flex-col rounded-2xl shadow-2xl overflow-hidden ${
        isExiting ? 'v-modal-exit' : 'v-modal-enter'
      }`}
      style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
      onClick={(e) => e.stopPropagation()}
    >
      {/* Header */}
      <div
        className="px-5 py-3 shrink-0 flex items-center justify-between"
        style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
      >
        <div className="flex items-center gap-2.5 min-w-0">
          <span className="text-sm font-semibold truncate">聊天记录管理器 · {resolvedConv.title}</span>
          <span
            className="px-2 py-0.5 rounded-full text-[10.5px] shrink-0"
            style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-muted)' }}
          >
            匹配 {filtered.length} / {messages.length} 条
          </span>
        </div>
        <div className="flex items-center gap-2 shrink-0">
          <button
            type="button"
            onClick={handleExportFiltered}
            className="px-2.5 py-1 rounded-lg text-[11px] cursor-pointer hover:opacity-85"
            style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
          >
            导出筛选结果
          </button>
          <button
            type="button"
            onClick={onClose}
            className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
            style={{ color: 'var(--v-text-muted)' }}
          >
            <X size={15} />
          </button>
        </div>
      </div>

      {/* Filter Bar */}
      <div
        className="px-5 py-2.5 shrink-0 flex flex-wrap items-center justify-between gap-2 text-xs"
        style={{ background: 'var(--v-canvas)', borderBottom: '1px solid var(--v-border-subtle)' }}
      >
        <div className="flex items-center gap-1.5">
          {([
            ['all', '全部'],
            ...(conversation.kind === 'group'
              ? ([['essence', essenceSet.size > 0 ? `★ 精华 (${essenceSet.size})` : '★ 精华']] as const)
              : []),
            ['image', '图片'],
            ['file', '文件'],
            ['link', '链接'],
            ['bot', '仅 Bot'],
          ] as const).map(([k, lbl]) => (
            <button
              key={k}
              type="button"
              onClick={() => setTab(k)}
              className="px-2.5 py-1 rounded-lg cursor-pointer font-medium"
              style={{
                background: tab === k ? 'var(--v-accent)' : 'var(--v-surface)',
                color: tab === k ? '#ffffff' : 'var(--v-text-sec)',
                border: `1px solid ${tab === k ? 'var(--v-accent)' : 'var(--v-border-subtle)'}`,
              }}
            >
              {lbl}
            </button>
          ))}
        </div>

        <div className="flex items-center gap-2 flex-1 min-w-[260px] justify-end">
          <div
            className="flex-1 max-w-[260px] h-8 px-2.5 rounded-lg flex items-center gap-1.5"
            style={{ background: 'var(--v-surface)', border: '1px solid var(--v-border-subtle)' }}
          >
            <Search size={13} style={{ color: 'var(--v-text-muted)' }} className="shrink-0" />
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="FTS5 搜索关键词..."
              className="w-full bg-transparent outline-none text-xs select-text"
              style={{ color: 'var(--v-text)' }}
            />
          </div>

          <select
            value={senderFilter}
            onChange={(e) => setSenderFilter(e.target.value)}
            className="h-8 px-2 rounded-lg outline-none text-xs"
            style={{
              background: 'var(--v-surface)',
              border: '1px solid var(--v-border-subtle)',
              color: 'var(--v-text)',
            }}
          >
            <option value="all">全部发送者</option>
            {senders.map(([id, info]) => (
              <option key={id} value={id}>
                {info.name}
                {info.kind === 'bot' ? ' [BOT]' : ''}
              </option>
            ))}
          </select>

          <select
            value={dateFilter}
            onChange={(e) => setDateFilter(e.target.value as DateRange)}
            className="h-8 px-2 rounded-lg outline-none text-xs"
            style={{
              background: 'var(--v-surface)',
              border: '1px solid var(--v-border-subtle)',
              color: 'var(--v-text)',
            }}
          >
            <option value="all">全部日期</option>
            <option value="today">今天</option>
            <option value="week">近 7 天</option>
          </select>
        </div>
      </div>

      {/* Main Content */}
      {tab === 'image' ? (
        <div className="flex-1 min-h-0 overflow-y-auto vela-scroll p-4 space-y-4">
          {grouped.length === 0 ? (
            <div className="h-full flex items-center justify-center text-xs" style={{ color: 'var(--v-text-muted)' }}>
              未找到符合条件的图片
            </div>
          ) : (
            grouped.map((g) => (
              <div key={g.date}>
                <div className="text-[11px] font-medium mb-2" style={{ color: 'var(--v-text-muted)' }}>
                  {g.date} ({g.items.length})
                </div>
                <div className="grid grid-cols-4 gap-2.5">
                  {g.items.flatMap((m) => {
                    const sender = entities.resolveMessageSender(m);
                    return m.segments
                      .filter((s): s is Extract<typeof s, { type: 'image' }> => s.type === 'image')
                      .map((seg, si) => {
                        const url = seg.blob_hash ? `${mediaBaseUrl}/media/${seg.blob_hash}` : seg.url || '';
                        const title = seg.filename || `图片_${m.numeric_id}`;
                        const idx = Math.max(0, allFilteredImages.findIndex((it) => it.url === url));
                        return (
                          <div
                            key={`${m.id}-${si}`}
                            className="rounded-xl overflow-hidden cursor-pointer flex flex-col"
                            style={{ border: '1px solid var(--v-border-subtle)', background: 'var(--v-surface)' }}
                            onClick={() =>
                              url &&
                              onOpenLightbox(
                                allFilteredImages.length > 0
                                  ? allFilteredImages
                                  : [{ title, url, blobHash: seg.blob_hash }],
                                idx
                              )
                            }
                          >
                            <div className="h-28 w-full overflow-hidden bg-black/5">
                              {url && <img src={url} alt={title} className="w-full h-full object-cover" />}
                            </div>
                            <div className="px-2 py-1.5 flex items-center justify-between text-[10.5px]">
                              <span className="truncate" style={{ color: 'var(--v-text-sec)' }}>
                                {sender.displayName}
                              </span>
                              <button
                                type="button"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  onJumpToMessage(m.id);
                                }}
                                className="shrink-0 cursor-pointer hover:underline"
                                style={{ color: 'var(--v-accent-text)' }}
                              >
                                定位
                              </button>
                            </div>
                          </div>
                        );
                      });
                  })}
                </div>
              </div>
            ))
          )}
        </div>
      ) : tab === 'file' ? (
        <div className="flex-1 min-h-0 overflow-y-auto vela-scroll p-4">
          {filtered.length === 0 ? (
            <div className="h-full flex items-center justify-center text-xs" style={{ color: 'var(--v-text-muted)' }}>
              未找到符合条件的文件
            </div>
          ) : (
            <div className="rounded-xl overflow-hidden text-xs" style={{ border: '1px solid var(--v-border-subtle)' }}>
              <table className="w-full border-collapse">
                <thead>
                  <tr style={{ background: 'var(--v-table-head)', color: 'var(--v-text-muted)' }}>
                    <th className="px-3 py-2 text-left font-medium">文件名</th>
                    <th className="px-3 py-2 text-left font-medium w-24">大小</th>
                    <th className="px-3 py-2 text-left font-medium w-28">发送者</th>
                    <th className="px-3 py-2 text-left font-medium w-36">时间</th>
                    <th className="px-3 py-2 text-right font-medium w-40">操作</th>
                  </tr>
                </thead>
                <tbody>
                  {filtered.flatMap((m) => {
                    const sender = entities.resolveMessageSender(m);
                    return m.segments
                      .filter((s): s is Extract<typeof s, { type: 'file' }> => s.type === 'file')
                      .map((seg, si) => (
                        <tr
                          key={`${m.id}-${si}`}
                          className="hover:bg-black/5"
                          style={{ borderTop: '1px solid var(--v-border-subtle)' }}
                        >
                          <td className="px-3 py-2.5 font-medium">📄 {highlightMatch(seg.filename, query)}</td>
                          <td className="px-3 py-2.5" style={{ color: 'var(--v-text-muted)' }}>
                            {(seg.size / 1024).toFixed(1)} KB
                          </td>
                          <td className="px-3 py-2.5">{sender.displayName}</td>
                          <td className="px-3 py-2.5" style={{ color: 'var(--v-text-muted)' }}>
                            {formatDateYMD(m.timestamp)} {formatTimeHM(m.timestamp)}
                          </td>
                          <td className="px-3 py-2.5 text-right space-x-2.5">
                            <button
                              type="button"
                              onClick={() => void handleOpenFile(seg.blob_hash, seg.filename)}
                              className="cursor-pointer hover:underline"
                              style={{ color: 'var(--v-accent-text)' }}
                            >
                              打开
                            </button>
                            <button
                              type="button"
                              onClick={() => void handleSaveFile(seg.blob_hash, seg.filename)}
                              className="cursor-pointer hover:underline"
                              style={{ color: 'var(--v-text-sec)' }}
                            >
                              另存为
                            </button>
                            <button
                              type="button"
                              onClick={() => onJumpToMessage(m.id)}
                              className="cursor-pointer hover:underline"
                              style={{ color: 'var(--v-text-muted)' }}
                            >
                              定位
                            </button>
                          </td>
                        </tr>
                      ));
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
      ) : (
        <div ref={splitContainerRef} className="flex-1 min-h-0 flex overflow-hidden">
          {/* Left Resizable: Compact Date-Grouped High-Density List */}
          <div
            className="shrink-0 min-h-0 overflow-y-auto vela-scroll p-3 space-y-3"
            style={{
              width: `${Math.round(splitRatio * 1000) / 10}%`,
              borderRight: '1px solid var(--v-border-subtle)',
            }}
          >
            {grouped.length === 0 ? (
              <div className="h-full flex items-center justify-center text-xs" style={{ color: 'var(--v-text-muted)' }}>
                未匹配到聊天记录
              </div>
            ) : (
              grouped.map((g) => (
                <div key={g.date}>
                  <div
                    className="sticky top-0 py-1 px-1 text-[10.5px] font-medium z-10"
                    style={{ background: 'var(--v-modal-bg)', color: 'var(--v-text-muted)' }}
                  >
                    {g.date} · {g.items.length} 条
                  </div>
                  <div className="space-y-1">
                    {g.items.map((m) => {
                      const active = activeMsg?.id === m.id;
                      const sender = entities.resolveMessageSender(m);
                      const preview =
                        m.status === 'recalled' ? '[消息已撤回]' : plainPreview(m.segments) || '[消息]';
                      return (
                        <div
                          key={m.id}
                          onClick={() => setSelectedMsgId(m.id)}
                          className="px-2.5 py-2 rounded-lg flex items-start gap-2.5 cursor-pointer transition"
                          style={{ background: active ? 'var(--v-surface-active)' : 'transparent' }}
                        >
                          <Avatar
                            blobHash={sender.avatarBlob}
                            mediaBaseUrl={mediaBaseUrl}
                            seed={sender.id}
                            name={sender.displayName}
                            size={28}
                          />
                          <div className="flex-1 min-w-0">
                            <div className="flex items-center justify-between gap-2">
                              <div className="flex items-center gap-1.5 min-w-0">
                                <span className="text-xs font-medium truncate">{sender.displayName}</span>
                                {sender.kind === 'bot' && (
                                  <span
                                    className="px-1 rounded text-[9px] shrink-0"
                                    style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                                  >
                                    BOT
                                  </span>
                                )}
                              </div>
                              <span className="text-[10.5px] shrink-0" style={{ color: 'var(--v-text-muted)' }}>
                                {formatTimeHMS(m.timestamp)}
                              </span>
                            </div>
                            <div
                              className="text-[11.5px] line-clamp-2 break-words mt-0.5 leading-snug"
                              style={{ color: 'var(--v-text-sec)' }}
                            >
                              {highlightMatch(preview, query)}
                            </div>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </div>
              ))
            )}
          </div>

          <SplitHandle
            orientation="vertical"
            ariaLabel="调整聊天记录列表与详情预览比例"
            onDragStart={() => {
              splitDragStartRatioRef.current = splitRatio;
            }}
            onDrag={(delta) => {
              const w = splitContainerRef.current?.getBoundingClientRect().width || 800;
              const next = Math.max(
                LAYOUT_LIMITS.historySplit.min,
                Math.min(LAYOUT_LIMITS.historySplit.max, splitDragStartRatioRef.current + delta / w)
              );
              onChangeSplitRatio(Number(next.toFixed(4)));
            }}
            onDoubleClickReset={() => onChangeSplitRatio(LAYOUT_LIMITS.historySplit.default)}
            onKeyStep={(step) => {
              const w = splitContainerRef.current?.getBoundingClientRect().width || 800;
              const next = Math.max(
                LAYOUT_LIMITS.historySplit.min,
                Math.min(LAYOUT_LIMITS.historySplit.max, splitRatio + step / w)
              );
              onChangeSplitRatio(Number(next.toFixed(4)));
            }}
          />

          {/* Right Panel: Full Rich Media Detail & Context Preview */}
          <div className="flex-1 min-w-0 flex flex-col overflow-hidden">
            {!activeMsg ? (
              <div className="h-full flex items-center justify-center text-xs" style={{ color: 'var(--v-text-muted)' }}>
                点击左侧任意记录查看完整内容与上下文
              </div>
            ) : (
              <>
                <div
                  className="px-4 py-2.5 shrink-0 flex items-center justify-between gap-2"
                  style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
                >
                  <span className="text-xs font-medium truncate">
                    详情与上下文 · {formatDateYMD(activeMsg.timestamp)} {formatTimeHMS(activeMsg.timestamp)}
                  </span>
                  <button
                    type="button"
                    onClick={() => onJumpToMessage(activeMsg.id)}
                    className="px-3 py-1 rounded-lg text-[11px] text-white font-medium cursor-pointer shrink-0"
                    style={{ background: 'var(--v-accent)' }}
                  >
                    定位到聊天窗口
                  </button>
                </div>

                <div className="flex-1 min-h-0 overflow-y-auto vela-scroll p-4 space-y-2.5 text-xs">
                  {contextSlice.map((cm) => {
                    const isTarget = cm.id === activeMsg.id;
                    const sender = entities.resolveMessageSender(cm);
                    const textBody = cm.segments
                      .map((s) => {
                        if (s.type === 'text') return s.text;
                        if (s.type === 'at') return s.is_all ? '**@全体成员** ' : `**@${s.display || s.target_id}** `;
                        if (s.type === 'face') return `[表情:${s.id}]`;
                        if (s.type === 'poke') return '[戳一戳]';
                        return '';
                      })
                      .join('');
                    const imgSegs = cm.segments.filter(
                      (s): s is Extract<MessageSegment, { type: 'image' }> => s.type === 'image'
                    );
                    const fileSegs = cm.segments.filter(
                      (s): s is Extract<MessageSegment, { type: 'file' }> => s.type === 'file'
                    );

                    return (
                      <div
                        key={cm.id}
                        className="p-3 rounded-xl space-y-1.5 select-text"
                        style={{
                          background: isTarget ? 'var(--v-surface-active)' : 'var(--v-canvas)',
                          border: `1px solid ${isTarget ? 'var(--v-accent)' : 'var(--v-border-subtle)'}`,
                        }}
                      >
                        <div className="flex items-center justify-between gap-2">
                          <div className="flex items-center gap-1.5 min-w-0">
                            <Avatar
                              blobHash={sender.avatarBlob}
                              mediaBaseUrl={mediaBaseUrl}
                              seed={sender.id}
                              name={sender.displayName}
                              size={20}
                            />
                            <span className="font-semibold truncate">{sender.displayName}</span>
                          </div>
                          <span className="text-[10.5px] shrink-0" style={{ color: 'var(--v-text-muted)' }}>
                            {formatTimeHMS(cm.timestamp)}
                          </span>
                        </div>
                        <div className="vela-bubble text-[12.5px] space-y-1.5">
                          {cm.status === 'recalled' ? (
                            <span className="italic opacity-65">[消息已撤回]</span>
                          ) : (
                            <>
                              {textBody && <MarkdownView source={textBody} onCopyToast={(msg) => onToast(msg, 'success')} />}
                              {imgSegs.map((seg, i) => {
                                const url = seg.blob_hash ? `${mediaBaseUrl}/media/${seg.blob_hash}` : seg.url || '';
                                if (!url) return null;
                                const title = seg.filename || `图片_${cm.numeric_id}`;
                                return (
                                  <img
                                    key={i}
                                    src={url}
                                    alt={title}
                                    onClick={() => onOpenLightbox([{ title, url, blobHash: seg.blob_hash }], 0)}
                                    className="max-w-full max-h-48 rounded-lg cursor-zoom-in block object-contain"
                                  />
                                );
                              })}
                              {fileSegs.map((fSeg, i) => (
                                <div
                                  key={i}
                                  className="px-2.5 py-1.5 rounded-lg flex items-center justify-between gap-2 text-xs"
                                  style={{ background: 'var(--v-surface)', border: '1px solid var(--v-border-subtle)' }}
                                >
                                  <span className="truncate">
                                    📄 {fSeg.filename} ({(fSeg.size / 1024).toFixed(1)} KB)
                                  </span>
                                  <div className="flex items-center gap-1 shrink-0">
                                    <button
                                      type="button"
                                      onClick={() => void handleOpenFile(fSeg.blob_hash, fSeg.filename)}
                                      className="p-1 rounded hover:bg-black/10 cursor-pointer"
                                      title="打开文件"
                                    >
                                      <ExternalLink size={12} />
                                    </button>
                                    <button
                                      type="button"
                                      onClick={() => void handleSaveFile(fSeg.blob_hash, fSeg.filename)}
                                      className="p-1 rounded hover:bg-black/10 cursor-pointer"
                                      title="另存为"
                                    >
                                      <Download size={12} />
                                    </button>
                                  </div>
                                </div>
                              ))}
                            </>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
