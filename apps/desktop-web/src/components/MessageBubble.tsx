import React from 'react';
import { Check, CheckCheck, ChevronRight, Clock, Download, ExternalLink, AlertCircle, RotateCw, Star } from 'lucide-react';
import {
  type ChatMessage,
  type ForwardNode,
  type MessageReaction,
  type MessageSegment,
  formatTimeHM,
  plainPreview,
} from '../types';
import { actorAccentColor, type ResolvedActor } from '../entities';
import { Avatar } from './Avatar';
import { openExternalUrl } from '../api';
import { MarkdownView } from '../markdown';
import type { LightboxImageItem } from './ChatView';

interface MessageBubbleProps {
  message: ChatMessage;
  sender: ResolvedActor;
  isMe: boolean;
  isGroup: boolean;
  isFirstInGroup: boolean;
  isLastInGroup: boolean;
  isDark: boolean;
  isHighlighted: boolean;
  isEssence?: boolean;
  multiSelectMode?: boolean;
  isSelected?: boolean;
  animateEnter?: boolean;
  canInspectSender: boolean;
  currentUserId: string;
  replyRef: ChatMessage | null;
  replyRefSender: ResolvedActor | null;
  reactions: MessageReaction[];
  mediaBaseUrl: string;
  conversationImages: LightboxImageItem[];
  onInspectSender: (actor: ResolvedActor, anchorY?: number) => void;
  onReply: (msg: ChatMessage) => void;
  onRetry?: (msg: ChatMessage) => void;
  onToggleSelect?: (msgId: string) => void;
  onToggleReaction: (msgId: string, emoji: string) => void;
  onOpenContextMenu: (msg: ChatMessage, x: number, y: number) => void;
  onJumpToMessage: (msgId: string) => void;
  onOpenLightbox: (items: LightboxImageItem[], index: number) => void;
  onOpenForward?: (nodes: ForwardNode[], title?: string) => void;
  onOpenBlob: (blobHash: string | null, filename: string) => void;
  onSaveBlob: (blobHash: string | null, filename: string) => void;
  onCopyToast: (msg: string) => void;
}

function bubbleBorderRadius(isMe: boolean, isFirst: boolean, isLast: boolean): string {
  if (isMe) {
    if (isFirst && isLast) return '16px 16px 4px 16px';
    if (isFirst) return '16px 16px 6px 16px';
    if (isLast) return '16px 6px 4px 16px';
    return '16px 6px 6px 16px';
  }
  if (isFirst && isLast) return '16px 16px 16px 4px';
  if (isFirst) return '16px 16px 16px 6px';
  if (isLast) return '6px 16px 16px 4px';
  return '6px 16px 16px 6px';
}

function StatusGlyph({ status, color }: { status: ChatMessage['status']; color: string }) {
  if (status === 'sending') return <Clock size={11} style={{ color }} className="shrink-0" />;
  if (status === 'failed') return <AlertCircle size={11} className="text-red-500 shrink-0" />;
  if (status === 'sent') return <CheckCheck size={13} style={{ color }} className="shrink-0" />;
  return <Check size={12} style={{ color }} className="shrink-0" />;
}

