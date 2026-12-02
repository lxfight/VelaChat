import { useEffect, useRef, useState } from 'react';

/**
 * Keeps the last non-null value mounted for `exitMs` after becoming null so CSS exit
 * animations can play cleanly before DOM unmount. Re-opening mid-exit cancels unmount immediately.
 */
export function usePresence<T>(value: T | null | undefined, exitMs = 150): {
  rendered: T | null;
  isExiting: boolean;
} {
  const [rendered, setRendered] = useState<T | null>(value ?? null);
  const [isExiting, setIsExiting] = useState(false);
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }

    if (value !== null && value !== undefined) {
      setRendered(value);
      setIsExiting(false);
    } else if (rendered !== null) {
      setIsExiting(true);
      timerRef.current = window.setTimeout(() => {
        setRendered(null);
        setIsExiting(false);
        timerRef.current = null;
      }, exitMs);
    }

    return () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
        timerRef.current = null;
      }
    };
  }, [value, exitMs]);

  return { rendered, isExiting };
}

/**
 * Boolean presence helper for popovers, overlays, and floating pills.
 */
export function useBooleanPresence(open: boolean, exitMs = 150): {
  mounted: boolean;
  isExiting: boolean;
} {
  const { rendered, isExiting } = usePresence(open ? true : null, exitMs);
  return { mounted: rendered === true, isExiting };
}
