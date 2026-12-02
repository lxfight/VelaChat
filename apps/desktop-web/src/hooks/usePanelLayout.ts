import { useCallback, useEffect, useState } from 'react';

const LAYOUT_STORAGE_KEY = 'vela_panel_layout_v1';

export interface PanelLayoutState {
  chatSidebarWidth: number;
  chatSidebarCompact: boolean;
  chatDrawerWidth: number;
  chatDrawerOpen: boolean;
  botSidebarWidth: number;
  botConfigHeight: number;
  botConfigCollapsed: boolean;
  historySplitRatio: number;
}

export const LAYOUT_LIMITS = {
  chatSidebar: { default: 268, min: 200, max: 400, compactWidth: 72, snapCollapseAt: 150, snapExpandAt: 168 },
  chatDrawer: { default: 248, min: 208, max: 380, snapCloseAt: 140 },
  botSidebar: { default: 260, min: 200, max: 380 },
  botConfig: { default: 236, min: 156, max: 420, snapCollapseAt: 96 },
  historySplit: { default: 0.55, min: 0.36, max: 0.72 },
  narrowOverlayBreakpoint: 1040,
} as const;

export const DEFAULT_PANEL_LAYOUT: PanelLayoutState = {
  chatSidebarWidth: LAYOUT_LIMITS.chatSidebar.default,
  chatSidebarCompact: false,
  chatDrawerWidth: LAYOUT_LIMITS.chatDrawer.default,
  chatDrawerOpen: true,
  botSidebarWidth: LAYOUT_LIMITS.botSidebar.default,
  botConfigHeight: LAYOUT_LIMITS.botConfig.default,
  botConfigCollapsed: false,
  historySplitRatio: LAYOUT_LIMITS.historySplit.default,
};

function clamp(v: number, min: number, max: number): number {
  if (!Number.isFinite(v)) return min;
  return Math.max(min, Math.min(max, v));
}

function loadLayout(): PanelLayoutState {
  try {
    const raw = localStorage.getItem(LAYOUT_STORAGE_KEY);
    if (!raw) return DEFAULT_PANEL_LAYOUT;
    const parsed = JSON.parse(raw) as Partial<PanelLayoutState>;
    return {
      chatSidebarWidth: clamp(
        typeof parsed.chatSidebarWidth === 'number' ? parsed.chatSidebarWidth : DEFAULT_PANEL_LAYOUT.chatSidebarWidth,
        LAYOUT_LIMITS.chatSidebar.min,
        LAYOUT_LIMITS.chatSidebar.max
      ),
      chatSidebarCompact: Boolean(parsed.chatSidebarCompact),
      chatDrawerWidth: clamp(
        typeof parsed.chatDrawerWidth === 'number' ? parsed.chatDrawerWidth : DEFAULT_PANEL_LAYOUT.chatDrawerWidth,
        LAYOUT_LIMITS.chatDrawer.min,
        LAYOUT_LIMITS.chatDrawer.max
      ),
      chatDrawerOpen:
        typeof parsed.chatDrawerOpen === 'boolean' ? parsed.chatDrawerOpen : DEFAULT_PANEL_LAYOUT.chatDrawerOpen,
      botSidebarWidth: clamp(
        typeof parsed.botSidebarWidth === 'number' ? parsed.botSidebarWidth : DEFAULT_PANEL_LAYOUT.botSidebarWidth,
        LAYOUT_LIMITS.botSidebar.min,
        LAYOUT_LIMITS.botSidebar.max
      ),
      botConfigHeight: clamp(
        typeof parsed.botConfigHeight === 'number' ? parsed.botConfigHeight : DEFAULT_PANEL_LAYOUT.botConfigHeight,
        LAYOUT_LIMITS.botConfig.min,
        LAYOUT_LIMITS.botConfig.max
      ),
      botConfigCollapsed: Boolean(parsed.botConfigCollapsed),
      historySplitRatio: clamp(
        typeof parsed.historySplitRatio === 'number'
          ? parsed.historySplitRatio
          : DEFAULT_PANEL_LAYOUT.historySplitRatio,
        LAYOUT_LIMITS.historySplit.min,
        LAYOUT_LIMITS.historySplit.max
      ),
    };
  } catch {
    return DEFAULT_PANEL_LAYOUT;
  }
}

export function usePanelLayout() {
  const [layout, setLayout] = useState<PanelLayoutState>(() => loadLayout());
  const [windowWidth, setWindowWidth] = useState<number>(() => window.innerWidth);

  useEffect(() => {
    try {
      localStorage.setItem(LAYOUT_STORAGE_KEY, JSON.stringify(layout));
    } catch {
      // ignore quota errors
    }
  }, [layout]);

  useEffect(() => {
    const onResize = () => setWindowWidth(window.innerWidth);
    window.addEventListener('resize', onResize);
    return () => window.removeEventListener('resize', onResize);
  }, []);

  const updateLayout = useCallback((patch: Partial<PanelLayoutState>) => {
    setLayout((prev) => ({ ...prev, ...patch }));
  }, []);

  const toggleSidebarCompact = useCallback(() => {
    setLayout((prev) => ({ ...prev, chatSidebarCompact: !prev.chatSidebarCompact }));
  }, []);

  const toggleDrawerOpen = useCallback(() => {
    setLayout((prev) => ({ ...prev, chatDrawerOpen: !prev.chatDrawerOpen }));
  }, []);

  const isNarrowWindow = windowWidth < LAYOUT_LIMITS.narrowOverlayBreakpoint;

  // Keep center chat canvas comfortable on narrow windows
  const effectiveChatSidebarWidth = layout.chatSidebarCompact
    ? LAYOUT_LIMITS.chatSidebar.compactWidth
    : Math.min(layout.chatSidebarWidth, Math.max(LAYOUT_LIMITS.chatSidebar.min, Math.floor(windowWidth * 0.32)));

  return {
    layout,
    windowWidth,
    isNarrowWindow,
    effectiveChatSidebarWidth,
    updateLayout,
    toggleSidebarCompact,
    toggleDrawerOpen,
  };
}
