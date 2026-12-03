import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog';
import { openUrl } from '@tauri-apps/plugin-opener';
import type {
  AppInfoDto,
  BlobUploadDto,
  ChatMessage,
  GroupMember,
  InitialSnapshotDto,
  PendingUpdateManifest,
  UpdateCheckResult,
  UpdateDownloadProgress,
  UserProfile,
} from './types';

export async function getSnapshot(): Promise<InitialSnapshotDto> {
  return invoke<InitialSnapshotDto>('get_snapshot');
}

export async function dispatchCommand(cmd: Record<string, unknown> | string): Promise<void> {
  return invoke('dispatch_command', { cmd });
}

export async function listMessages(conversationId: string, limit = 500): Promise<ChatMessage[]> {
  return invoke<ChatMessage[]>('list_messages', { conversationId, limit });
}

export async function listMessagesBefore(
  conversationId: string,
  beforeTimestamp: number,
  beforeNumericId: number,
  limit = 60
): Promise<ChatMessage[]> {
  return invoke<ChatMessage[]>('list_messages_before', {
    conversationId,
    beforeTimestamp,
    beforeNumericId,
    limit,
  });
}

export async function listGroupMembers(groupId: string): Promise<GroupMember[]> {
  return invoke<GroupMember[]>('list_group_members', { groupId });
}

export async function searchMessages(
  query: string,
  conversationId: string | null,
  limit = 50
): Promise<ChatMessage[]> {
  return invoke<ChatMessage[]>('search_messages', { query, conversationId, limit });
}

export async function importBlobFile(path: string): Promise<BlobUploadDto> {
  return invoke<BlobUploadDto>('import_blob_file', { path });
}

export async function importBlobBase64(
  dataBase64: string,
  filename?: string,
  mime?: string
): Promise<BlobUploadDto> {
  return invoke<BlobUploadDto>('import_blob_base64', { dataBase64, filename, mime });
}

export async function exportConversationMarkdown(conversationId: string): Promise<string> {
  return invoke<string>('export_conversation_markdown', { conversationId });
}

export async function exportConversationJson(conversationId: string): Promise<string> {
  return invoke<string>('export_conversation_json', { conversationId });
}

export async function exportContactTicket(): Promise<string> {
  return invoke<string>('export_contact_ticket');
}

export async function exportIdentityBackup(): Promise<string> {
  return invoke<string>('export_identity_backup');
}

export async function importIdentityBackup(backupJson: string): Promise<UserProfile> {
  return invoke<UserProfile>('import_identity_backup', { backupJson });
}

export async function saveBlobToFile(blobHash: string, destPath: string): Promise<void> {
  return invoke('save_blob_to_file', { blobHash, destPath });
}

export async function openBlobFile(blobHash: string, filename?: string): Promise<void> {
  return invoke('open_blob_file', { blobHash, filename });
}

export async function totalBlobBytes(): Promise<number> {
  return invoke<number>('total_blob_bytes');
}

export async function testNotification(): Promise<void> {
  return invoke('test_notification');
}

export async function syncWindowTheme(dark: boolean): Promise<void> {
  try {
    await invoke('sync_window_theme', { dark });
  } catch {
    // ignore outside Tauri runtime
  }
}

export async function subscribeCoreEvents(handler: (ev: Record<string, unknown>) => void): Promise<UnlistenFn> {
  return listen<Record<string, unknown>>('vela://event', (event) => {
    handler(event.payload);
  });
}

export type TrayNavAction = 'chat' | 'bots' | 'settings' | 'updates';

export async function subscribeTrayActions(handler: (action: TrayNavAction) => void): Promise<UnlistenFn> {
  return listen<TrayNavAction>('vela://tray-action', (event) => {
    handler(event.payload);
  });
}

export async function subscribeFocusConversation(handler: (conversationId: string) => void): Promise<UnlistenFn> {
  return listen<string>('vela://focus-conversation', (event) => {
    handler(event.payload);
  });
}

export async function getAppInfo(): Promise<AppInfoDto> {
  return invoke<AppInfoDto>('get_app_info');
}

export async function getPendingUpdate(): Promise<PendingUpdateManifest | null> {
  return invoke<PendingUpdateManifest | null>('get_pending_update');
}

export async function checkForUpdates(): Promise<UpdateCheckResult> {
  return invoke<UpdateCheckResult>('check_for_updates');
}

export async function downloadUpdate(params: {
  downloadUrl: string;
  assetName: string;
  expectedSha256?: string | null;
  version?: string | null;
  releaseName?: string | null;
  releaseNotes?: string | null;
  releaseUrl?: string | null;
}): Promise<string> {
  return invoke<string>('download_update', {
    downloadUrl: params.downloadUrl,
    assetName: params.assetName,
    expectedSha256: params.expectedSha256 ?? null,
    version: params.version ?? null,
    releaseName: params.releaseName ?? null,
    releaseNotes: params.releaseNotes ?? null,
    releaseUrl: params.releaseUrl ?? null,
  });
}

export async function cancelUpdateDownload(): Promise<void> {
  await invoke('cancel_update_download');
}

export async function installDownloadedUpdate(params?: {
  downloadedPath?: string | null;
  silent?: boolean;
  relaunch?: boolean;
}): Promise<void> {
  await invoke('install_downloaded_update', {
    downloadedPath: params?.downloadedPath ?? null,
    silent: params?.silent ?? true,
    relaunch: params?.relaunch ?? true,
  });
}

export async function subscribeUpdateProgress(
  handler: (progress: UpdateDownloadProgress) => void
): Promise<UnlistenFn> {
  return listen<UpdateDownloadProgress>('vela://update-progress', (event) => {
    handler(event.payload);
  });
}

export async function pickMediaFiles(imagesOnly: boolean): Promise<string[]> {
  const selected = await openDialog({
    multiple: true,
    filters: imagesOnly
      ? [{ name: '图片', extensions: ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp'] }]
      : undefined,
  });
  if (!selected) return [];
  return Array.isArray(selected) ? selected : [selected];
}

export async function pickSaveFilePath(defaultPath: string): Promise<string | null> {
  const selected = await saveDialog({ defaultPath });
  return typeof selected === 'string' ? selected : null;
}

export async function openExternalUrl(url: string): Promise<void> {
  try {
    await invoke('open_external_url', { url });
  } catch {
    try {
      await openUrl(url);
    } catch {
      window.open(url, '_blank');
    }
  }
}

export async function exitApp(): Promise<void> {
  await invoke('exit_app');
}