export function MessageBubble({
  message: m,
  sender,
  isMe,
  isGroup,
  isFirstInGroup,
  isLastInGroup,
  isDark,
  isHighlighted,
  isEssence = false,
  multiSelectMode = false,
  isSelected = false,
  animateEnter = false,
  canInspectSender,
  currentUserId,
  replyRef,
  replyRefSender,
  reactions,
  mediaBaseUrl,
  conversationImages,
  onInspectSender,
  onReply,
  onRetry,
  onToggleSelect,
  onToggleReaction,
  onOpenContextMenu,
  onJumpToMessage,
  onOpenLightbox,
  onOpenForward,
  onOpenBlob,
  onSaveBlob,
  onCopyToast,
}: MessageBubbleProps) {
  const isStreaming = m.status === 'streaming';
  const isRecalled = m.status === 'recalled';

  const replySeg = m.segments.find((s): s is Extract<MessageSegment, { type: 'reply' }> => s.type === 'reply');
  const imageSegs = m.segments.filter((s): s is Extract<MessageSegment, { type: 'image' }> => s.type === 'image');
  const fileSegs = m.segments.filter((s): s is Extract<MessageSegment, { type: 'file' }> => s.type === 'file');
  const recordSegs = m.segments.filter((s): s is Extract<MessageSegment, { type: 'record' }> => s.type === 'record');
  const videoSegs = m.segments.filter((s): s is Extract<MessageSegment, { type: 'video' }> => s.type === 'video');
  const cardSegs = m.segments.filter((s): s is Extract<MessageSegment, { type: 'card' }> => s.type === 'card');
  const forwardSegs = m.segments.filter((s): s is Extract<MessageSegment, { type: 'forward' }> => s.type === 'forward');

  const textSource = m.segments
    .map((s) => {
      if (s.type === 'text') return s.text;
      if (s.type === 'at') return s.is_all ? '**@全体成员** ' : `**@${s.display || s.target_id}** `;
      if (s.type === 'face') return `[表情:${s.id}]`;
      if (s.type === 'poke') return '[戳一戳]';
      return '';
    })
    .join('');

  // Aggregate reactions + check whether current user reacted
  const rxnSummary = new Map<string, { count: number; byMe: boolean }>();
  for (const r of reactions) {
    const prev = rxnSummary.get(r.emoji) || { count: 0, byMe: false };
    rxnSummary.set(r.emoji, {
      count: prev.count + 1,
      byMe: prev.byMe || r.user_id === currentUserId,
    });
  }

  const showInBubbleSender = !isMe && isGroup && isFirstInGroup && !isRecalled;
  const senderColor = actorAccentColor(sender.id, isDark);
  const replyColor = replyRefSender ? actorAccentColor(replyRefSender.id, isDark) : 'var(--v-accent)';

  const isPureImage =
    !isRecalled &&
    !isStreaming &&
    !textSource.trim() &&
    !replySeg &&
    fileSegs.length === 0 &&
    recordSegs.length === 0 &&
    videoSegs.length === 0 &&
    cardSegs.length === 0 &&
    forwardSegs.length === 0 &&
    imageSegs.length > 0 &&
    rxnSummary.size === 0;

  // Compact single-line inline timestamp for short simple messages (authentic Telegram layout)
  const isCompactSingleLine =
    !isRecalled &&
    !isStreaming &&
    !showInBubbleSender &&
    !replySeg &&
    imageSegs.length === 0 &&
    fileSegs.length === 0 &&
    recordSegs.length === 0 &&
    videoSegs.length === 0 &&
    cardSegs.length === 0 &&
    forwardSegs.length === 0 &&
    rxnSummary.size === 0 &&
    textSource.length > 0 &&
    textSource.length <= 42 &&
    !textSource.includes('\n') &&
    !textSource.includes('```') &&
    !textSource.includes('#') &&
    !textSource.includes('|');

  const bubbleBg = isRecalled
    ? 'var(--v-surface-hover)'
    : isMe
    ? 'var(--v-bubble-self)'
    : 'var(--v-bubble-peer)';
  const bubbleText = isRecalled
    ? 'var(--v-text-muted)'
    : isMe
    ? 'var(--v-bubble-self-text)'
    : 'var(--v-text)';
  const metaColor = isMe ? 'var(--v-bubble-self-meta)' : 'var(--v-bubble-peer-meta)';
  const borderRadius = bubbleBorderRadius(isMe, isFirstInGroup, isLastInGroup);
  const showTail = isLastInGroup && !isRecalled && !isPureImage;

  const timeLabel = formatTimeHM(m.timestamp);
  const mdOnAccent = isMe && isDark;
  const selectable = multiSelectMode && !isRecalled && !isStreaming;

  return (
    <div
      id={`chat-msg-${m.id}`}
      onClick={
        selectable
          ? () => {
              onToggleSelect?.(m.id);
            }
          : undefined
      }
      className={`msg-row w-full min-w-0 flex items-end gap-2 ${isMe ? 'justify-end' : 'justify-start'} ${
        isFirstInGroup ? 'mt-2.5' : 'mt-[3px]'
      } ${isHighlighted ? 'msg-jump-flash' : ''} ${
        selectable ? 'cursor-pointer rounded-xl px-1.5 py-0.5 transition-colors' : ''
      }`}
      style={
        selectable && isSelected
          ? { background: isDark ? 'rgba(43, 138, 255, 0.14)' : 'rgba(29, 155, 240, 0.10)' }
          : undefined
      }
    >
      {/* Multi-Select Circular Spring Checkbox */}
      {multiSelectMode && (
        <div
          className={`w-6 shrink-0 self-center flex items-center justify-center ${
            isMe ? 'order-first mr-auto' : ''
          }`}
        >
          {selectable && (
            <span
              className="v-rxn-pill w-[18px] h-[18px] rounded-full flex items-center justify-center transition-colors border"
              style={{
                background: isSelected ? 'var(--v-accent)' : 'var(--v-surface)',
                borderColor: isSelected ? 'var(--v-accent)' : 'var(--v-border)',
                color: '#ffffff',
              }}
            >
              {isSelected && <Check size={11} strokeWidth={3} />}
            </span>
          )}
        </div>
      )}

      {/* Retry Failed Message Pill (Left of Self Failed Bubble) */}
      {isMe && m.status === 'failed' && !multiSelectMode && (
        <button
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            onRetry?.(m);
          }}
          title="发送失败 · 点击重新发送"
          className="v-pressable self-center inline-flex items-center gap-1 px-2 py-1 rounded-full text-[10.5px] font-medium text-red-500 cursor-pointer hover:opacity-85 shrink-0"
          style={{ background: 'rgba(239, 68, 68, 0.12)' }}
        >
          <RotateCw size={11} />
          <span>重发</span>
        </button>
      )}
      {/* Telegram Group Peer Avatar: Bottom-aligned on the LAST message in a consecutive group; Self has NO avatar */}
      {!isMe && isGroup && (
        <div className="w-[34px] shrink-0 flex items-end justify-center">
          {isLastInGroup ? (
            <Avatar
              blobHash={sender.avatarBlob}
              mediaBaseUrl={mediaBaseUrl}
              seed={sender.id}
              name={sender.displayName}
              size={34}
              onClick={
                canInspectSender
                  ? (e) => {
                      e.stopPropagation();
                      onInspectSender(sender, e.clientY);
                    }
                  : undefined
              }
              title={canInspectSender ? `查看 ${sender.displayName} 名片与操作` : undefined}
            />
          ) : null}
        </div>
      )}

      {/* Clean Telegram Message Bubble (Double-click to reply, Right-click on bubble ONLY for reactions & menu) */}
      <div
        onDoubleClick={() => {
          if (!isRecalled && !isStreaming) onReply(m);
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          onOpenContextMenu(m, e.clientX, e.clientY);
        }}
        className={`relative min-w-0 max-w-[78%] ${
          animateEnter ? (isMe ? 'v-msg-enter-self' : 'v-msg-enter-peer') : ''
        }`}
      >
          {/* Crisp Telegram Bottom Corner SVG Tail */}
          {showTail && (
            <svg
              width="9"
              height="16"
              viewBox="0 0 9 16"
              aria-hidden="true"
              className={`absolute bottom-0 pointer-events-none select-none ${
                isMe ? '-right-[7px]' : '-left-[7px] -scale-x-100'
              }`}
              style={{ color: bubbleBg }}
            >
              <path
                d="M0 0 L0 16 L9 16 C4.2 14.8 1.4 10.6 0 0 Z"
                fill="currentColor"
              />
            </svg>
          )}

          {/* Bubble Body */}
          <div
            className={`vela-bubble select-text relative ${
              isPureImage ? 'p-0 overflow-hidden' : 'px-3 py-1.5'
            } text-[13.5px] leading-[1.5]`}
            style={{
              background: bubbleBg,
              color: bubbleText,
              borderRadius,
              boxShadow: 'var(--v-bubble-shadow)',
            }}
          >
            {isRecalled ? (
              <div className="flex items-center gap-2 py-0.5">
                <span className="text-xs italic">消息已撤回</span>
                <span className="text-[10.5px] shrink-0" style={{ color: metaColor }}>
                  {timeLabel}
                </span>
              </div>
            ) : isPureImage ? (
              <div className="relative">
                {showInBubbleSender && (
                  <div className="px-3 pt-2 pb-1.5 flex items-center justify-between gap-3">
                    <span
                      onClick={
                        canInspectSender
                          ? (e) => {
                              e.stopPropagation();
                              onInspectSender(sender, e.clientY);
                            }
                          : undefined
                      }
                      className={`text-[12px] font-semibold truncate ${
                        canInspectSender ? 'cursor-pointer hover:underline' : ''
                      }`}
                      style={{ color: senderColor }}
                    >
                      {sender.displayName}
                    </span>
                    {sender.kind === 'bot' && (
                      <span
                        className="text-[10px] font-medium shrink-0"
                        style={{ color: metaColor }}
                      >
                        BOT
                      </span>
                    )}
                  </div>
                )}

                <div className={imageSegs.length > 1 ? 'grid grid-cols-2 gap-0.5' : ''}>
                  {imageSegs.map((imgSeg, si) => {
                    const url = imgSeg.blob_hash
                      ? `${mediaBaseUrl}/media/${imgSeg.blob_hash}`
                      : imgSeg.url || '';
                    if (!url) return null;
                    const title = imgSeg.filename || `图片_${m.numeric_id}`;
                    const galleryIdx = Math.max(
                      0,
                      conversationImages.findIndex((it) => it.url === url)
                    );
                    return (
                      <img
                        key={si}
                        src={url}
                        alt={title}
                        onClick={() =>
                          onOpenLightbox(
                            conversationImages.length > 0
                              ? conversationImages
                              : [{ title, url, blobHash: imgSeg.blob_hash }],
                            galleryIdx
                          )
                        }
                        className={`cursor-zoom-in block object-cover ${
                          imageSegs.length > 1
                            ? 'w-full h-36'
                            : 'max-w-[340px] max-h-[300px] w-auto h-auto'
                        }`}
                      />
                    );
                  })}
                </div>

                {/* Translucent floating timestamp capsule over image bottom-right */}
                <div
                  className="absolute right-2 bottom-2 px-1.5 py-0.5 rounded-full flex items-center gap-1 text-[10.5px] text-white backdrop-blur-[2px]"
                  style={{ background: 'rgba(15, 23, 42, 0.56)' }}
                >
                  {isEssence && (
                    <span className="inline-flex items-center gap-0.5 text-[9.5px] font-medium text-amber-300">
                      <Star size={9.5} fill="currentColor" /> 精华
                    </span>
                  )}
                  <span>{timeLabel}</span>
                  {isMe && <StatusGlyph status={m.status} color="#ffffff" />}
                </div>
              </div>
            ) : (
              <>
                {/* TG In-Bubble Colored Sender Header */}
                {showInBubbleSender && (
                  <div className="flex items-center justify-between gap-3 mb-0.5 min-w-0">
                    <span
                      onClick={
                        canInspectSender
                          ? (e) => {
                              e.stopPropagation();
                              onInspectSender(sender, e.clientY);
                            }
                          : undefined
                      }
                      className={`text-[12px] font-semibold truncate ${
                        canInspectSender ? 'cursor-pointer hover:underline' : ''
                      }`}
                      style={{ color: senderColor }}
                    >
                      {sender.displayName}
                    </span>
                    <div className="flex items-center gap-1 shrink-0">
                      {sender.role === 'owner' && (
                        <span className="text-[10px]" style={{ color: metaColor }}>
                          群主
                        </span>
                      )}
                      {sender.role === 'admin' && (
                        <span className="text-[10px]" style={{ color: metaColor }}>
                          管理
                        </span>
                      )}
                      {sender.kind === 'bot' && (
                        <span
                          className="px-1 rounded text-[9.5px] font-medium"
                          style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                        >
                          BOT
                        </span>
                      )}
                    </div>
                  </div>
                )}

                {/* TG Two-Line Colored Reply Block */}
                {replySeg && (
                  <div
                    onClick={() => {
                      if (replyRef) onJumpToMessage(replyRef.id);
                    }}
                    className={`mb-1.5 px-2.5 py-1 rounded-lg border-l-[3px] min-w-0 ${
                      replyRef ? 'cursor-pointer hover:opacity-85' : ''
                    }`}
                    style={{
                      borderColor: replyColor,
                      background: isMe
                        ? isDark
                          ? 'rgba(255,255,255,0.08)'
                          : 'rgba(29, 155, 240, 0.1)'
                        : isDark
                        ? 'rgba(255,255,255,0.05)'
                        : 'rgba(15, 23, 42, 0.04)',
                    }}
                    title={replyRef ? '点击定位到被引用消息' : undefined}
                  >
                    <div
                      className="text-[11.5px] font-semibold truncate"
                      style={{ color: replyColor }}
                    >
                      {replyRefSender ? replyRefSender.displayName : '引用消息'}
                    </div>
                    <div
                      className="text-[11.5px] truncate"
                      style={{ color: isDark ? 'rgba(241,245,249,0.78)' : 'var(--v-text-sec)' }}
                    >
                      {replyRef ? plainPreview(replyRef.segments).slice(0, 72) : '原消息已不可见'}
                    </div>
                  </div>
                )}

                {/* Text Body (Single-line inline timestamp vs Rich Markdown block) */}
                {isCompactSingleLine ? (
                  <div className="flex items-end gap-2.5 flex-wrap">
                    <div className="min-w-0">
                      <MarkdownView
                        source={textSource}
                        onAccent={mdOnAccent}
                        streaming={false}
                        onCopyToast={onCopyToast}
                      />
                    </div>
                    <span
                      className="ml-auto flex items-center gap-1 text-[10.5px] leading-none pb-[2px] shrink-0 select-none"
                      style={{ color: metaColor }}
                    >
                      {isEssence && (
                        <span
                          className="inline-flex items-center gap-0.5 px-1 py-[1px] rounded text-[9.5px] font-medium"
                          style={{ background: 'rgba(245, 158, 11, 0.16)', color: '#d97706' }}
                        >
                          <Star size={9} fill="currentColor" /> 精华
                        </span>
                      )}
                      {m.edited_at && <span className="text-[10px] opacity-80">已编辑</span>}
                      <span>{timeLabel}</span>
                      {isMe && <StatusGlyph status={m.status} color={metaColor} />}
                    </span>
                  </div>
                ) : (
                  <>
                    {(textSource || isStreaming) && (
                      <MarkdownView
                        source={textSource}
                        onAccent={mdOnAccent}
                        streaming={isStreaming}
                        onCopyToast={onCopyToast}
                      />
                    )}

                    {/* Inline Images with Caption */}
                    {imageSegs.length > 0 && (
                      <div
                        className={`mt-1.5 rounded-xl overflow-hidden ${
                          imageSegs.length > 1 ? 'grid grid-cols-2 gap-1' : ''
                        }`}
                      >
                        {imageSegs.map((imgSeg, si) => {
                          const url = imgSeg.blob_hash
                            ? `${mediaBaseUrl}/media/${imgSeg.blob_hash}`
                            : imgSeg.url || '';
                          if (!url) return null;
                          const title = imgSeg.filename || `图片_${m.numeric_id}`;
                          const galleryIdx = Math.max(
                            0,
                            conversationImages.findIndex((it) => it.url === url)
                          );
                          return (
                            <img
                              key={si}
                              src={url}
                              alt={title}
                              onClick={() =>
                                onOpenLightbox(
                                  conversationImages.length > 0
                                    ? conversationImages
                                    : [{ title, url, blobHash: imgSeg.blob_hash }],
                                  galleryIdx
                                )
                              }
                              className={`cursor-zoom-in block object-contain rounded-lg ${
                                imageSegs.length > 1 ? 'w-full h-32 object-cover' : 'max-w-full max-h-[260px]'
                              }`}
                            />
                          );
                        })}
                      </div>
                    )}

                    {/* File Attachment Cards */}
                    {fileSegs.map((fSeg, fi) => (
                      <div
                        key={fi}
                        className="mt-1.5 px-2.5 py-2 rounded-xl flex items-center justify-between gap-2.5 text-xs"
                        style={{
                          background: isMe
                            ? isDark
                              ? 'rgba(255,255,255,0.09)'
                              : 'rgba(29, 155, 240, 0.11)'
                            : 'var(--v-input-bg)',
                        }}
                      >
                        <div
                          onClick={() => onOpenBlob(fSeg.blob_hash, fSeg.filename)}
                          className="min-w-0 flex-1 cursor-pointer hover:underline truncate"
                          title="点击使用系统默认程序打开"
                        >
                          📄 {fSeg.filename}{' '}
                          <span className="opacity-70">({(fSeg.size / 1024).toFixed(1)} KB)</span>
                        </div>
                        <div className="flex items-center gap-1 shrink-0">
                          <button
                            type="button"
                            onClick={() => onOpenBlob(fSeg.blob_hash, fSeg.filename)}
                            title="打开文件"
                            className="p-1 rounded hover:bg-black/10 cursor-pointer"
                          >
                            <ExternalLink size={12} />
                          </button>
                          <button
                            type="button"
                            onClick={() => onSaveBlob(fSeg.blob_hash, fSeg.filename)}
                            title="另存为"
                            className="p-1 rounded hover:bg-black/10 cursor-pointer"
                          >
                            <Download size={12} />
                          </button>
                        </div>
                      </div>
                    ))}

                    {/* Voice / Audio Record Players */}
                    {recordSegs.map((rSeg, ri) => {
                      const url = rSeg.blob_hash
                        ? `${mediaBaseUrl}/media/${rSeg.blob_hash}`
                        : rSeg.url || '';
                      return (
                        <div
                          key={ri}
                          className="mt-1.5 px-2.5 py-2 rounded-xl flex items-center gap-2 text-xs"
                          style={{
                            background: isMe
                              ? isDark
                                ? 'rgba(255,255,255,0.09)'
                                : 'rgba(29, 155, 240, 0.11)'
                              : 'var(--v-input-bg)',
                          }}
                        >
                          <span className="shrink-0">🎙️</span>
                          {url ? (
                            <audio controls preload="metadata" src={url} className="h-8 max-w-[230px]" />
                          ) : (
                            <span className="opacity-75">语音消息</span>
                          )}
                          {rSeg.blob_hash && (
                            <button
                              type="button"
                              onClick={() => onSaveBlob(rSeg.blob_hash, rSeg.filename || 'voice.mp3')}
                              title="保存语音"
                              className="p-1 rounded hover:bg-black/10 cursor-pointer shrink-0"
                            >
                              <Download size={12} />
                            </button>
                          )}
                        </div>
                      );
                    })}

                    {/* Short Video Players */}
                    {videoSegs.map((vSeg, vi) => {
                      const url = vSeg.blob_hash
                        ? `${mediaBaseUrl}/media/${vSeg.blob_hash}`
                        : vSeg.url || '';
                      return (
                        <div key={vi} className="mt-1.5 relative">
                          {url ? (
                            <video
                              controls
                              preload="metadata"
                              src={url}
                              className="max-w-[320px] max-h-[260px] rounded-xl bg-black/85 block"
                            />
                          ) : (
                            <div
                              className="px-2.5 py-2 rounded-xl text-xs"
                              style={{ background: 'var(--v-input-bg)' }}
                            >
                              🎬 视频消息 ({vSeg.filename || 'video.mp4'})
                            </div>
                          )}
                        </div>
                      );
                    })}

                    {/* Rich Share / JSON / XML / Music / Location Cards */}
                    {cardSegs.map((cSeg, ci) => (
                      <div
                        key={ci}
                        onClick={() => {
                          if (cSeg.url) void openExternalUrl(cSeg.url);
                        }}
                        className={`mt-1.5 p-2.5 rounded-xl border-l-[3px] text-xs space-y-1 ${
                          cSeg.url ? 'cursor-pointer hover:opacity-90' : ''
                        }`}
                        style={{
                          borderColor: 'var(--v-accent)',
                          background: isMe
                            ? isDark
                              ? 'rgba(255,255,255,0.08)'
                              : 'rgba(29, 155, 240, 0.1)'
                            : isDark
                            ? 'rgba(255,255,255,0.05)'
                            : 'rgba(15, 23, 42, 0.04)',
                        }}
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span className="font-semibold truncate">{cSeg.title}</span>
                          <span
                            className="px-1.5 py-0.5 rounded text-[9.5px] uppercase shrink-0"
                            style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                          >
                            {cSeg.card_type}
                          </span>
                        </div>
                        {cSeg.content && (
                          <div className="text-[11.5px] opacity-80 line-clamp-3 break-words">
                            {cSeg.content}
                          </div>
                        )}
                        {cSeg.url && (
                          <div
                            className="text-[10.5px] truncate flex items-center gap-1"
                            style={{ color: 'var(--v-accent-text)' }}
                          >
                            <ExternalLink size={10} className="shrink-0" />
                            <span className="truncate">{cSeg.url}</span>
                          </div>
                        )}
                      </div>
                    ))}

                    {/* Forwarded Messages Preview (Clickable -> Full Reader Modal) */}
                    {forwardSegs.map((fwSeg, fi) => (
                      <div
                        key={fi}
                        onClick={(e) => {
                          e.stopPropagation();
                          onOpenForward?.(fwSeg.nodes, '合并转发聊天记录');
                        }}
                        title="点击查看完整合并转发内容"
                        className="mt-1.5 p-2.5 rounded-xl text-xs space-y-1 border-l-[3px] cursor-pointer transition-opacity hover:opacity-85"
                        style={{
                          borderColor: 'var(--v-accent)',
                          background: isDark ? 'rgba(255,255,255,0.06)' : 'rgba(15,23,42,0.04)',
                        }}
                      >
                        <div className="font-semibold flex items-center justify-between gap-2">
                          <span>合并转发聊天记录</span>
                          <span className="text-[10.5px] font-normal opacity-75">
                            {fwSeg.nodes.length} 条
                          </span>
                        </div>
                        {fwSeg.nodes.slice(0, 4).map((n, ni) => (
                          <div key={ni} className="truncate opacity-85 text-[11.5px]">
                            {n.sender_name}: {plainPreview(n.content)}
                          </div>
                        ))}
                        <div
                          className="pt-1 mt-1 flex items-center justify-between text-[10.5px] font-medium"
                          style={{
                            borderTop: '1px solid var(--v-border-subtle)',
                            color: 'var(--v-accent-text)',
                          }}
                        >
                          <span>查看全部 {fwSeg.nodes.length} 条内容</span>
                          <ChevronRight size={11.5} />
                        </div>
                      </div>
                    ))}

                    {/* Bottom In-Bubble Footer: Reactions (left) + Essence/Timestamp/Status (right) */}
                    <div className="mt-1 flex items-end justify-between gap-2.5 min-h-[15px]">
                      <div className="flex flex-wrap gap-1">
                        {Array.from(rxnSummary.entries()).map(([em, info]) => (
                          <button
                            key={em}
                            type="button"
                            onClick={() => onToggleReaction(m.id, em)}
                            title={info.byMe ? '点击取消回应' : '点击 +1 回应'}
                            className="v-rxn-pill px-1.5 py-0.5 rounded-full text-[11px] leading-none flex items-center gap-1 cursor-pointer hover:brightness-95"
                            style={{
                              background: info.byMe
                                ? 'var(--v-accent)'
                                : isDark
                                ? 'rgba(255,255,255,0.09)'
                                : 'rgba(29, 155, 240, 0.12)',
                              color: info.byMe ? '#ffffff' : 'var(--v-accent-text)',
                            }}
                          >
                            <span>{em}</span>
                            <span className="text-[10px] font-medium">{info.count}</span>
                          </button>
                        ))}
                      </div>

                      <div
                        className="ml-auto flex items-center gap-1 text-[10.5px] leading-none shrink-0 select-none"
                        style={{ color: metaColor }}
                      >
                        {isEssence && (
                          <span
                            className="inline-flex items-center gap-0.5 px-1 py-[1px] rounded text-[9.5px] font-medium"
                            style={{ background: 'rgba(245, 158, 11, 0.16)', color: '#d97706' }}
                          >
                            <Star size={9} fill="currentColor" /> 精华
                          </span>
                        )}
                        {isStreaming && (
                          <span className="text-[10px] mr-0.5" style={{ color: 'var(--v-accent-text)' }}>
                            流式生成中
                          </span>
                        )}
                        {m.edited_at && !isStreaming && (
                          <span className="text-[10px] opacity-80">已编辑</span>
                        )}
                        <span>{timeLabel}</span>
                        {isMe && !isStreaming && <StatusGlyph status={m.status} color={metaColor} />}
                      </div>
                    </div>
                  </>
                )}
              </>
            )}
          </div>
      </div>
    </div>
  );
}
