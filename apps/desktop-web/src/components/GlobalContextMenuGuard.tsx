import { useEffect, useState } from 'react';

type TextInputEl = HTMLInputElement | HTMLTextAreaElement;

type NativeMenuState =
  | {
      kind: 'input';
      el: TextInputEl;
      x: number;
      y: number;
      hasSelection: boolean;
      hasValue: boolean;
      readOnly: boolean;
    }
  | {
      kind: 'selection';
      text: string;
      x: number;
      y: number;
    };

const NON_TEXT_INPUT_TYPES = new Set([
  'button',
  'checkbox',
  'color',
  'file',
  'hidden',
  'image',
  'radio',
  'range',
  'reset',
  'submit',
]);

function isEditableTextControl(target: EventTarget | null): target is TextInputEl {
  if (!(target instanceof HTMLElement)) return false;
  if (target instanceof HTMLTextAreaElement) {
    return !target.disabled;
  }
  if (target instanceof HTMLInputElement) {
    const t = (target.type || 'text').toLowerCase();
    return !target.disabled && !NON_TEXT_INPUT_TYPES.has(t);
  }
  return false;
}

/**
 * Updates a React-controlled <input> or <textarea> value cleanly so onChange fires
 * and caret position stays accurate.
 */
function replaceControlRange(el: TextInputEl, start: number, end: number, insertText: string) {
  const nextVal = el.value.slice(0, start) + insertText + el.value.slice(end);
  const nextCaret = start + insertText.length;
  const proto =
    el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set;
  if (setter) {
    setter.call(el, nextVal);
  } else {
    el.value = nextVal;
  }
  el.dispatchEvent(new Event('input', { bubbles: true }));
  el.focus();
  try {
    el.setSelectionRange(nextCaret, nextCaret);
  } catch {
    // Some input types (e.g. number) do not support setSelectionRange
  }
}

