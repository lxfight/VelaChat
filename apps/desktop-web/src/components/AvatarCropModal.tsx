import React, { useCallback, useEffect, useRef, useState } from 'react';
import { RotateCw, RotateCcw, Upload, X, ZoomIn, ZoomOut, Trash2 } from 'lucide-react';
import { importBlobBase64 } from '../api';
import { Avatar } from './Avatar';

const STAGE_SIZE = 248;
const CROP_DIAMETER = 216;
const EXPORT_SIZE = 256;

interface AvatarCropModalProps {
  title?: string;
  currentBlobHash: string | null;
  mediaBaseUrl: string;
  seed: string;
  name: string;
  onSave: (blobHash: string | null) => Promise<void> | void;
  onClose: () => void;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

export function AvatarCropModal({
  title = '自定义裁剪头像',
  currentBlobHash,
  mediaBaseUrl,
  seed,
  name,
  onSave,
  onClose,
  onToast,
}: AvatarCropModalProps) {
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const stageCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const previewLgRef = useRef<HTMLCanvasElement | null>(null);
  const previewSmRef = useRef<HTMLCanvasElement | null>(null);
  const imgRef = useRef<HTMLImageElement | null>(null);

  const [imageSrc, setImageSrc] = useState<string | null>(null);
  const [imgSize, setImgSize] = useState<{ w: number; h: number } | null>(null);
  const [zoom, setZoom] = useState(1);
  const [rotation, setRotation] = useState(0); // 0, 90, 180, 270
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const [dragging, setDragging] = useState(false);
  const [saving, setSaving] = useState(false);
  const dragStartRef = useRef<{ px: number; py: number; ox: number; oy: number } | null>(null);

  const getEffSize = useCallback(
    (rot = rotation) => {
      if (!imgSize) return { ew: 1, eh: 1 };
      const swapped = rot % 180 !== 0;
      return swapped ? { ew: imgSize.h, eh: imgSize.w } : { ew: imgSize.w, eh: imgSize.h };
    },
    [imgSize, rotation]
  );

  const clampOffset = useCallback(
    (ox: number, oy: number, nextZoom = zoom, nextRot = rotation) => {
      if (!imgSize) return { x: 0, y: 0 };
      const { ew, eh } = getEffSize(nextRot);
      const baseScale = Math.max(CROP_DIAMETER / ew, CROP_DIAMETER / eh);
      const scale = baseScale * nextZoom;
      const maxX = Math.max(0, (ew * scale - CROP_DIAMETER) / 2);
      const maxY = Math.max(0, (eh * scale - CROP_DIAMETER) / 2);
      return {
        x: Math.max(-maxX, Math.min(maxX, ox)),
        y: Math.max(-maxY, Math.min(maxY, oy)),
      };
    },
    [imgSize, zoom, rotation, getEffSize]
  );

  // Load selected image data URL into HTMLImageElement
  useEffect(() => {
    if (!imageSrc) {
      imgRef.current = null;
      setImgSize(null);
      return;
    }
    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => {
      imgRef.current = img;
      setImgSize({ w: img.naturalWidth || img.width, h: img.naturalHeight || img.height });
      setZoom(1);
      setRotation(0);
      setOffset({ x: 0, y: 0 });
    };
    img.onerror = () => {
      onToast('无法解码该图片，请选择 PNG / JPG / WebP 格式图片', 'error');
      setImageSrc(null);
    };
    img.src = imageSrc;
  }, [imageSrc, onToast]);

  // Draw stage + live circular previews whenever transform changes
  useEffect(() => {
    const img = imgRef.current;
    const canvas = stageCanvasRef.current;
    if (!img || !imgSize || !canvas) return;

    const dpr = window.devicePixelRatio || 1;
    canvas.width = STAGE_SIZE * dpr;
    canvas.height = STAGE_SIZE * dpr;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const { ew, eh } = getEffSize();
    const baseScale = Math.max(CROP_DIAMETER / ew, CROP_DIAMETER / eh);
    const scale = baseScale * zoom;

    ctx.save();
    ctx.scale(dpr, dpr);
    ctx.clearRect(0, 0, STAGE_SIZE, STAGE_SIZE);

    // Subtle checkerboard background for transparent PNGs
    ctx.fillStyle = '#18181b';
    ctx.fillRect(0, 0, STAGE_SIZE, STAGE_SIZE);

    // Draw transformed image
    ctx.save();
    ctx.translate(STAGE_SIZE / 2 + offset.x, STAGE_SIZE / 2 + offset.y);
    ctx.rotate((rotation * Math.PI) / 180);
    ctx.scale(scale, scale);
    ctx.drawImage(img, -imgSize.w / 2, -imgSize.h / 2);
    ctx.restore();

    // Draw dimmed mask outside the circular crop viewport using even-odd rule
    ctx.save();
    ctx.fillStyle = 'rgba(0, 0, 0, 0.56)';
    ctx.beginPath();
    ctx.rect(0, 0, STAGE_SIZE, STAGE_SIZE);
    ctx.arc(STAGE_SIZE / 2, STAGE_SIZE / 2, CROP_DIAMETER / 2, 0, Math.PI * 2, true);
    ctx.fill('evenodd');
    ctx.restore();

    // Crisp circular crop ring
    ctx.save();
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.92)';
    ctx.lineWidth = 1.75;
    ctx.beginPath();
    ctx.arc(STAGE_SIZE / 2, STAGE_SIZE / 2, CROP_DIAMETER / 2, 0, Math.PI * 2);
    ctx.stroke();

    // Subtle rule-of-thirds crosshair while dragging
    if (dragging) {
      ctx.strokeStyle = 'rgba(255, 255, 255, 0.28)';
      ctx.lineWidth = 0.8;
      ctx.beginPath();
      ctx.arc(STAGE_SIZE / 2, STAGE_SIZE / 2, CROP_DIAMETER / 2, 0, Math.PI * 2);
      ctx.clip();
      const left = (STAGE_SIZE - CROP_DIAMETER) / 2;
      const third = CROP_DIAMETER / 3;
      ctx.beginPath();
      ctx.moveTo(left + third, left);
      ctx.lineTo(left + third, left + CROP_DIAMETER);
      ctx.moveTo(left + third * 2, left);
      ctx.lineTo(left + third * 2, left + CROP_DIAMETER);
      ctx.moveTo(left, left + third);
      ctx.lineTo(left + CROP_DIAMETER, left + third);
      ctx.moveTo(left, left + third * 2);
      ctx.lineTo(left + CROP_DIAMETER, left + third * 2);
      ctx.stroke();
    }
    ctx.restore();
    ctx.restore();

    // Render live circular previews (56px & 28px)
    const drawPreview = (target: HTMLCanvasElement | null, px: number) => {
      if (!target) return;
      target.width = px * dpr;
      target.height = px * dpr;
      const pctx = target.getContext('2d');
      if (!pctx) return;
      const ratio = px / CROP_DIAMETER;
      pctx.save();
      pctx.scale(dpr, dpr);
      pctx.clearRect(0, 0, px, px);
      pctx.beginPath();
      pctx.arc(px / 2, px / 2, px / 2, 0, Math.PI * 2);
      pctx.clip();
      pctx.translate(px / 2 + offset.x * ratio, px / 2 + offset.y * ratio);
      pctx.rotate((rotation * Math.PI) / 180);
      pctx.scale(scale * ratio, scale * ratio);
      pctx.drawImage(img, -imgSize.w / 2, -imgSize.h / 2);
      pctx.restore();
    };
    drawPreview(previewLgRef.current, 56);
    drawPreview(previewSmRef.current, 28);
  }, [imgSize, zoom, rotation, offset, dragging, getEffSize]);

