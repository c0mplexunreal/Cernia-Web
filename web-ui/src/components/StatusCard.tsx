import { useState, type ReactNode } from 'react'
import { formatBytes } from '../api'
import { resolveApiUrl } from '../apiClient'
import { getWebCopy } from '../i18n'
import type { JobStatusResponse, MediaPreview, UiLang } from '../types'

type InlineKind = 'video' | 'audio' | 'image' | null

function detectInlineKind(filename: string | null): InlineKind {
  if (!filename) return null
  const dot = filename.lastIndexOf('.')
  const ext = dot >= 0 ? filename.slice(dot).toLowerCase() : ''
  if (ext === '.mp4' || ext === '.webm') return 'video'
  if (ext === '.mp3' || ext === '.m4a' || ext === '.ogg' || ext === '.wav') return 'audio'
  if (ext === '.png' || ext === '.jpg' || ext === '.jpeg' || ext === '.webp' || ext === '.gif') return 'image'
  return null
}

function localizeStatusMessage(msg: string, lang: UiLang): string {
  if (lang !== 'vi') return msg
  const m = msg.trim()
  if (m === 'Done! Save your file below.') return 'Đã xong. Tải file về ở nút bên dưới.'
  if (m === 'Compression complete! Save your file below.') return 'Đã nén xong. Tải file về ở nút bên dưới.'
  if (m === 'Conversion complete! Save your file below.') return 'Đã đổi định dạng xong. Tải file về ở nút bên dưới.'
  return msg
}

interface StatusCardProps {
  lang: UiLang
  variant: 'error' | 'expired' | 'done' | 'info'
  title: string
  message: string
  job?: JobStatusResponse | null
  preview?: MediaPreview | null
  actionLabel?: string
  onAction?: () => void
  extraFooter?: ReactNode
}

