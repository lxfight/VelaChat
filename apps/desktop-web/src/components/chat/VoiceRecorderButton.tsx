import { useEffect, useRef, useState } from 'react';
import { Mic, SendHorizontal, X } from 'lucide-react';
import { importBlobBase64 } from '../../api';
import type { BlobUploadDto } from '../../types';

interface VoiceRecorderButtonProps {
  disabled?: boolean;
  onRecorded: (uploaded: BlobUploadDto) => Promise<void>;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

export function VoiceRecorderButton({
  disabled = false,
  onRecorded,
  onToast,
}: VoiceRecorderButtonProps) {
  const [recording, setRecording] = useState(false);
  const [elapsedSec, setElapsedSec] = useState(0);
  const [busy, setBusy] = useState(false);

  const recorderRef = useRef<MediaRecorder | null>(null);
  const streamRef = useRef<MediaStream | null>(null);
  const chunksRef = useRef<Blob[]>([]);
  const cancelledRef = useRef(false);
  const timerRef = useRef<number | null>(null);

  const cleanup = () => {
    if (timerRef.current) {
      window.clearInterval(timerRef.current);
      timerRef.current = null;
    }
    if (streamRef.current) {
      streamRef.current.getTracks().forEach((t) => t.stop());
      streamRef.current = null;
    }
    recorderRef.current = null;
    chunksRef.current = [];
    setRecording(false);
    setElapsedSec(0);
  };

  useEffect(() => {
    return () => {
      cancelledRef.current = true;
      if (recorderRef.current && recorderRef.current.state !== 'inactive') {
        try {
          recorderRef.current.stop();
        } catch {
          // ignore
        }
      }
      cleanup();
    };
  }, []);

  const startRecording = async () => {
    if (disabled || busy || recording) return;
    if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === 'undefined') {
      onToast('当前系统环境不支持麦克风录音', 'error');
      return;
    }
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      const mimeType = MediaRecorder.isTypeSupported('audio/webm;codecs=opus')
        ? 'audio/webm;codecs=opus'
        : MediaRecorder.isTypeSupported('audio/webm')
        ? 'audio/webm'
        : '';
      const recorder = mimeType ? new MediaRecorder(stream, { mimeType }) : new MediaRecorder(stream);

      streamRef.current = stream;
      recorderRef.current = recorder;
      chunksRef.current = [];
      cancelledRef.current = false;

      recorder.ondataavailable = (ev) => {
        if (ev.data && ev.data.size > 0) {
          chunksRef.current.push(ev.data);
        }
      };

      recorder.onstop = async () => {
        const wasCancelled = cancelledRef.current;
        const mime = recorder.mimeType || 'audio/webm';
        const blob = new Blob(chunksRef.current, { type: mime });
        cleanup();
        if (wasCancelled || blob.size < 64) {
          return;
        }
        setBusy(true);
        try {
          const dataUrl = await new Promise<string>((resolve, reject) => {
            const reader = new FileReader();
            reader.onload = () => resolve(String(reader.result || ''));
            reader.onerror = () => reject(new Error('读取录音数据失败'));
            reader.readAsDataURL(blob);
          });
          const b64 = dataUrl.includes(',') ? dataUrl.split(',')[1] : dataUrl;
          const ext = mime.includes('ogg') ? 'ogg' : mime.includes('mp4') ? 'm4a' : 'webm';
          const uploaded = await importBlobBase64(b64, `voice_${Date.now()}.${ext}`, mime);
          await onRecorded({ ...uploaded, media_kind: 'audio' });
        } catch (err) {
          onToast(`发送语音失败: ${String(err)}`, 'error');
        } finally {
          setBusy(false);
        }
      };

      recorder.start();
      setRecording(true);
      setElapsedSec(0);
      timerRef.current = window.setInterval(() => {
        setElapsedSec((s) => s + 1);
      }, 1000);
    } catch (err) {
      cleanup();
      onToast(`无法访问麦克风: ${String(err)}`, 'error');
    }
  };

  const stopRecording = (cancel: boolean) => {
    cancelledRef.current = cancel;
    if (recorderRef.current && recorderRef.current.state !== 'inactive') {
      recorderRef.current.stop();
    } else {
      cleanup();
    }
  };

  const fmtTime = `${String(Math.floor(elapsedSec / 60)).padStart(2, '0')}:${String(elapsedSec % 60).padStart(2, '0')}`;

  if (recording) {
    return (
      <div
        className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-[11px]"
        style={{ background: 'rgba(239, 68, 68, 0.12)', color: '#ef4444' }}
      >
        <span className="w-2 h-2 rounded-full bg-red-500 animate-pulse" />
        <span className="font-mono font-medium">{fmtTime}</span>
        <button
          type="button"
          onClick={() => stopRecording(true)}
          title="取消录音"
          className="w-5 h-5 rounded-full flex items-center justify-center cursor-pointer hover:bg-black/10"
          style={{ color: 'var(--v-text-muted)' }}
        >
          <X size={12} />
        </button>
        <button
          type="button"
          onClick={() => stopRecording(false)}
          title="结束并发送语音"
          className="w-5 h-5 rounded-full flex items-center justify-center text-white cursor-pointer hover:opacity-90"
          style={{ background: 'var(--v-accent)' }}
        >
          <SendHorizontal size={11} />
        </button>
      </div>
    );
  }

  return (
    <button
      type="button"
      disabled={disabled || busy}
      onClick={() => void startRecording()}
      title="录制并发送语音消息"
      className="v-pressable w-8 h-8 rounded-full flex items-center justify-center cursor-pointer hover:bg-black/5 disabled:opacity-40"
      style={{ color: 'var(--v-text-sec)' }}
    >
      <Mic size={16.5} />
    </button>
  );
}