  const loadFile = (file: File) => {
    if (!file.type.startsWith('image/')) {
      onToast('请选择图片文件（PNG / JPG / WebP / GIF）', 'error');
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === 'string') {
        setImageSrc(reader.result);
      }
    };
    reader.onerror = () => onToast('读取本地图片失败', 'error');
    reader.readAsDataURL(file);
  };

  const handleFileChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (file) loadFile(file);
    e.target.value = '';
  };

  const handlePointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!imgSize) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    setDragging(true);
    dragStartRef.current = { px: e.clientX, py: e.clientY, ox: offset.x, oy: offset.y };
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!dragging || !dragStartRef.current) return;
    const dx = e.clientX - dragStartRef.current.px;
    const dy = e.clientY - dragStartRef.current.py;
    setOffset(clampOffset(dragStartRef.current.ox + dx, dragStartRef.current.oy + dy));
  };

  const handlePointerUp = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (dragging) {
      try {
        e.currentTarget.releasePointerCapture(e.pointerId);
      } catch {
        // ignore
      }
      setDragging(false);
      dragStartRef.current = null;
    }
  };

  const handleWheel = (e: React.WheelEvent<HTMLCanvasElement>) => {
    if (!imgSize) return;
    e.preventDefault();
    const delta = e.deltaY < 0 ? 0.12 : -0.12;
    setZoom((prev) => {
      const next = Math.max(1, Math.min(4, Number((prev + delta).toFixed(2))));
      setOffset((o) => clampOffset(o.x, o.y, next, rotation));
      return next;
    });
  };

  const handleRotate = () => {
    const nextRot = (rotation + 90) % 360;
    setRotation(nextRot);
    setOffset((o) => clampOffset(o.x, o.y, zoom, nextRot));
  };

  const handleReset = () => {
    setZoom(1);
    setRotation(0);
    setOffset({ x: 0, y: 0 });
  };

  const handleConfirmCrop = async () => {
    const img = imgRef.current;
    if (!img || !imgSize) return;
    setSaving(true);
    try {
      const out = document.createElement('canvas');
      out.width = EXPORT_SIZE;
      out.height = EXPORT_SIZE;
      const ctx = out.getContext('2d');
      if (!ctx) throw new Error('Canvas 2D 上下文不可用');

      const { ew, eh } = getEffSize();
      const baseScale = Math.max(CROP_DIAMETER / ew, CROP_DIAMETER / eh);
      const scale = baseScale * zoom;
      const ratio = EXPORT_SIZE / CROP_DIAMETER;

      ctx.imageSmoothingEnabled = true;
      ctx.imageSmoothingQuality = 'high';
      ctx.translate(EXPORT_SIZE / 2 + offset.x * ratio, EXPORT_SIZE / 2 + offset.y * ratio);
      ctx.rotate((rotation * Math.PI) / 180);
      ctx.scale(scale * ratio, scale * ratio);
      ctx.drawImage(img, -imgSize.w / 2, -imgSize.h / 2);

      const dataUrl = out.toDataURL('image/png');
      const b64 = dataUrl.includes(',') ? dataUrl.split(',')[1] : dataUrl;
      const uploaded = await importBlobBase64(b64, 'avatar.png', 'image/png');
      await onSave(uploaded.blob_hash);
      onClose();
    } catch (err) {
      onToast(`保存头像失败: ${String(err)}`, 'error');
    } finally {
      setSaving(false);
    }
  };

  const handleClearAvatar = async () => {
    setSaving(true);
    try {
      await onSave(null);
      onClose();
    } catch (err) {
      onToast(`重置头像失败: ${String(err)}`, 'error');
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-6 v-backdrop-enter"
      style={{ background: 'var(--v-overlay)', backdropFilter: 'blur(2px)' }}
      onClick={onClose}
    >
      <div
        className="w-full max-w-[490px] rounded-2xl shadow-2xl overflow-hidden v-modal-enter"
        style={{ background: 'var(--v-modal-bg)', border: '1px solid var(--v-border)' }}
        onClick={(e) => e.stopPropagation()}
      >
        <div
          className="px-5 py-3.5 flex items-center justify-between"
          style={{ borderBottom: '1px solid var(--v-border-subtle)' }}
        >
          <span className="text-sm font-semibold">{title}</span>
          <button
            type="button"
            onClick={onClose}
            className="w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer hover:bg-black/5"
            style={{ color: 'var(--v-text-muted)' }}
          >
            <X size={15} />
          </button>
        </div>

        <input
          ref={fileInputRef}
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif,image/bmp"
          className="hidden"
          onChange={handleFileChange}
        />

        <div className="p-5 space-y-4 text-xs">
          <div className="flex items-start gap-5">
            {/* Interactive Cropper Stage */}
            <div className="shrink-0">
              {imageSrc && imgSize ? (
                <canvas
                  ref={stageCanvasRef}
                  width={STAGE_SIZE}
                  height={STAGE_SIZE}
                  onPointerDown={handlePointerDown}
                  onPointerMove={handlePointerMove}
                  onPointerUp={handlePointerUp}
                  onWheel={handleWheel}
                  className="rounded-xl block touch-none select-none"
                  style={{
                    width: STAGE_SIZE,
                    height: STAGE_SIZE,
                    cursor: dragging ? 'grabbing' : 'grab',
                    border: '1px solid var(--v-border)',
                  }}
                />
              ) : (
                <div
                  onClick={() => fileInputRef.current?.click()}
                  onDragOver={(e) => e.preventDefault()}
                  onDrop={(e) => {
                    e.preventDefault();
                    const file = e.dataTransfer.files?.[0];
                    if (file) loadFile(file);
                  }}
                  className="rounded-xl border-2 border-dashed flex flex-col items-center justify-center gap-2.5 cursor-pointer transition hover:opacity-85 p-4 text-center"
                  style={{
                    width: STAGE_SIZE,
                    height: STAGE_SIZE,
                    borderColor: 'var(--v-border)',
                    background: 'var(--v-canvas)',
                  }}
                >
                  <Upload size={26} style={{ color: 'var(--v-accent)' }} />
                  <div className="font-medium text-[13px]">点击选择图片或拖入此处</div>
                  <div className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                    支持拖拽定位、滚轮/滑块缩放与 90° 旋转裁剪
                  </div>
                </div>
              )}
            </div>

            {/* Right Sidebar: Live Preview & Quick Actions */}
            <div className="flex-1 min-w-0 flex flex-col justify-between h-[248px]">
              <div className="space-y-3">
                <div className="font-medium" style={{ color: 'var(--v-text-sec)' }}>
                  圆形效果预览
                </div>
                <div className="flex items-end gap-4">
                  <div className="flex flex-col items-center gap-1">
                    {imageSrc && imgSize ? (
                      <canvas
                        ref={previewLgRef}
                        className="rounded-full shadow-xs"
                        style={{ width: 56, height: 56, border: '1px solid var(--v-border)' }}
                      />
                    ) : (
                      <Avatar
                        blobHash={currentBlobHash}
                        mediaBaseUrl={mediaBaseUrl}
                        seed={seed}
                        name={name}
                        size={56}
                      />
                    )}
                    <span className="text-[10px]" style={{ color: 'var(--v-text-muted)' }}>
                      大头像
                    </span>
                  </div>
                  <div className="flex flex-col items-center gap-1">
                    {imageSrc && imgSize ? (
                      <canvas
                        ref={previewSmRef}
                        className="rounded-full shadow-xs"
                        style={{ width: 28, height: 28, border: '1px solid var(--v-border)' }}
                      />
                    ) : (
                      <Avatar
                        blobHash={currentBlobHash}
                        mediaBaseUrl={mediaBaseUrl}
                        seed={seed}
                        name={name}
                        size={28}
                      />
                    )}
                    <span className="text-[10px]" style={{ color: 'var(--v-text-muted)' }}>
                      列表头像
                    </span>
                  </div>
                </div>

                {currentBlobHash && !imageSrc && (
                  <button
                    type="button"
                    onClick={() => setImageSrc(`${mediaBaseUrl}/media/${currentBlobHash}`)}
                    className="w-full py-1.5 rounded-lg cursor-pointer hover:opacity-85"
                    style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
                  >
                    重新裁剪当前头像
                  </button>
                )}
              </div>

              <div className="space-y-2">
                <button
                  type="button"
                  onClick={() => fileInputRef.current?.click()}
                  className="w-full py-1.5 rounded-lg flex items-center justify-center gap-1.5 font-medium cursor-pointer hover:opacity-90"
                  style={{ background: 'var(--v-accent-soft)', color: 'var(--v-accent-text)' }}
                >
                  <Upload size={13} />
                  {imageSrc ? '更换图片' : '选择本地图片'}
                </button>

                {currentBlobHash && (
                  <button
                    type="button"
                    disabled={saving}
                    onClick={() => void handleClearAvatar()}
                    className="w-full py-1.5 rounded-lg flex items-center justify-center gap-1.5 cursor-pointer hover:opacity-85"
                    style={{ background: 'rgba(239,68,68,0.1)', color: '#ef4444' }}
                  >
                    <Trash2 size={13} />
                    恢复默认首字头像
                  </button>
                )}
              </div>
            </div>
          </div>

          {/* Interactive Zoom & Rotate Controls */}
          {imageSrc && imgSize && (
            <div
              className="p-3 rounded-xl flex items-center gap-3"
              style={{ background: 'var(--v-input-bg)' }}
            >
              <ZoomOut size={14} style={{ color: 'var(--v-text-muted)' }} className="shrink-0" />
              <input
                type="range"
                min={1}
                max={4}
                step={0.02}
                value={zoom}
                onChange={(e) => {
                  const next = Number(e.target.value);
                  setZoom(next);
                  setOffset((o) => clampOffset(o.x, o.y, next, rotation));
                }}
                className="flex-1 accent-[#0099ff] cursor-pointer"
              />
              <ZoomIn size={14} style={{ color: 'var(--v-text-muted)' }} className="shrink-0" />
              <span className="w-10 text-right font-mono text-[11px]" style={{ color: 'var(--v-text-sec)' }}>
                {zoom.toFixed(1)}x
              </span>
              <button
                type="button"
                onClick={handleRotate}
                title="顺时针旋转 90°"
                className="px-2 py-1 rounded-lg flex items-center gap-1 cursor-pointer hover:opacity-85"
                style={{ background: 'var(--v-surface)', color: 'var(--v-text-sec)' }}
              >
                <RotateCw size={12} /> 旋转
              </button>
              <button
                type="button"
                onClick={handleReset}
                title="重置缩放与位置"
                className="px-2 py-1 rounded-lg flex items-center gap-1 cursor-pointer hover:opacity-85"
                style={{ background: 'var(--v-surface)', color: 'var(--v-text-sec)' }}
              >
                <RotateCcw size={12} /> 重置
              </button>
            </div>
          )}

          {/* Footer Buttons */}
          <div className="flex justify-end gap-2 pt-1">
            <button
              type="button"
              onClick={onClose}
              className="px-4 py-1.5 rounded-lg cursor-pointer"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text-sec)' }}
            >
              取消
            </button>
            <button
              type="button"
              disabled={!imageSrc || !imgSize || saving}
              onClick={() => void handleConfirmCrop()}
              className="px-4 py-1.5 rounded-lg text-white font-medium cursor-pointer disabled:opacity-45"
              style={{ background: 'var(--v-accent)' }}
            >
              {saving ? '保存中...' : '确认裁剪并应用'}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
