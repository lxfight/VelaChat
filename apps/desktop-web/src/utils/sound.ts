/**
 * Zero-dependency Web Audio synthesizer for soft IM notification chimes.
 * Generates a warm two-note glassy pop (~180ms total) with built-in burst throttling.
 */

let sharedAudioCtx: AudioContext | null = null;
let lastChimeAt = 0;

function getAudioContext(): AudioContext | null {
  if (typeof window === 'undefined') return null;
  const Ctor = window.AudioContext || (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!Ctor) return null;
  if (!sharedAudioCtx) {
    sharedAudioCtx = new Ctor();
  }
  if (sharedAudioCtx.state === 'suspended') {
    void sharedAudioCtx.resume().catch(() => {});
  }
  return sharedAudioCtx;
}

export function playMessageChime(force = false): void {
  const nowMs = Date.now();
  if (!force && nowMs - lastChimeAt < 900) {
    return;
  }
  lastChimeAt = nowMs;

  const ctx = getAudioContext();
  if (!ctx) return;

  try {
    const t0 = ctx.currentTime;
    const master = ctx.createGain();
    master.gain.setValueAtTime(0.0001, t0);
    master.gain.exponentialRampToValueAtTime(0.11, t0 + 0.014);
    master.gain.exponentialRampToValueAtTime(0.0001, t0 + 0.22);
    master.connect(ctx.destination);

    // Note 1: soft C6 (1046.5 Hz)
    const osc1 = ctx.createOscillator();
    osc1.type = 'sine';
    osc1.frequency.setValueAtTime(880, t0);
    osc1.frequency.exponentialRampToValueAtTime(1046.5, t0 + 0.06);
    osc1.connect(master);
    osc1.start(t0);
    osc1.stop(t0 + 0.11);

    // Note 2: gentle E6 harmonic (1318.5 Hz)
    const osc2 = ctx.createOscillator();
    const g2 = ctx.createGain();
    osc2.type = 'sine';
    osc2.frequency.setValueAtTime(1318.5, t0 + 0.065);
    g2.gain.setValueAtTime(0.0001, t0 + 0.065);
    g2.gain.exponentialRampToValueAtTime(0.085, t0 + 0.082);
    g2.gain.exponentialRampToValueAtTime(0.0001, t0 + 0.22);
    osc2.connect(g2);
    g2.connect(ctx.destination);
    osc2.start(t0 + 0.065);
    osc2.stop(t0 + 0.23);
  } catch {
    // Gracefully ignore audio context errors under restricted autoplay policies
  }
}
