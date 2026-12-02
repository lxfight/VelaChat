import { useMemo } from 'react';
import { Copy, Download, ExternalLink, Layers, X } from 'lucide-react';
import {
  type ForwardNode,
  type MessageSegment,
  plainPreview,
} from '../types';
import { actorAccentColor } from '../entities';
import { openBlobFile, openExternalUrl, pickSaveFilePath, saveBlobToFile } from '../api';
import { Avatar } from './Avatar';
import { MarkdownView } from '../markdown';
import type { LightboxImageItem } from './ChatView';

interface ForwardDetailModalProps {
  nodes: ForwardNode[];
  title?: string;
  mediaBaseUrl: string;
  isDark: boolean;
  isExiting?: boolean;
  onClose: () => void;
  onOpenLightbox: (items: LightboxImageItem[], index: number) => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

export function ForwardDetailModal({
  nodes,
  title,
  mediaBaseUrl,
  isDark,
  isExiting = false,
  onClose,
  onOpenLightbox,
  onToast,
}: ForwardDetailModalProps) {
  const galleryImages = useMemo<LightboxImageItem[]>(() => {
    const out: LightboxImageItem[] = [];
    nodes.forEach((n, ni) => {
      n.content.forEach((seg, si) => {
        if (seg.type === 'image') {
          const url = seg.blob_hash ? `${mediaBaseUrl}/media/${seg.blob_hash}` : seg.url || '';
          if (url) {
            out.push({
              title: seg.filename || `${n.sender_name}_图片_${ni + 1}_${si + 1}`,
              url,
              blobHash: seg.blob_hash,
            });
          }
        }
      });
    });
    return out;
  }, [nodes, mediaBaseUrl]);

  const handleCopyAll = async () => {
    const lines = nodes.map((n) => `${n.sender_name}: ${plainPreview(n.content)}`);
    try {
      await navigator.clipboard.writeText(lines.join('\n'));
      onToast(`已复制全部 ${nodes.length} 条转发内容`, 'success');
    } catch {
      onToast('复制失败', 'error');
    }
  };

  const handleOpenBlob = async (blobHash: string | null, filename: string) => {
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

  const handleSaveBlob = async (blobHash: string | null, filename: string) => {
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
      className={`w-[92%] max-w-[620px] max-h-[82vh] flex flex-col rounded-2xl shadow-2xl overflow-hidden ${
        isExiting ? 'v-modal-exit' : 'v-modal-enter'
      }`}
      style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
      onClick={(e) => e.stopPropagation()}
    >
      {/* Header */}
      <div
        className="px-5 py-3.5 shrink-0 flex items-center justify-between gap-2"
        style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
      >
        <div className="flex items-center gap-2 min-w-0">
          <Layers size={16} style={{ color: 'var(--v-accent)' }} className="shrink-0" />
          <span className="text-sm font-semibold truncate">{title || '合并转发聊天记录'}</span>
          <span
            className="px-2 py-0.5 rounded-full text-[10.5px] shrink-0"
            style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-muted)' }}
          >
            共 {nodes.length} 条
          </span>
        </div>
        <div className="flex items-center gap-1.5 shrink-0">
          <button
            type="button"
            onClick={() => void handleCopyAll()}
            className="v-pressable inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-[11px] cursor-pointer hover:opacity-85"
            style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
          >
            <Copy size={11.5} /> 复制全文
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

      {/* Node List */}
      <div
        className="flex-1 min-h-0 overflow-y-auto vela-scroll p-5 space-y-3"
        style={{ background: 'var(--v-canvas)' }}
      >
        {nodes.length === 0 ? (
          <div className="py-12 text-center text-xs" style={{ color: 'var(--v-text-muted)' }}>
            该合并转发消息暂无内容
          </div>
        ) : (
          nodes.map((node, ni) => {
            const seed = node.sender_numeric_id ? String(node.sender_numeric_id) : node.sender_name;
            const nameColor = actorAccentColor(seed, isDark);
            const textSource = node.content
              .map((s) => {
                if (s.type === 'text') return s.text;
                if (s.type === 'at') return s.is_all ? '**@全体成员** ' : `**@${s.display || s.target_id}** `;
                if (s.type === 'face') return `[表情:${s.id}]`;
                if (s.type === 'poke') return '[戳一戳]';
                return '';
              })
              .join('');
            const imageSegs = node.content.filter(
              (s): s is Extract<MessageSegment, { type: 'image' }> => s.type === 'image'
            );
            const fileSegs = node.content.filter(
              (s): s is Extract<MessageSegment, { type: 'file' }> => s.type === 'file'
            );
            const recordSegs = node.content.filter(
              (s): s is Extract<MessageSegment, { type: 'record' }> => s.type === 'record'
            );
            const videoSegs = node.content.filter(
              (s): s is Extract<MessageSegment, { type: 'video' }> => s.type === 'video'
            );
            const cardSegs = node.content.filter(
              (s): s is Extract<MessageSegment, { type: 'card' }> => s.type === 'card'
            );
            const nestedFwSegs = node.content.filter(
              (s): s is Extract<MessageSegment, { type: 'forward' }> => s.type === 'forward'
            );

            return (
              <div
                key={ni}
                className="flex items-start gap-2.5 p-3 rounded-xl"
                style={{
                  background: 'var(--v-modal-bg)',
                  border: '1px solid var(--v-border-subtle)',
                }}
              >
                <Avatar
                  blobHash={null}
                  mediaBaseUrl={mediaBaseUrl}
                  seed={seed}
                  name={node.sender_name || '成员'}
                  size={32}
                />
                <div className="flex-1 min-w-0 space-y-1.5 text-[13px] select-text">
                  <div className="flex items-center gap-2">
                    <span className="text-xs font-semibold truncate" style={{ color: nameColor }}>
                      {node.sender_name || '匿名成员'}
                    </span>
                    {node.sender_numeric_id > 0 && (
                      <span className="text-[10px] font-mono" style={{ color: 'var(--v-text-muted)' }}>
                        {node.sender_numeric_id}
                      </span>
                    )}
                  </div>

                  {textSource.trim() && (
                    <MarkdownView
                      source={textSource}
                      onAccent={false}
                      streaming={false}
                      onCopyToast={(msg) => onToast(msg, 'success')}
                    />
                  )}

                  {imageSegs.length > 0 && (
                    <div className={imageSegs.length > 1 ? 'grid grid-cols-2 gap-1.5' : ''}>
                      {imageSegs.map((imgSeg, si) => {
                        const url = imgSeg.blob_hash
                          ? `${mediaBaseUrl}/media/${imgSeg.blob_hash}`
                          : imgSeg.url || '';
                        if (!url) return null;
                        const label = imgSeg.filename || `${node.sender_name}_图片_${ni + 1}`;
                        const galleryIdx = Math.max(
                          0,
                          galleryImages.findIndex((it) => it.url === url)
                        );
                        return (
                          <img
                            key={si}
                            src={url}
                            alt={label}
                            onClick={() =>
                              onOpenLightbox(
                                galleryImages.length > 0
                                  ? galleryImages
                                  : [{ title: label, url, blobHash: imgSeg.blob_hash }],
                                galleryIdx
                              )
                            }
                            className="cursor-zoom-in block rounded-lg max-w-full max-h-[240px] object-contain"
                          />
                        );
                      })}
                    </div>
                  )}

                  {fileSegs.map((fSeg, fi) => (
                    <div
                      key={fi}
                      className="px-2.5 py-1.5 rounded-lg flex items-center justify-between gap-2 text-xs"
                      style={{ background: 'var(--v-input-bg)' }}
                    >
                      <span
                        onClick={() => void handleOpenBlob(fSeg.blob_hash, fSeg.filename)}
                        className="truncate cursor-pointer hover:underline"
                      >
                        📄 {fSeg.filename} ({(fSeg.size / 1024).toFixed(1)} KB)
                      </span>
                      <div className="flex items-center gap-1 shrink-0">
                        <button
                          type="button"
                          onClick={() => void handleOpenBlob(fSeg.blob_hash, fSeg.filename)}
                          className="p-1 rounded hover:bg-black/10 cursor-pointer"
                          title="打开文件"
                        >
                          <ExternalLink size={12} />
                        </button>
                        <button
                          type="button"
                          onClick={() => void handleSaveBlob(fSeg.blob_hash, fSeg.filename)}
                          className="p-1 rounded hover:bg-black/10 cursor-pointer"
                          title="另存为"
                        >
                          <Download size={12} />
                        </button>
                      </div>
                    </div>
                  ))}

                  {recordSegs.map((rSeg, ri) => {
                    const url = rSeg.blob_hash
                      ? `${mediaBaseUrl}/media/${rSeg.blob_hash}`
                      : rSeg.url || '';
                    return (
                      <div
                        key={ri}
                        className="px-2.5 py-1.5 rounded-lg flex items-center gap-2 text-xs"
                        style={{ background: 'var(--v-input-bg)' }}
                      >
                        <span>🎙️</span>
                        {url ? (
                          <audio controls preload="metadata" src={url} className="h-8 max-w-[260px]" />
                        ) : (
                          <span className="opacity-75">语音消息</span>
                        )}
                      </div>
                    );
                  })}

                  {videoSegs.map((vSeg, vi) => {
                    const url = vSeg.blob_hash
                      ? `${mediaBaseUrl}/media/${vSeg.blob_hash}`
                      : vSeg.url || '';
                    return url ? (
                      <video
                        key={vi}
                        controls
                        preload="metadata"
                        src={url}
                        className="max-w-full max-h-[240px] rounded-lg bg-black/85 block"
                      />
                    ) : (
                      <div
                        key={vi}
                        className="px-2.5 py-1.5 rounded-lg text-xs"
                        style={{ background: 'var(--v-input-bg)' }}
                      >
                        🎬 视频消息 ({vSeg.filename || 'video.mp4'})
                      </div>
                    );
                  })}

                  {cardSegs.map((cSeg, ci) => (
                    <div
                      key={ci}
                      onClick={() => {
                        if (cSeg.url) void openExternalUrl(cSeg.url);
                      }}
                      className={`p-2.5 rounded-lg border-l-[3px] text-xs space-y-1 ${
                        cSeg.url ? 'cursor-pointer hover:opacity-90' : ''
                      }`}
                      style={{ borderColor: 'var(--v-accent)', background: 'var(--v-input-bg)' }}
                    >
                      <div className="font-semibold truncate">{cSeg.title}</div>
                      {cSeg.content && (
                        <div className="text-[11px] opacity-80 line-clamp-3 break-words">
                          {cSeg.content}
                        </div>
                      )}
                      {cSeg.url && (
                        <div className="text-[10.5px] truncate" style={{ color: 'var(--v-accent-text)' }}>
                          {cSeg.url}
                        </div>
                      )}
                    </div>
                  ))}

                  {nestedFwSegs.map((nf, nfi) => (
                    <div
                      key={nfi}
                      className="p-2 rounded-lg border-l-[2.5px] text-xs space-y-0.5"
                      style={{ borderColor: 'var(--v-accent)', background: 'var(--v-input-bg)' }}
                    >
                      <div className="font-medium text-[11px]">嵌套合并转发 ({nf.nodes.length} 条)</div>
                      {nf.nodes.slice(0, 3).map((sn, sni) => (
                        <div key={sni} className="truncate opacity-80 text-[11px]">
                          {sn.sender_name}: {plainPreview(sn.content)}
                        </div>
                      ))}
                    </div>
                  ))}
                </div>
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