interface GlobalContextMenuGuardProps {
  onToast?: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

/**
 * Disables the default WebView/browser context menu & browser reload/print shortcuts globally,
 * replacing editable text inputs & highlighted text with a sleek native-styled VelaChat menu.
 */
export function GlobalContextMenuGuard({ onToast }: GlobalContextMenuGuardProps) {
  const [menu, setMenu] = useState<NativeMenuState | null>(null);

  useEffect(() => {
    const closeMenu = () => setMenu(null);

    const onContextMenuCapture = () => {
      setMenu(null);
    };

    const onContextMenuBubble = (e: MouseEvent) => {
      // If a dedicated VelaChat menu (message / conversation) already handled this event, respect it.
      if (e.defaultPrevented) return;

      // Always suppress the default WebView2 / browser context menu everywhere!
      e.preventDefault();

      if (isEditableTextControl(e.target)) {
        const el = e.target;
        const start = el.selectionStart ?? 0;
        const end = el.selectionEnd ?? 0;
        setMenu({
          kind: 'input',
          el,
          x: e.clientX,
          y: e.clientY,
          hasSelection: end > start,
          hasValue: el.value.length > 0,
          readOnly: el.readOnly,
        });
        return;
      }

      const selectedText = window.getSelection()?.toString() || '';
      if (selectedText.trim().length > 0) {
        setMenu({
          kind: 'selection',
          text: selectedText,
          x: e.clientX,
          y: e.clientY,
        });
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setMenu(null);
        return;
      }
      // Block browser-like reload / print / history navigation shortcuts in desktop WebView
      const mod = e.ctrlKey || e.metaKey;
      if (
        e.key === 'F5' ||
        (mod && e.key.toLowerCase() === 'r') ||
        (mod && e.key.toLowerCase() === 'p') ||
        (e.altKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight'))
      ) {
        e.preventDefault();
      }
    };

    window.addEventListener('contextmenu', onContextMenuCapture, true);
    window.addEventListener('contextmenu', onContextMenuBubble, false);
    window.addEventListener('click', closeMenu);
    window.addEventListener('scroll', closeMenu, true);
    window.addEventListener('blur', closeMenu);
    window.addEventListener('keydown', onKeyDown);

    return () => {
      window.removeEventListener('contextmenu', onContextMenuCapture, true);
      window.removeEventListener('contextmenu', onContextMenuBubble, false);
      window.removeEventListener('click', closeMenu);
      window.removeEventListener('scroll', closeMenu, true);
      window.removeEventListener('blur', closeMenu);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, []);

  if (!menu) return null;

  const menuW = 160;
  const menuH = menu.kind === 'input' ? 156 : 44;
  const flipX = menu.x + menuW > window.innerWidth - 8;
  const flipY = menu.y + menuH > window.innerHeight - 8;
  const left = flipX ? Math.max(8, menu.x - menuW) : Math.max(8, menu.x);
  const top = flipY ? Math.max(8, menu.y - menuH) : Math.max(8, menu.y);
  const origin = `${flipY ? 'bottom' : 'top'} ${flipX ? 'right' : 'left'}`;

  const handleInputCopy = async () => {
    if (menu.kind !== 'input') return;
    const { el } = menu;
    const start = el.selectionStart ?? 0;
    const end = el.selectionEnd ?? 0;
    const sel = el.value.slice(start, end);
    setMenu(null);
    if (!sel) return;
    try {
      await navigator.clipboard.writeText(sel);
    } catch {
      onToast?.('复制失败', 'error');
    }
  };

  const handleInputCut = async () => {
    if (menu.kind !== 'input' || menu.readOnly) return;
    const { el } = menu;
    const start = el.selectionStart ?? 0;
    const end = el.selectionEnd ?? 0;
    const sel = el.value.slice(start, end);
    setMenu(null);
    if (!sel) return;
    try {
      await navigator.clipboard.writeText(sel);
      replaceControlRange(el, start, end, '');
    } catch {
      onToast?.('剪切失败', 'error');
    }
  };

  const handleInputPaste = async () => {
    if (menu.kind !== 'input' || menu.readOnly) return;
    const { el } = menu;
    const start = el.selectionStart ?? el.value.length;
    const end = el.selectionEnd ?? el.value.length;
    setMenu(null);
    try {
      const clip = await navigator.clipboard.readText();
      if (clip) {
        replaceControlRange(el, start, end, clip);
      }
    } catch {
      onToast?.('读取剪贴板失败，请尝试 Ctrl+V', 'error');
    }
  };

  const handleInputSelectAll = () => {
    if (menu.kind !== 'input') return;
    const { el } = menu;
    setMenu(null);
    el.focus();
    el.select();
  };

  const handleSelectionCopy = async () => {
    if (menu.kind !== 'selection') return;
    const text = menu.text;
    setMenu(null);
    try {
      await navigator.clipboard.writeText(text);
      onToast?.('已复制选中文本', 'success');
    } catch {
      onToast?.('复制失败', 'error');
    }
  };

  return (
    <div
      onClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
      className="v-ctx-menu fixed z-[100] w-40 rounded-xl py-1.5 shadow-2xl text-xs select-none"
      style={{
        left,
        top,
        transformOrigin: origin,
        background: 'var(--v-modal-bg)',
        border: '1px solid var(--v-border)',
        color: 'var(--v-text)',
      }}
    >
      {menu.kind === 'selection' ? (
        <button
          type="button"
          onClick={() => void handleSelectionCopy()}
          className="w-full px-3.5 py-2 text-left flex items-center justify-between cursor-pointer hover:bg-black/5"
        >
          <span>复制选中文本</span>
          <span className="text-[10px]" style={{ color: 'var(--v-text-muted)' }}>
            Ctrl+C
          </span>
        </button>
      ) : (
        <>
          <button
            type="button"
            disabled={!menu.hasSelection || menu.readOnly}
            onClick={() => void handleInputCut()}
            className="w-full px-3.5 py-2 text-left flex items-center justify-between cursor-pointer hover:bg-black/5 disabled:opacity-35 disabled:cursor-default"
          >
            <span>剪切</span>
            <span className="text-[10px]" style={{ color: 'var(--v-text-muted)' }}>
              Ctrl+X
            </span>
          </button>
          <button
            type="button"
            disabled={!menu.hasSelection}
            onClick={() => void handleInputCopy()}
            className="w-full px-3.5 py-2 text-left flex items-center justify-between cursor-pointer hover:bg-black/5 disabled:opacity-35 disabled:cursor-default"
          >
            <span>复制</span>
            <span className="text-[10px]" style={{ color: 'var(--v-text-muted)' }}>
              Ctrl+C
            </span>
          </button>
          <button
            type="button"
            disabled={menu.readOnly}
            onClick={() => void handleInputPaste()}
            className="w-full px-3.5 py-2 text-left flex items-center justify-between cursor-pointer hover:bg-black/5 disabled:opacity-35 disabled:cursor-default"
          >
            <span>粘贴</span>
            <span className="text-[10px]" style={{ color: 'var(--v-text-muted)' }}>
              Ctrl+V
            </span>
          </button>
          <div className="my-1" style={{ borderTop: '1px solid var(--v-border-subtle)' }} />
          <button
            type="button"
            disabled={!menu.hasValue}
            onClick={handleInputSelectAll}
            className="w-full px-3.5 py-2 text-left flex items-center justify-between cursor-pointer hover:bg-black/5 disabled:opacity-35 disabled:cursor-default"
          >
            <span>全选</span>
            <span className="text-[10px]" style={{ color: 'var(--v-text-muted)' }}>
              Ctrl+A
            </span>
          </button>
        </>
      )}
    </div>
  );
}
