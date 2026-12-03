import { useState } from 'react';
import { Camera, KeyRound, Sparkles, UserCheck } from 'lucide-react';
import type { AppSettings, UserProfile } from '../types';
import { dispatchCommand, importIdentityBackup } from '../api';
import { Avatar } from './Avatar';
import { AvatarCropModal } from './AvatarCropModal';
import appIcon from '../assets/app-icon.png';

interface OnboardingViewProps {
  profile: UserProfile;
  settings: AppSettings;
  mediaBaseUrl: string;
  onUpdateSettings: (next: AppSettings) => void;
  onReloadSnapshot: () => Promise<void>;
  onToast: (msg: string, type?: 'info' | 'success' | 'error') => void;
}

export function OnboardingView({
  profile,
  settings,
  mediaBaseUrl,
  onUpdateSettings,
  onReloadSnapshot,
  onToast,
}: OnboardingViewProps) {
  const [mode, setMode] = useState<'create' | 'restore'>('create');
  const [nickname, setNickname] = useState('');
  const [bio, setBio] = useState('');
  const [avatarBlob, setAvatarBlob] = useState<string | null>(profile.avatar_blob);
  const [createStarterGroup, setCreateStarterGroup] = useState(true);
  const [showCrop, setShowCrop] = useState(false);
  const [backupJson, setBackupJson] = useState('');
  const [submitting, setSubmitting] = useState(false);

  const trimmedNick = nickname.trim();
  const nickValid = trimmedNick.length >= 1 && trimmedNick.length <= 32;

  const handleThemeChange = (theme_mode: 'system' | 'light' | 'dark') => {
    const next = { ...settings, theme_mode };
    onUpdateSettings(next);
    void dispatchCommand({ SaveSettings: next });
  };

  const handleComplete = async () => {
    if (!nickValid || submitting) return;
    setSubmitting(true);
    try {
      await dispatchCommand({
        CompleteOnboarding: {
          nickname: trimmedNick,
          bio: bio.trim(),
          avatar_blob: avatarBlob,
          create_starter_group: createStarterGroup,
        },
      });
      await onReloadSnapshot();
      onToast(`欢迎使用 VelaChat，${trimmedNick}`, 'success');
    } catch (err) {
      onToast(`初始化失败: ${String(err)}`, 'error');
    } finally {
      setSubmitting(false);
    }
  };

  const handleRestore = async () => {
    if (!backupJson.trim() || submitting) return;
    setSubmitting(true);
    try {
      await importIdentityBackup(backupJson.trim());
      await onReloadSnapshot();
      onToast('身份密钥已恢复，欢迎回来', 'success');
    } catch (err) {
      onToast(`身份恢复失败，请检查 JSON 格式: ${String(err)}`, 'error');
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="flex-1 min-h-0 flex items-center justify-center p-6 overflow-y-auto"
      style={{ background: 'var(--v-canvas)' }}
    >
      <div
        className="w-full max-w-[460px] rounded-2xl p-6 shadow-xl space-y-5"
        style={{
          background: 'var(--v-surface)',
          border: '1px solid var(--v-border-subtle)',
        }}
      >
        <div className="flex items-center gap-3.5">
          <img
            src={appIcon}
            alt="VelaChat"
            className="w-11 h-11 rounded-xl object-contain shrink-0"
            draggable={false}
          />
          <div>
            <h1 className="text-base font-semibold" style={{ color: 'var(--v-text)' }}>
              初始化您的 VelaChat 身份
            </h1>
            <p className="text-xs mt-0.5" style={{ color: 'var(--v-text-muted)' }}>
              本地已生成唯一 Ed25519 加密密钥，请设置您的专属资料
            </p>
          </div>
        </div>

        {/* Mode Switch */}
        <div
          className="grid grid-cols-2 p-1 rounded-xl text-xs font-medium"
          style={{ background: 'var(--v-input-bg)' }}
        >
          <button
            type="button"
            onClick={() => setMode('create')}
            className="py-1.5 rounded-lg flex items-center justify-center gap-1.5 cursor-pointer transition"
            style={{
              background: mode === 'create' ? 'var(--v-surface)' : 'transparent',
              color: mode === 'create' ? 'var(--v-text)' : 'var(--v-text-muted)',
            }}
          >
            <Sparkles size={13} />
            创建新资料
          </button>
          <button
            type="button"
            onClick={() => setMode('restore')}
            className="py-1.5 rounded-lg flex items-center justify-center gap-1.5 cursor-pointer transition"
            style={{
              background: mode === 'restore' ? 'var(--v-surface)' : 'transparent',
              color: mode === 'restore' ? 'var(--v-text)' : 'var(--v-text-muted)',
            }}
          >
            <KeyRound size={13} />
            从备份恢复身份
          </button>
        </div>

        {mode === 'create' ? (
          <div className="space-y-4 text-xs">
            <div className="flex items-center gap-4">
              <button
                type="button"
                onClick={() => setShowCrop(true)}
                className="relative group rounded-full cursor-pointer shrink-0"
                title="点击上传并裁剪头像"
              >
                <Avatar
                  blobHash={avatarBlob}
                  mediaBaseUrl={mediaBaseUrl}
                  seed={profile.id}
                  name={trimmedNick || 'V'}
                  size={60}
                />
                <span className="absolute inset-0 rounded-full bg-black/45 opacity-0 group-hover:opacity-100 flex items-center justify-center text-white transition">
                  <Camera size={16} />
                </span>
              </button>
              <div className="flex-1 min-w-0 space-y-1">
                <div className="font-medium" style={{ color: 'var(--v-text)' }}>
                  个人头像（选填）
                </div>
                <div className="text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                  支持 PNG / JPG / WebP 裁剪；未上传时自动使用昵称首字生成头像
                </div>
                <button
                  type="button"
                  onClick={() => setShowCrop(true)}
                  className="text-[11px] font-medium cursor-pointer hover:underline"
                  style={{ color: 'var(--v-accent-text)' }}
                >
                  选择并裁剪图片
                </button>
              </div>
            </div>

            <div>
              <label className="block font-medium mb-1.5" style={{ color: 'var(--v-text)' }}>
                用户昵称 <span className="text-red-500">*</span>
              </label>
              <input
                autoFocus
                maxLength={32}
                value={nickname}
                onChange={(e) => setNickname(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && nickValid) {
                    void handleComplete();
                  }
                }}
                placeholder="请输入您的专属昵称（1–32 个字符）"
                className="w-full h-10 px-3 rounded-xl outline-none select-text border transition"
                style={{
                  background: 'var(--v-input-bg)',
                  color: 'var(--v-text)',
                  borderColor: trimmedNick.length > 0 ? 'var(--v-accent)' : 'var(--v-border-subtle)',
                }}
              />
              <div className="flex items-center justify-between mt-1 text-[11px]" style={{ color: 'var(--v-text-muted)' }}>
                <span>该昵称将展示在 P2P 好友与群聊中，不会使用系统默认名</span>
                <span className="font-mono">{trimmedNick.length}/32</span>
              </div>
            </div>

            <div>
              <label className="block font-medium mb-1.5" style={{ color: 'var(--v-text)' }}>
                个性签名（选填）
              </label>
              <input
                maxLength={80}
                value={bio}
                onChange={(e) => setBio(e.target.value)}
                placeholder="介绍一下自己或当前状态..."
                className="w-full h-9 px-3 rounded-xl outline-none select-text"
                style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
              />
            </div>

            <div>
              <div className="font-medium mb-1.5" style={{ color: 'var(--v-text)' }}>
                界面主题
              </div>
              <div className="grid grid-cols-3 gap-2">
                {([
                  ['system', '跟随系统'],
                  ['light', '浅色模式'],
                  ['dark', '深色模式'],
                ] as const).map(([m, lbl]) => (
                  <button
                    key={m}
                    type="button"
                    onClick={() => handleThemeChange(m)}
                    className="py-1.5 rounded-lg border cursor-pointer"
                    style={{
                      background: settings.theme_mode === m ? 'var(--v-accent-soft)' : 'var(--v-input-bg)',
                      borderColor: settings.theme_mode === m ? 'var(--v-accent)' : 'transparent',
                      color: settings.theme_mode === m ? 'var(--v-accent-text)' : 'var(--v-text-sec)',
                    }}
                  >
                    {lbl}
                  </button>
                ))}
              </div>
            </div>

            <label className="flex items-center gap-2 cursor-pointer" style={{ color: 'var(--v-text-sec)' }}>
              <input
                type="checkbox"
                checked={createStarterGroup}
                onChange={(e) => setCreateStarterGroup(e.target.checked)}
                className="accent-[#1d9bf0]"
              />
              <span>初始化后自动创建一个本地默认群聊</span>
            </label>

            <button
              type="button"
              disabled={!nickValid || submitting}
              onClick={() => void handleComplete()}
              className="w-full h-10 rounded-xl text-white font-medium flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed transition"
              style={{ background: 'var(--v-accent)' }}
            >
              <UserCheck size={15} />
              {submitting ? '正在保存资料...' : '完成初始化并进入 VelaChat'}
            </button>
          </div>
        ) : (
          <div className="space-y-3.5 text-xs">
            <p className="text-[11px] leading-relaxed" style={{ color: 'var(--v-text-sec)' }}>
              如果您曾在其他设备上使用过 VelaChat，可在此粘贴导出的 Ed25519 身份备份 JSON，系统将立即还原您的原身份与昵称。
            </p>
            <textarea
              rows={6}
              value={backupJson}
              onChange={(e) => setBackupJson(e.target.value)}
              placeholder="请粘贴已导出的身份备份 JSON 内容..."
              className="w-full p-3 rounded-xl outline-none font-mono text-[11px] resize-none select-text"
              style={{ background: 'var(--v-input-bg)', color: 'var(--v-text)' }}
            />
            <button
              type="button"
              disabled={!backupJson.trim() || submitting}
              onClick={() => void handleRestore()}
              className="w-full h-10 rounded-xl text-white font-medium cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed"
              style={{ background: 'var(--v-accent)' }}
            >
              {submitting ? '正在恢复身份...' : '恢复身份并进入 VelaChat'}
            </button>
          </div>
        )}
      </div>

      {showCrop && (
        <AvatarCropModal
          title="裁剪个人头像"
          currentBlobHash={avatarBlob}
          mediaBaseUrl={mediaBaseUrl}
          seed={profile.id}
          name={trimmedNick || 'V'}
          onSave={async (hash) => {
            setAvatarBlob(hash);
            setShowCrop(false);
          }}
          onClose={() => setShowCrop(false)}
          onToast={onToast}
        />
      )}
    </div>
  );
}