export function StatusCard({
  lang,
  variant,
  title,
  message,
  job,
  preview,
  actionLabel,
  onAction,
  extraFooter,
}: StatusCardProps) {
  const vi = lang === 'vi'
  const t = getWebCopy(lang).statusCard
  const palette = {
    error: {
      border: 'border-[var(--c-danger-border)]',
      iconBg: 'border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] text-[var(--c-danger-text)]',
    },
    expired: {
      border: 'border-[var(--c-warn-border)]',
      iconBg: 'border border-[var(--c-warn-border)] bg-[var(--c-warn-soft)] text-[var(--c-warn-text)]',
    },
    done: {
      border: 'border-[var(--c-ok-border)]',
      iconBg: 'border border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] text-[var(--c-ok-text)]',
    },
    info: {
      border: 'border-[var(--c-border)]',
      iconBg: 'border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]',
    },
  }[variant]

  const [previewFailed, setPreviewFailed] = useState(false)
  const [downloadingAll, setDownloadingAll] = useState(false)
  const [copiedLink, setCopiedLink] = useState(false)
  const multiFiles = variant === 'done' && job?.files && job.files.length > 1 ? job.files : null
  const resolvedDownloadUrl = job?.download_url ? resolveApiUrl(job.download_url) : null
  const inlineKind = !multiFiles && variant === 'done' && resolvedDownloadUrl ? detectInlineKind(job?.filename ?? null) : null
  const inlineSrc = resolvedDownloadUrl ? `${resolvedDownloadUrl}?inline=1` : null

  const copyDirectLink = async () => {
    if (!resolvedDownloadUrl) return
    try {
      const fullUrl = new URL(resolvedDownloadUrl, window.location.origin).toString()
      await navigator.clipboard.writeText(fullUrl)
      setCopiedLink(true)
      window.setTimeout(() => setCopiedLink(false), 1800)
    } catch {
      // Clipboard blocked on plain HTTP
    }
  }

  const triggerDownloadAll = () => {
    if (!multiFiles || downloadingAll) return
    setDownloadingAll(true)
    multiFiles.forEach((f, idx) => {
      window.setTimeout(() => {
        const a = document.createElement('a')
        a.href = resolveApiUrl(f.download_url)
        a.download = f.filename
        document.body.appendChild(a)
        a.click()
        document.body.removeChild(a)
        if (idx === multiFiles.length - 1) {
          window.setTimeout(() => setDownloadingAll(false), 600)
        }
      }, idx * 260)
    })
  }

  const reductionPct =
    job &&
    job.original_bytes &&
    job.output_bytes !== null &&
    job.original_bytes > job.output_bytes
      ? Math.round(((job.original_bytes - job.output_bytes) / job.original_bytes) * 100)
      : null

  return (
    <div className={`cryo-panel space-y-4 rounded-xl border p-4 sm:p-5 ${palette.border}`}>
      <div className="flex items-start gap-3">
        <div className={`mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-lg ${palette.iconBg}`}>
          {variant === 'done' ? (
            <svg className="h-5 w-5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2.2} d="M5 13l4 4L19 7" />
            </svg>
          ) : (
            <svg className="h-5 w-5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path
                strokeLinecap="round"
                strokeLinejoin="round"
                strokeWidth={2}
                d="M12 9v2m0 4h.01M10.29 3.86l-7.5 13A1 1 0 003.65 18.4h16.7a1 1 0 00.86-1.54l-7.5-13a1 1 0 00-1.72 0z"
              />
            </svg>
          )}
        </div>
        <div className="min-w-0">
          <h2 className="font-display text-base font-semibold tracking-tight text-[var(--c-text)]">{title}</h2>
          <p className="mt-1 break-words text-sm text-[var(--c-text-2)]">{localizeStatusMessage(message, lang)}</p>
        </div>
      </div>

      {variant === 'done' && job && (
        <div className="space-y-3 border-t border-[var(--c-border)] pt-4">
          {inlineKind && inlineSrc && !previewFailed ? (
            inlineKind === 'audio' ? (
              <div className="cryo-recessed space-y-2 rounded-lg p-3">
                {preview?.title && (
                  <p className="truncate text-xs font-semibold text-[var(--c-text)]">{preview.title}</p>
                )}
                <audio
                  src={inlineSrc}
                  controls
                  preload="metadata"
                  onError={() => setPreviewFailed(true)}
                  className="w-full"
                />
              </div>
            ) : (
              <div className="overflow-hidden rounded-lg border border-[var(--c-border)] bg-[#050a14] p-2">
                {inlineKind === 'video' && (
                  <video
                    src={inlineSrc}
                    controls
                    playsInline
                    preload="metadata"
                    onError={() => setPreviewFailed(true)}
                    className="max-h-[42vh] min-h-[200px] w-full rounded-md bg-black object-contain"
                  />
                )}
                {inlineKind === 'image' && (
                  <img
                    src={inlineSrc}
                    alt={job.filename || 'Processed result'}
                    onError={() => setPreviewFailed(true)}
                    className="mx-auto max-h-[42vh] rounded-md object-contain"
                  />
                )}
              </div>
            )
          ) : (
            preview?.thumbnail && (
              <div className="cryo-recessed flex items-center gap-3 rounded-lg p-2.5">
                <img
                  src={preview.thumbnail}
                  alt={preview.title}
                  className="aspect-video w-24 shrink-0 rounded-md bg-[#050a14] object-cover"
                />
                <div className="min-w-0">
                  <p className="line-clamp-2 text-xs font-semibold text-[var(--c-text)]">{preview.title}</p>
                  {preview.uploader && (
                    <p className="mt-0.5 truncate text-[11px] text-[var(--c-muted)]">{preview.uploader}</p>
                  )}
                </div>
              </div>
            )
          )}

          {job.original_bytes !== null && job.output_bytes !== null && (
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
              <div className="cryo-recessed rounded-lg px-3 py-2">
                <p className="font-mono text-[10px] uppercase tracking-wider text-[var(--c-muted)]">{t.origSize}</p>
                <p className="mt-0.5 font-mono text-xs font-semibold text-[var(--c-text)]">
                  {formatBytes(job.original_bytes)}
                </p>
              </div>
              <div className="cryo-recessed rounded-lg px-3 py-2">
                <p className="font-mono text-[10px] uppercase tracking-wider text-[var(--c-muted)]">{t.outSize}</p>
                <p className="mt-0.5 flex items-center gap-1.5 font-mono text-xs font-semibold text-[var(--c-ok-text)]">
                  {formatBytes(job.output_bytes)}
                  {reductionPct !== null && reductionPct > 0 && (
                    <span className="rounded border border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] px-1.5 py-0.5 text-[10px] text-[var(--c-ok-text)]">
                      -{reductionPct}%
                    </span>
                  )}
                </p>
              </div>
              {job.duration_sec !== null && (
                <div className="cryo-recessed col-span-2 rounded-lg px-3 py-2 sm:col-span-1">
                  <p className="font-mono text-[10px] uppercase tracking-wider text-[var(--c-muted)]">{t.elapsed}</p>
                  <p className="mt-0.5 font-mono text-xs font-semibold text-[var(--c-text)]">
                    {job.duration_sec.toFixed(2)}s
                  </p>
                </div>
              )}
            </div>
          )}

          {job.note && (
            <p className="cryo-recessed rounded-lg px-3 py-2 text-xs text-[var(--c-text-2)]">
              {job.note}
            </p>
          )}

          {multiFiles ? (
            <div className="space-y-3">
              <div className="grid max-h-64 grid-cols-2 gap-2 overflow-y-auto pr-1 sm:grid-cols-3">
                {multiFiles.map((f, idx) => {
                  const isImg = f.media_type.startsWith('image/')
                  const isVid = f.media_type.startsWith('video/')
                  return (
                    <div
                      key={f.file_id}
                      className="cryo-recessed flex flex-col overflow-hidden rounded-lg"
                    >
                      <div className="relative aspect-square w-full bg-[#050a14]">
                        {isImg ? (
                          <img
                            src={`${resolveApiUrl(f.download_url)}?inline=1`}
                            alt={f.filename}
                            loading="lazy"
                            className="h-full w-full object-cover"
                          />
                        ) : isVid ? (
                          <video
                            src={`${resolveApiUrl(f.download_url)}?inline=1`}
                            controls
                            playsInline
                            preload="metadata"
                            className="h-full w-full object-cover"
                          />
                        ) : (
                          <div className="flex h-full w-full items-center justify-center font-mono text-xs font-semibold text-slate-300">
                            File #{idx + 1}
                          </div>
                        )}
                        <span className="absolute top-1.5 left-1.5 rounded bg-black/80 px-1.5 py-0.5 font-mono text-[10px] font-bold text-white">
                          #{idx + 1}
                        </span>
                      </div>
                      <div className="flex items-center justify-between gap-1.5 px-2 py-1.5">
                        <span className="truncate font-mono text-[10px] text-[var(--c-muted)]" title={f.filename}>
                          {formatBytes(f.output_bytes)}
                        </span>
                        <a
                          href={resolveApiUrl(f.download_url)}
                          download={f.filename}
                          className="shrink-0 rounded border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] px-2 py-0.5 font-mono text-[10px] font-semibold text-[var(--c-accent-text)] transition hover:brightness-110"
                        >
                          {t.save}
                        </a>
                      </div>
                    </div>
                  )
                })}
              </div>

              <div className="space-y-2 pt-1">
                <button
                  type="button"
                  disabled={downloadingAll}
                  onClick={triggerDownloadAll}
                  className="cryo-btn-primary flex w-full cursor-pointer items-center justify-center gap-2 rounded-lg px-4 py-3 text-sm font-semibold disabled:opacity-70"
                >
                  <svg className="h-4 w-4 shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                    <path
                      strokeLinecap="round"
                      strokeLinejoin="round"
                      strokeWidth={2.2}
                      d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4"
                    />
                  </svg>
                  <span>
                    {downloadingAll
                      ? t.downloadingAll(multiFiles.length)
                      : t.downloadAll(multiFiles.length)}
                  </span>
                </button>
                <p className="text-center text-[11px] text-[var(--c-muted)]">{t.directMultiNote}</p>
              </div>
            </div>
          ) : resolvedDownloadUrl ? (
            <div className="space-y-2.5 pt-1">
              <a
                href={resolvedDownloadUrl}
                download={job.filename ?? undefined}
                className="cryo-btn-primary flex w-full items-center justify-center gap-2 rounded-lg px-4 py-3 text-sm font-semibold"
              >
                <svg className="h-4 w-4 shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                  <path
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    strokeWidth={2.2}
                    d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4"
                  />
                </svg>
                <span className="truncate">{t.downloadFile(job.filename)}</span>
              </a>

              <div className="grid grid-cols-1 gap-2">
                <button
                  type="button"
                  onClick={copyDirectLink}
                  className="flex cursor-pointer items-center justify-center gap-2 rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] px-3.5 py-2 text-xs font-semibold text-[var(--c-text-2)] transition hover:border-[var(--c-border-strong)] hover:text-[var(--c-text)]"
                >
                  <svg className="h-3.5 w-3.5 shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                    <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M8 16H6a2 2 0 01-2-2V6a2 2 0 012-2h8a2 2 0 012 2v2m-6 12h8a2 2 0 002-2v-8a2 2 0 00-2-2h-8a2 2 0 00-2 2v8a2 2 0 002 2z" />
                  </svg>
                  <span>
                    {copiedLink
                      ? vi ? 'Đã copy link (hạn 3p)' : 'Link copied (3m TTL)'
                      : vi ? 'Copy link tải trực tiếp' : 'Copy direct link'}
                  </span>
                </button>
              </div>

              <p className="text-center text-[11px] text-[var(--c-muted)]">{t.autoDelete}</p>
            </div>
          ) : null}
        </div>
      )}

      {((actionLabel && onAction) || extraFooter) && (
        <div className="flex flex-wrap items-center gap-2 pt-1">
          {actionLabel && onAction && (
            <button
              type="button"
              onClick={onAction}
              className="min-w-[160px] flex-1 cursor-pointer rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] px-4 py-2.5 text-xs font-semibold text-[var(--c-text-2)] transition hover:border-[var(--c-border-strong)] hover:text-[var(--c-text)]"
            >
              {actionLabel}
            </button>
          )}
          {extraFooter}
        </div>
      )}
    </div>
  )
}
