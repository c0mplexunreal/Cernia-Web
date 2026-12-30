import { formatBytes, type UploadProgressInfo } from '../api'
import { resolveApiUrl } from '../apiClient'
import { getWebCopy } from '../i18n'
import type { JobState, MediaPreview, UiLang } from '../types'
import { AdSlot } from './AdSlot'

interface ProgressBarProps {
  lang: UiLang
  phase: 'uploading' | 'polling'
  uploadPercent: number
  uploadInfo?: UploadProgressInfo | null
  jobStatus?: JobState
  jobProgress?: number
  message?: string
  preview?: MediaPreview | null
  onRunInBackground?: () => void
  otherRunningCount?: number
}

function localizeProgressMessage(msg: string | undefined, lang: UiLang): string | undefined {
  if (!msg || lang !== 'vi') return msg
  const m = msg.trim()
  if (m === 'Downloading media...') return 'Đang tải media...'
  if (m === 'Downloading video...') return 'Đang tải video...'
  if (m === 'Downloading audio...') return 'Đang tải âm thanh...'
  if (m === 'Merging video and audio...') return 'Đang ghép video và âm thanh...'
  if (m === 'Converting audio...') return 'Đang chuyển đổi âm thanh...'
  if (m === 'Finalizing media...') return 'Đang hoàn tất file...'
  if (m === 'Download request queued...') return 'Đang xếp hàng tải về...'
  if (m === 'Compression queued...') return 'Đang xếp hàng nén...'
  if (m === 'Conversion queued...') return 'Đang xếp hàng đổi định dạng...'
  if (m === 'Inspecting media file...') return 'Đang kiểm tra file...'
  if (m === 'Analyzing video...') return 'Đang phân tích video...'
  if (m === 'Compressing video...') return 'Đang nén video...'
  if (m === 'Compressing video (compatibility mode)...') return 'Đang nén video (chế độ tương thích)...'
  if (m === 'Compressing audio...') return 'Đang nén âm thanh...'
  if (m === 'Generating GIF palette...') return 'Đang tạo bảng màu GIF...'
  if (m === 'Rendering GIF...') return 'Đang xuất GIF...'
  if (m === 'Optimizing GIF size...') return 'Đang tối ưu dung lượng GIF...'
  if (m === 'GIF optimized.') return 'Đã tối ưu dung lượng GIF.'
  if (m === 'Fetching high-resolution thumbnail...') return 'Đang tải ảnh xem trước độ phân giải cao...'
  if (m.startsWith('Adjusting GIF resolution')) return m.replace('Adjusting GIF resolution', 'Đang tự điều chỉnh độ phân giải GIF')
  if (m.startsWith('Queued - waiting for slot')) return 'Đang chờ đến lượt xử lý...'
  return msg
}

export function ProgressBar({
  lang,
  phase,
  uploadPercent,
  uploadInfo,
  jobStatus,
  jobProgress = 0,
  message,
  preview,
  onRunInBackground,
  otherRunningCount = 0,
}: ProgressBarProps) {
  const vi = lang === 'vi'
  const t = getWebCopy(lang).progress
  const isUploading = phase === 'uploading'
  const isQueued = !isUploading && jobStatus === 'queued'
  const percent = isUploading
    ? Math.max(0, Math.min(100, uploadPercent))
    : Math.max(0, Math.min(100, jobProgress))

  const label = isUploading
    ? uploadInfo?.savingOnServer
      ? vi
        ? 'Đang nhận file trên server...'
        : 'Finalizing file on server...'
      : uploadInfo?.retrying
        ? vi
          ? 'Mạng chập chờn - đang tự thử lại...'
          : 'Network hiccup - retrying chunk...'
        : t.uploading
    : jobStatus === 'processing'
      ? t.processing
      : t.queued

  const uploadTelemetry =
    isUploading && uploadInfo?.totalBytes && uploadInfo.totalBytes > 0
      ? `${formatBytes(uploadInfo.loadedBytes ?? 0)} / ${formatBytes(uploadInfo.totalBytes)}${
          uploadInfo.speedBps && uploadInfo.speedBps > 0 && !uploadInfo.savingOnServer
            ? ` - ${formatBytes(uploadInfo.speedBps)}/s`
            : ''
        }`
      : null

  const subtext = isUploading
    ? uploadTelemetry
      ? `${uploadTelemetry} - ${t.keepOpen}`
      : t.keepOpen
    : localizeProgressMessage(message, lang) || t.autoRefresh

  const thumbUrl = preview?.thumbnail ? resolveApiUrl(preview.thumbnail) : null
  const isSquareThumb =
    preview?.platform?.toLowerCase() === 'spotify' ||
    preview?.platform?.toLowerCase() === 'soundcloud'

  return (
    <div className="space-y-4">
      <div className="cryo-panel space-y-3.5 rounded-xl p-4 sm:p-5">
        {preview && (
          <div className="flex items-center gap-3 border-b border-[var(--c-border)] pb-3">
            {thumbUrl && (
              <img
                src={thumbUrl}
                alt={preview.title}
                className={`${
                  isSquareThumb ? 'aspect-square w-14' : 'aspect-video w-20'
                } shrink-0 rounded-md border border-[var(--c-border)] bg-[#050a14] object-cover`}
              />
            )}
            <div className="min-w-0">
              <p className="truncate text-xs font-semibold text-[var(--c-text)]">{preview.title}</p>
              {preview.uploader && (
                <p className="truncate text-[11px] text-[var(--c-muted)]">{preview.uploader}</p>
              )}
            </div>
          </div>
        )}

        <div className="flex items-center justify-between gap-3">
          <div className="flex min-w-0 items-center gap-2.5">
            <span
              className={`h-2.5 w-2.5 shrink-0 rounded-full ${
                isQueued ? 'bg-[var(--c-warn)]' : 'bg-[var(--c-accent)]'
              }`}
            />
            <span className="truncate font-display text-sm font-semibold text-[var(--c-text)]">
              {label}
            </span>
            {isQueued && (
              <span className="shrink-0 rounded border border-[var(--c-warn-border)] bg-[var(--c-warn-soft)] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--c-warn-text)]">
                QUEUED
              </span>
            )}
          </div>

          <span className="shrink-0 rounded border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] px-2 py-0.5 font-mono text-xs font-semibold text-[var(--c-accent-text)]">
            {percent}%
          </span>
        </div>

        <div className="relative h-2.5 w-full overflow-hidden rounded-full border border-[var(--c-border)] bg-[var(--c-surface-2)]">
          <div
            className="h-full rounded-full bg-[var(--c-primary)] transition-all duration-200 ease-out"
            style={{ width: `${Math.max(isQueued ? 8 : 3, percent)}%` }}
          />
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <p className="min-w-0 flex-1 text-xs leading-relaxed text-[var(--c-muted)]">{subtext}</p>

          {!isUploading && onRunInBackground && (
            <button
              type="button"
              onClick={onRunInBackground}
              className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] px-2.5 py-1.5 text-xs font-semibold text-[var(--c-accent-text)] transition hover:brightness-110"
            >
              <span>{vi ? 'Chạy ngầm' : 'Run in background'}</span>
              {otherRunningCount > 0 && (
                <span className="rounded bg-[var(--c-surface)] px-1 font-mono text-[10px]">
                  +{otherRunningCount}
                </span>
              )}
            </button>
          )}
        </div>
      </div>

      {!isUploading && (
        <AdSlot placement={isQueued ? 'queue-wait' : 'job-wait'} />
      )}
    </div>
  )
}
