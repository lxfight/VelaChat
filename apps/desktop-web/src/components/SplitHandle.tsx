import React, { useRef, useState } from 'react';

interface SplitHandleProps {
  /** 'vertical' = left/right column divider (col-resize); 'horizontal' = top/bottom row divider (row-resize) */
  orientation: 'vertical' | 'horizontal';
  ariaLabel: string;
  onDragStart?: () => void;
  /** deltaPx is total pointer offset from drag start; clientPos is raw clientX or clientY */
  onDrag: (deltaPx: number, clientPos: number) => void;
  onDragEnd?: () => void;
  onDoubleClickReset?: () => void;
  onKeyStep?: (deltaPx: number) => void;
  title?: string;
  className?: string;
}

export function SplitHandle({
  orientation,
  ariaLabel,
  onDragStart,
  onDrag,
  onDragEnd,
  onDoubleClickReset,
  onKeyStep,
  title = '拖动调整尺寸 · 双击恢复默认',
  className = '',
}: SplitHandleProps) {
  const [dragging, setDragging] = useState(false);
  const startPosRef = useRef<number>(0);
  const pointerIdRef = useRef<number | null>(null);

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const el = e.currentTarget;
    el.setPointerCapture(e.pointerId);
    pointerIdRef.current = e.pointerId;
    startPosRef.current = orientation === 'vertical' ? e.clientX : e.clientY;
    document.body.dataset.resizing = orientation === 'vertical' ? 'col' : 'row';
    setDragging(true);
    onDragStart?.();
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (pointerIdRef.current !== e.pointerId) return;
    const pos = orientation === 'vertical' ? e.clientX : e.clientY;
    onDrag(pos - startPosRef.current, pos);
  };

  const finishDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    if (pointerIdRef.current !== e.pointerId) return;
    pointerIdRef.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    delete document.body.dataset.resizing;
    setDragging(false);
    onDragEnd?.();
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key === 'Enter' && onDoubleClickReset) {
      e.preventDefault();
      onDoubleClickReset();
      return;
    }
    if (!onKeyStep) return;
    const step = e.shiftKey ? 32 : 16;
    if (orientation === 'vertical') {
      if (e.key === 'ArrowLeft') {
        e.preventDefault();
        onKeyStep(-step);
      } else if (e.key === 'ArrowRight') {
        e.preventDefault();
        onKeyStep(step);
      }
    } else {
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        onKeyStep(-step);
      } else if (e.key === 'ArrowDown') {
        e.preventDefault();
        onKeyStep(step);
      }
    }
  };

  return (
    <div
      role="separator"
      tabIndex={0}
      aria-label={ariaLabel}
      aria-orientation={orientation}
      data-dragging={dragging ? 'true' : 'false'}
      title={title}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={finishDrag}
      onPointerCancel={finishDrag}
      onDoubleClick={(e) => {
        e.preventDefault();
        e.stopPropagation();
        onDoubleClickReset?.();
      }}
      onKeyDown={handleKeyDown}
      className={`v-split-handle ${
        orientation === 'vertical' ? 'v-split-handle-v' : 'v-split-handle-h'
      } ${className}`}
    />
  );
}
