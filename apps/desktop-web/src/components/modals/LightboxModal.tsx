import { useEffect, useState } from 'react';
import { ChevronLeft, ChevronRight, Download, RotateCcw, X, ZoomIn, ZoomOut } from 'lucide-react';
import { pickSaveFilePath, saveBlobToFile } from '../../api';
import type { LightboxImageItem } from '../ChatView';

export function LightboxModal({
  items,
  initialIndex,
  isExiting = false,
  onClose,
  onToast,
}: {
  items: LightboxImageItem[];
  initialIndex: number;
  isExiting?: boolean;
  onClose: () => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}) {
  const [idx, setIdx] = useState(Math.max(0, Math.min(items.length - 1, initialIndex)));
  const [scale, setScale] = useState(1);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const [dragging, setDragging] = useState(false);
  const [dragOrigin, setDragOrigin] = useState({ px: 0, py: 0, ox: 0, oy: 0 });

  const item = items[idx] || items[0];

  const resetView = () => {
    setScale(1);
    setPan({ x: 0, y: 0 });
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'ArrowLeft' && items.length > 1) {
        setIdx((i) => (i - 1 + items.length) % items.length);
        resetView();
      } else if (e.key === 'ArrowRight' && items.length > 1) {
        setIdx((i) => (i + 1) % items.length);
        resetView();
      } else if (e.key === '+' || e.key === '=') {
        setScale((s) => Math.min(4, Number((s + 0.25).toFixed(2))));
      } else if (e.key === '-') {
        setScale((s) => Math.max(0.5, Number((s - 0.25).toFixed(2))));
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [items.length]);

  const handleSaveAs = async () => {
    if (!item) return;
    if (item.blobHash) {
      try {
        const dest = await pickSaveFilePath(item.title.includes('.') ? item.title : `${item.title}.png`);
        if (!dest) return;
        await saveBlobToFile(item.blobHash, dest);
        onToast(`图片已保存到 ${dest}`, 'success');
      } catch (err) {
        onToast(`保存图片失败: ${String(err)}`, 'error');
      }
    } else {
      window.open(item.url, '_blank');
    }
  };

  if (!item) return null;

  return (
    <div
      className={`w-[92%] max-w-[900px] h-[84vh] max-h-[700px] rounded-2xl shadow-2xl overflow-hidden flex flex-col ${
        isExiting ? 'v-modal-exit' : 'v-modal-enter'
      }`}
      style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
      onClick={(e) => e.stopPropagation()}
    >
      <div
        className="px-4 py-2.5 shrink-0 flex items-center justify-between gap-3 text-xs"
        style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
      >
        <div className="flex items-center gap-2 min-w-0">
          <span className="font-semibold truncate">{item.title}</span>
          {items.length > 1 && (
            <span className="text-[11px] shrink-0" style={{ color: 'var(--v-text-muted)' }}>
              ({idx + 1} / {items.length})
            </span>
          )}
        </div>
        <div className="flex items-center gap-1.5 shrink-0">
          <button
            type="button"
            onClick={() => setScale((s) => Math.max(0.5, Number((s - 0.25).toFixed(2))))}
            title="缩小"
            className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
            style={{ color: 'var(--v-text-sec)' }}
          >
            <ZoomOut size={15} />
          </button>
          <span className="w-11 text-center font-mono text-[11px]" style={{ color: 'var(--v-text-sec)' }}>
            {Math.round(scale * 100)}%
          </span>
          <button
            type="button"
            onClick={() => setScale((s) => Math.min(4, Number((s + 0.25).toFixed(2))))}
            title="放大"
            className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
            style={{ color: 'var(--v-text-sec)' }}
          >
            <ZoomIn size={15} />
          </button>
          <button
            type="button"
            onClick={resetView}
            title="重置缩放"
            className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
            style={{ color: 'var(--v-text-sec)' }}
          >
            <RotateCcw size={14} />
          </button>
          <button
            type="button"
            onClick={() => void handleSaveAs()}
            className="px-2.5 py-1 rounded-lg flex items-center gap-1 cursor-pointer hover:opacity-85"
            style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
          >
            <Download size={13} /> 另存为
          </button>
          <button
            type="button"
            onClick={onClose}
            className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5 ml-1"
            style={{ color: 'var(--v-text-muted)' }}
          >
            <X size={15} />
          </button>
        </div>
      </div>

      <div
        className="relative flex-1 min-h-0 overflow-hidden flex items-center justify-center select-none"
        style={{
          background: 'var(--v-canvas)',
          cursor: scale > 1 ? (dragging ? 'grabbing' : 'grab') : 'default',
        }}
        onWheel={(e) => {
          e.preventDefault();
          const delta = e.deltaY < 0 ? 0.2 : -0.2;
          setScale((s) => {
            const next = Math.max(0.5, Math.min(4, Number((s + delta).toFixed(2))));
            if (next <= 1) setPan({ x: 0, y: 0 });
            return next;
          });
        }}
        onMouseDown={(e) => {
          if (scale <= 1) return;
          setDragging(true);
          setDragOrigin({ px: e.clientX, py: e.clientY, ox: pan.x, oy: pan.y });
        }}
        onMouseMove={(e) => {
          if (!dragging) return;
          setPan({ x: dragOrigin.ox + (e.clientX - dragOrigin.px), y: dragOrigin.oy + (e.clientY - dragOrigin.py) });
        }}
        onMouseUp={() => setDragging(false)}
        onMouseLeave={() => setDragging(false)}
      >
        <img
          src={item.url}
          alt={item.title}
          draggable={false}
          className={`max-w-full max-h-full object-contain ${
            dragging ? 'transition-none' : 'transition-transform duration-150 ease-out'
          }`}
          style={{
            transform: `translate(${pan.x}px, ${pan.y}px) scale(${scale})`,
          }}
        />

        {items.length > 1 && (
          <>
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                setIdx((i) => (i - 1 + items.length) % items.length);
                resetView();
              }}
              className="absolute left-3 top-1/2 -translate-y-1/2 w-9 h-9 rounded-full flex items-center justify-center text-white cursor-pointer hover:opacity-90"
              style={{ background: 'rgba(15, 23, 42, 0.55)' }}
            >
              <ChevronLeft size={18} />
            </button>
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                setIdx((i) => (i + 1) % items.length);
                resetView();
              }}
              className="absolute right-3 top-1/2 -translate-y-1/2 w-9 h-9 rounded-full flex items-center justify-center text-white cursor-pointer hover:opacity-90"
              style={{ background: 'rgba(15, 23, 42, 0.55)' }}
            >
              <ChevronRight size={18} />
            </button>
          </>
        )}
      </div>
    </div>
  );
}
