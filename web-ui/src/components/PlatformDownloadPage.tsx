import { useEffect, useMemo, useRef, useState, type ClipboardEvent, type FormEvent } from 'react'
import { fetchMediaPreview, formatDuration } from '../api'
import { resolveApiUrl } from '../apiClient'
import {
  detectDownloadPlatform,
  extractFirstUrl,
  getPlatformSpec,
  isPlatformEnabled,
  type DownloadPlatformId,
  type PlatformFormatOption,
  type PlatformSpec,
} from '../platforms'
import { ApiError, type DownloadRequest, type MediaPreview, type PublicConfigFeatures, type UiLang } from '../types'
import { PlatformIcon } from './PlatformIcons'

interface PlatformDownloadPageProps {
  platform: PlatformSpec
  lang: UiLang
  maxDownloadMb: number
  features: PublicConfigFeatures
  initialUrl?: string
  initialUrlSeq?: number
  disabled?: boolean
  onBackToHub: () => void
  onSwitchPlatform: (id: DownloadPlatformId, url: string) => void
  onSubmit: (payload: DownloadRequest, preview: MediaPreview | null) => void
  onReportBug?: (ctx: { target_url?: string; page_path?: string; error_detail?: string }) => void
}

const THUMB_FORMATS: { value: 'jpg' | 'png' | 'webp'; label: string }[] = [
  { value: 'jpg', label: 'JPG' },
  { value: 'png', label: 'PNG' },
  { value: 'webp', label: 'WebP' },
]

function isFormatAllowedForMediaKind(
  group: PlatformFormatOption['group'],
  mediaKind: MediaPreview['media_kind'],
): boolean {
  if (!mediaKind) return false
  if (mediaKind === 'album') return group === 'image' || group === 'video'
  if (mediaKind === 'image') return group === 'image'
  if (mediaKind === 'video') return group === 'video' || group === 'audio'
  if (mediaKind === 'gif') return group === 'gif' || group === 'video'
  if (mediaKind === 'audio') return group === 'audio'
  return true
}

function pickPreferredFormat(
  current: string,
  pool: PlatformFormatOption[],
  mediaKind: MediaPreview['media_kind'],
  fallback: string,
): string {
  const allowed = pool.filter((f) => isFormatAllowedForMediaKind(f.group, mediaKind))
  if (allowed.length === 0) return fallback
  if (allowed.some((f) => f.value === current)) return current
  if (mediaKind === 'video') return allowed.find((f) => f.value === 'mp4')?.value ?? allowed[0].value
  if (mediaKind === 'image') return allowed.find((f) => f.value === 'jpg')?.value ?? allowed[0].value
  if (mediaKind === 'gif') return allowed.find((f) => f.value === 'gif')?.value ?? allowed[0].value
  if (mediaKind === 'audio') return allowed.find((f) => f.value === 'mp3')?.value ?? allowed[0].value
  return allowed.find((f) => f.value === 'mp4')?.value ?? allowed[0].value
}

function mediaKindLabel(kind: MediaPreview['media_kind'], vi: boolean): string {
  switch (kind) {
    case 'image':
      return vi ? 'Ảnh' : 'Image'
    case 'video':
      return 'Video'
    case 'gif':
      return 'GIF'
    case 'audio':
      return vi ? 'Âm thanh' : 'Audio'
    case 'album':
      return 'Album'
    default:
      return ''
  }
}

export function PlatformDownloadPage({
  platform,
  lang,
  features,
  initialUrl = '',
  initialUrlSeq = 0,
  disabled = false,
  onBackToHub,
  onSwitchPlatform,
  onSubmit,
  onReportBug,
}: PlatformDownloadPageProps) {
  const vi = lang === 'vi'
  const isSquarePreview = platform.id === 'spotify' || platform.id === 'soundcloud'
  const [url, setUrl] = useState(initialUrl)
  const [format, setFormat] = useState(platform.defaultFormat)
  const [thumbFormat, setThumbFormat] = useState<'jpg' | 'png' | 'webp'>('jpg')
  const [preview, setPreview] = useState<MediaPreview | null>(null)
  const [previewUrl, setPreviewUrl] = useState<string>('')
  const [previewLoading, setPreviewLoading] = useState(false)
  const [previewError, setPreviewError] = useState<string | null>(null)
  const [selectedIndices, setSelectedIndices] = useState<number[]>([])
  const [thumbFailed, setThumbFailed] = useState(false)
  const [validationError, setValidationError] = useState<string | null>(null)
  const previewSeqRef = useRef(0)
  const previewAbortRef = useRef<AbortController | null>(null)

  const updateUrl = (next: string) => {
    previewSeqRef.current += 1
    previewAbortRef.current?.abort()
    previewAbortRef.current = null
    setValidationError(null)
    setPreview(null)
    setPreviewUrl('')
    setPreviewError(null)
    setPreviewLoading(false)
    setSelectedIndices([])
    setThumbFailed(false)
    setFormat(platform.defaultFormat)
    setUrl(next)
  }

  useEffect(() => {
    if (initialUrl && initialUrl.trim()) {
      updateUrl(initialUrl.trim())
    }
  }, [initialUrl, initialUrlSeq])

  const cleanUrl = useMemo(() => extractFirstUrl(url), [url])
  const detectedPlatform = detectDownloadPlatform(url)
  const suggestedPlatform = useMemo(() => {
    if (!detectedPlatform || detectedPlatform === platform.id) return null
    const spec = getPlatformSpec(detectedPlatform)
    return isPlatformEnabled(spec, features) ? spec : null
  }, [detectedPlatform, platform.id, features])

  const needsStoryCookieHint =
    !features.cookies_configured &&
    /https?:\/\/(?:www\.|m\.|web\.)?(?:instagram\.com\/stories\/|facebook\.com\/(?:stories\/|share\/s\/))/i.test(
      cleanUrl,
    )

  useEffect(() => {
    const seq = ++previewSeqRef.current
    setPreview(null)
    setPreviewUrl('')
    setPreviewError(null)
    setSelectedIndices([])
    setThumbFailed(false)

    if (!/^https?:\/\/[^/\s]+\.\S+/i.test(cleanUrl) || suggestedPlatform) {
      setPreviewLoading(false)
      return
    }

    setPreviewLoading(true)
    const controller = new AbortController()
    previewAbortRef.current?.abort()
    previewAbortRef.current = controller
    const timer = window.setTimeout(() => {
      fetchMediaPreview(cleanUrl, controller.signal)
        .then((data) => {
          if (controller.signal.aborted || previewSeqRef.current !== seq) return
          setPreview(data)
          setPreviewUrl(cleanUrl)
          const items = data.items ?? []
          if (items.length > 1) {
            setSelectedIndices(items.map((it) => it.index))
          } else {
            setSelectedIndices([])
          }
          const allImages = items.length > 0 && items.every((it) => it.kind === 'image')
          const allVideos =
            items.length > 0 && items.every((it) => it.kind === 'video' || it.kind === 'live_photo')
          const resolvedKind: MediaPreview['media_kind'] = allVideos
            ? 'video'
            : allImages
              ? 'image'
              : data.media_kind
          const isYtImage = platform.id === 'youtube' && (resolvedKind === 'image' || resolvedKind === 'album')
          const pool = isYtImage
              ? THUMB_FORMATS.map((f) => ({ value: f.value, label: f.label, group: 'image' as const }))
              : platform.formats
          setFormat((prev) => pickPreferredFormat(prev, pool, resolvedKind, platform.defaultFormat))
        })
        .catch((err: unknown) => {
          if (controller.signal.aborted || previewSeqRef.current !== seq) return
          setPreview(null)
          setPreviewUrl('')
          if (err instanceof ApiError && err.status === 408) {
            setPreviewError(
              vi
                ? 'Kiểm tra link quá thời gian (25s). Vui lòng thử lại.'
                : 'Preview check timed out (25s). Please try again.',
            )
          } else {
            const msg = err instanceof Error ? err.message : ''
            if (msg) setPreviewError(msg)
          }
        })
        .finally(() => {
          if (controller.signal.aborted || previewSeqRef.current !== seq) return
          setPreviewLoading(false)
        })
    }, 320)

    return () => {
      window.clearTimeout(timer)
      if (previewAbortRef.current === controller) previewAbortRef.current = null
      controller.abort()
    }
  }, [cleanUrl, platform.id, platform.formats, suggestedPlatform?.id])

  const previewReady = Boolean(
    preview && previewUrl === cleanUrl && !previewLoading && !previewError && !suggestedPlatform,
  )

  const albumItems = previewReady && preview?.items && preview.items.length > 1 ? preview.items : []

  const effectiveMediaKind: MediaPreview['media_kind'] = useMemo(() => {
    if (!previewReady || !preview) return undefined
    if (albumItems.length > 1 && selectedIndices.length > 0) {
      const picked = albumItems.filter((it) => selectedIndices.includes(it.index))
      const allImages = picked.every((it) => it.kind === 'image')
      const allVideos = picked.every((it) => it.kind === 'video' || it.kind === 'live_photo')
      if (allImages) return 'image'
      if (allVideos) return 'video'
      return 'album'
    }
    return preview.media_kind
  }, [previewReady, preview, albumItems, selectedIndices])

  const isImageResult =
    previewReady &&
    (effectiveMediaKind === 'image' ||
      (preview?.media_kind === 'album' && albumItems.every((it) => it.kind === 'image')))
  const displayedFormats: PlatformFormatOption[] =
    platform.id === 'youtube' && isImageResult
      ? THUMB_FORMATS.map((f) => ({ value: f.value, label: f.label, group: 'image' as const }))
      : platform.formats

  const effectiveFormat = useMemo(
    () =>
      previewReady
        ? pickPreferredFormat(format, displayedFormats, effectiveMediaKind, platform.defaultFormat)
        : format,
    [previewReady, format, displayedFormats, effectiveMediaKind, platform.defaultFormat],
  )

  useEffect(() => {
    if (previewReady && effectiveFormat !== format) {
      setFormat(effectiveFormat)
    }
  }, [previewReady, effectiveFormat, format])

  const showThumbSection = Boolean(platform.supportsThumbnail && !isImageResult)
  const thumbReady = previewReady && Boolean(preview?.thumbnail)

  const toggleItemIndex = (idx: number) => {
    setSelectedIndices((prev) =>
      prev.includes(idx) ? prev.filter((i) => i !== idx) : [...prev, idx].sort((a, b) => a - b),
    )
  }

  const handlePasteEvent = (e: ClipboardEvent<HTMLInputElement>) => {
    const clip = extractFirstUrl(e.clipboardData?.getData('text/plain') ?? '')
    if (/^https?:\/\/\S+/i.test(clip)) {
      e.preventDefault()
      updateUrl(clip)
    }
  }

  const handlePasteClick = async () => {
    try {
      const extracted = extractFirstUrl(await navigator.clipboard.readText())
      if (extracted) {
        updateUrl(/^https?:\/\//i.test(extracted) ? extracted : `https://${extracted}`)
      }
    } catch {
      // Clipboard may be blocked on plain HTTP
    }
  }

  const handleSubmit = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    setValidationError(null)
    if (!previewReady) return
    if (!/^https?:\/\/\S+/i.test(cleanUrl)) {
      setValidationError(
        vi
          ? 'Link không hợp lệ, phải bắt đầu bằng http:// hoặc https://.'
          : 'Enter a valid URL starting with http:// or https://.',
      )
      return
    }
    if (albumItems.length > 1 && selectedIndices.length === 0) {
      setValidationError(
        vi ? 'Chọn ít nhất 1 mục trong album để tải.' : 'Select at least 1 album item to download.',
      )
      return
    }
    onSubmit(
      {
        url: cleanUrl,
        platform: platform.id,
        format: effectiveFormat,
        selected_indices: albumItems.length > 1 ? selectedIndices : undefined,
      },
      preview,
    )
  }

  const handleThumbDownload = () => {
    if (disabled || !thumbReady || !cleanUrl) return
    onSubmit(
      {
        url: cleanUrl,
        platform: platform.id,
        format: thumbFormat,
        thumbnail_only: true,
      },
      preview,
    )
  }

  const formatHint = !cleanUrl
    ? vi
      ? 'Dán link để kiểm tra định dạng'
      : 'Paste a link to unlock formats'
    : previewLoading
      ? vi
        ? 'Đang kiểm tra link...'
        : 'Checking link...'
      : previewError
        ? vi
          ? 'Không kiểm tra được link này'
          : 'Could not verify this link'
        : previewReady && effectiveMediaKind
          ? vi
            ? `Tự lọc theo ${mediaKindLabel(effectiveMediaKind, vi)}`
            : `Filtered for ${mediaKindLabel(effectiveMediaKind, vi)}`
          : ''

  const submitBlocked =
    disabled || !previewReady || (albumItems.length > 1 && selectedIndices.length === 0)

  const thumbSectionTitle =
    platform.id === 'youtube'
      ? vi
        ? 'Tải Thumbnail video'
        : 'Download Video Thumbnail'
      : vi
        ? 'Tải Ảnh bìa'
        : 'Download Cover Art'

  const formatGridClass =
    displayedFormats.length >= 6
      ? 'grid grid-cols-3 gap-2 sm:grid-cols-6'
      : displayedFormats.length === 5
        ? 'grid grid-cols-3 gap-2 sm:grid-cols-5'
        : displayedFormats.length === 2
          ? 'grid grid-cols-2 gap-2'
          : 'grid grid-cols-3 gap-2'

  return (
    <form onSubmit={handleSubmit} className="mx-auto max-w-3xl space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <button
          type="button"
          onClick={onBackToHub}
          className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] px-3 py-1.5 text-xs font-medium text-[var(--c-text-2)] transition hover:border-[var(--c-border-strong)] hover:text-[var(--c-text)]"
        >
          <span>←</span>
          <span>{vi ? 'Tất cả nền tảng' : 'All platforms'}</span>
        </button>

        <div className="inline-flex items-center gap-2 rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] px-3 py-1.5 text-xs font-semibold text-[var(--c-text)]">
          <PlatformIcon id={platform.id} className={`h-4 w-4 ${platform.iconClass}`} />
          <span>{platform.label}</span>
        </div>
      </div>

      <div className="cryo-panel space-y-4 rounded-xl p-4 sm:p-5">
        <div className="space-y-1.5">
          <label
            htmlFor={`url-${platform.id}`}
            className="block font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]"
          >
            {vi ? `Link ${platform.label}` : `${platform.label} URL`}
          </label>
          <div className="flex min-h-[48px] w-full items-center gap-1.5 rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)] pl-3 pr-1.5 transition focus-within:border-[var(--c-accent)] focus-within:ring-2 focus-within:ring-[var(--c-accent)]/25">
            <PlatformIcon id={platform.id} className={`h-4 w-4 shrink-0 opacity-85 ${platform.iconClass}`} />
            <input
              id={`url-${platform.id}`}
              type="text"
              inputMode="url"
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
              value={url}
              onChange={(e) => updateUrl(e.target.value)}
              onPaste={handlePasteEvent}
              placeholder={platform.placeholder}
              disabled={disabled}
              className="h-11 min-w-0 flex-1 bg-transparent py-2 text-base text-[var(--c-text)] placeholder:text-[var(--c-muted)] focus:outline-none sm:text-sm"
            />
            {url && (
              <button
                type="button"
                disabled={disabled}
                onClick={() => updateUrl('')}
                aria-label={vi ? 'Xóa link' : 'Clear URL'}
                className="flex h-9 w-9 shrink-0 cursor-pointer items-center justify-center rounded-lg text-[var(--c-muted)] transition hover:bg-[var(--c-surface)] hover:text-[var(--c-danger-text)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--c-accent)]"
              >
                <svg className="h-4 w-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                  <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M6 18L18 6M6 6l12 12" />
                </svg>
              </button>
            )}
            <button
              type="button"
              disabled={disabled}
              onClick={handlePasteClick}
              className="inline-flex h-9 shrink-0 cursor-pointer items-center rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] px-3 text-xs font-semibold text-[var(--c-text-2)] transition hover:border-[var(--c-accent-border)] hover:text-[var(--c-accent-text)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--c-accent)] disabled:cursor-not-allowed disabled:opacity-50"
            >
              {vi ? 'Dán' : 'Paste'}
            </button>
          </div>
        </div>

        {needsStoryCookieHint && (
          <p className="rounded-lg border border-[var(--c-warn-border)] bg-[var(--c-warn-soft)] px-3 py-2 text-xs text-[var(--c-warn-text)]">
            {vi
              ? 'Story Instagram/Facebook yêu cầu cấu hình COOKIES_FILE trên server để tải.'
              : 'Instagram/Facebook Stories require COOKIES_FILE to be configured on the server.'}
          </p>
        )}

        {suggestedPlatform && (
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--c-warn-border)] bg-[var(--c-warn-soft)] px-3 py-2 text-xs text-[var(--c-warn-text)]">
            <span>
              {vi
                ? `Link này thuộc ${suggestedPlatform.label}. Chuyển sang trang ${suggestedPlatform.label} để tải đúng định dạng.`
                : `This link looks like ${suggestedPlatform.label}. Switch to ${suggestedPlatform.label} for matching formats.`}
            </span>
            <button
              type="button"
              onClick={() => onSwitchPlatform(suggestedPlatform.id, cleanUrl)}
              className="cursor-pointer rounded-md bg-[var(--c-primary)] px-2.5 py-1 font-semibold text-white transition hover:bg-[var(--c-primary-hover)]"
            >
              {vi ? `Mở ${suggestedPlatform.label}` : `Open ${suggestedPlatform.label}`}
            </button>
          </div>
        )}

        {previewLoading && (
          <div className="cryo-recessed flex flex-col gap-3 rounded-xl p-3 sm:flex-row sm:items-center">
            <div
              className={
                isSquarePreview
                  ? 'mx-auto aspect-square w-28 shrink-0 animate-pulse rounded-lg bg-[var(--c-surface)] sm:mx-0'
                  : 'h-24 w-full shrink-0 animate-pulse rounded-lg bg-[var(--c-surface)] sm:h-24 sm:w-40'
              }
            />
            <div className="min-w-0 flex-1 space-y-2.5">
              <div className="h-4 w-3/4 animate-pulse rounded bg-[var(--c-surface)]" />
              <div className="h-3 w-1/2 animate-pulse rounded bg-[var(--c-surface)]" />
              <div className="inline-flex items-center gap-2 font-mono text-[11px] text-[var(--c-accent-text)]">
                <span className="h-3 w-3 animate-spin rounded-full border-2 border-[var(--c-border-strong)] border-t-[var(--c-accent)]" />
                <span>{vi ? 'Đang kiểm tra link...' : 'Checking link...'}</span>
              </div>
            </div>
          </div>
        )}

        {previewReady && preview && (
          <div className="cryo-recessed flex flex-col gap-3 rounded-xl p-3 sm:flex-row sm:items-center">
            <div
              className={`relative shrink-0 overflow-hidden rounded-lg border border-[var(--c-border)] bg-[var(--c-bg)] ${
                isSquarePreview
                  ? 'mx-auto aspect-square w-36 sm:mx-0 sm:w-28'
                  : 'aspect-[16/10] max-h-60 w-full sm:aspect-video sm:max-h-none sm:w-48'
              }`}
            >
              {preview.thumbnail && !thumbFailed ? (
                <>
                  <img
                    src={resolveApiUrl(preview.thumbnail)}
                    alt=""
                    aria-hidden="true"
                    referrerPolicy="no-referrer"
                    className="pointer-events-none absolute inset-0 h-full w-full scale-110 object-cover opacity-30 blur-md select-none"
                  />
                  <img
                    src={resolveApiUrl(preview.thumbnail)}
                    alt=""
                    referrerPolicy="no-referrer"
                    onError={() => setThumbFailed(true)}
                    className="relative z-10 h-full w-full object-contain"
                  />
                </>
              ) : (
                <div className="flex flex-col items-center gap-1.5 px-2 text-center text-[var(--c-muted)]">
                  <PlatformIcon id={platform.id} className={`h-6 w-6 opacity-60 ${platform.iconClass}`} />
                  <span className="font-mono text-[10px]">
                    {vi ? 'Không có ảnh xem trước' : 'No preview image'}
                  </span>
                </div>
              )}
            </div>

            <div className="min-w-0 flex-1 space-y-2">
              <p className="line-clamp-2 font-display text-sm font-semibold leading-snug text-[var(--c-text)]">
                {preview.title}
              </p>
              <div className="flex flex-wrap items-center gap-2 font-mono text-[11px] text-[var(--c-muted)]">
                {preview.media_kind && (
                  <span className="rounded border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] px-2 py-0.5 text-[10px] font-semibold uppercase text-[var(--c-accent-text)]">
                    {mediaKindLabel(preview.media_kind, vi)}
                  </span>
                )}
                {preview.uploader && <span className="truncate">{preview.uploader}</span>}
                {preview.duration ? <span>{formatDuration(preview.duration)}</span> : null}
                {preview.width && preview.height ? (
                  <span>{preview.width}x{preview.height}</span>
                ) : null}
                {albumItems.length > 1 && (
                  <span>{vi ? `${albumItems.length} mục` : `${albumItems.length} items`}</span>
                )}
              </div>
            </div>
          </div>
        )}

        {albumItems.length > 1 && (
          <div className="cryo-recessed space-y-2.5 rounded-xl p-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                {vi
                  ? `Chọn mục trong album (${selectedIndices.length}/${albumItems.length})`
                  : `Select album items (${selectedIndices.length}/${albumItems.length})`}
              </span>
              <div className="flex gap-2">
                <button
                  type="button"
                  onClick={() => setSelectedIndices(albumItems.map((it) => it.index))}
                  className="cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface)] px-2 py-0.5 font-mono text-[10px] text-[var(--c-text-2)] hover:border-[var(--c-border-strong)]"
                >
                  {vi ? 'Chọn tất cả' : 'Select all'}
                </button>
                <button
                  type="button"
                  onClick={() => setSelectedIndices([])}
                  className="cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface)] px-2 py-0.5 font-mono text-[10px] text-[var(--c-muted)] hover:border-[var(--c-border-strong)]"
                >
                  {vi ? 'Bỏ chọn' : 'Clear'}
                </button>
              </div>
            </div>
            <div className="grid max-h-56 grid-cols-3 gap-2 overflow-y-auto sm:grid-cols-5">
              {albumItems.map((item) => {
                const checked = selectedIndices.includes(item.index)
                return (
                  <button
                    key={item.index}
                    type="button"
                    onClick={() => toggleItemIndex(item.index)}
                    className={`group relative aspect-square cursor-pointer overflow-hidden rounded-lg border bg-[var(--c-bg)] text-left transition ${
                      checked
                        ? 'border-[var(--c-accent)] ring-1 ring-[var(--c-accent)]'
                        : 'border-[var(--c-border)] opacity-60 hover:opacity-100'
                    }`}
                  >
                    {item.thumbnail ? (
                      <img
                        src={resolveApiUrl(item.thumbnail)}
                        alt=""
                        referrerPolicy="no-referrer"
                        className="h-full w-full object-contain"
                      />
                    ) : (
                      <div className="flex h-full w-full items-center justify-center bg-[var(--c-surface)] font-mono text-[10px] text-[var(--c-muted)]">
                        #{item.index}
                      </div>
                    )}
                    <span className="absolute left-1 top-1 rounded bg-black/70 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-white">
                      {checked ? '✓ ' : ''}#{item.index}
                    </span>
                    <span className="absolute bottom-1 right-1 rounded bg-black/70 px-1 py-0.5 font-mono text-[9px] uppercase text-white">
                      {item.kind === 'image' ? (vi ? 'Ảnh' : 'Img') : 'Vid'}
                    </span>
                  </button>
                )
              })}
            </div>
          </div>
        )}

        {!previewLoading && previewError && !suggestedPlatform && (
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-3 py-2 text-xs text-[var(--c-danger-text)]">
            <p className="min-w-0 flex-1">{previewError}</p>
            {onReportBug && (
              <button
                type="button"
                onClick={() =>
                  onReportBug({
                    target_url: cleanUrl,
                    page_path: `/download/${platform.slug}`,
                    error_detail: previewError,
                  })
                }
                className="shrink-0 cursor-pointer rounded border border-[var(--c-danger-border)] bg-black/15 px-2.5 py-1 font-mono text-[10px] font-semibold text-[var(--c-danger-text)] hover:brightness-110"
              >
                {vi ? 'Báo lỗi' : 'Report bug'}
              </button>
            )}
          </div>
        )}

        <div className="space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="block font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
              {vi ? 'Định dạng tải về' : 'Download Format'}
            </span>
            {formatHint && (
              <span
                className={`font-mono text-[10px] ${
                  previewReady ? 'text-[var(--c-accent-text)]' : 'text-[var(--c-muted)]'
                }`}
              >
                {formatHint}
              </span>
            )}
          </div>
          <div className={formatGridClass}>
            {displayedFormats.map((opt) => {
              const formatLocked = disabled || !previewReady
              const incompatible =
                previewReady && !isFormatAllowedForMediaKind(opt.group, effectiveMediaKind)
              const active = previewReady && !incompatible && effectiveFormat === opt.value
              return (
                <button
                  key={opt.value}
                  type="button"
                  disabled={formatLocked || incompatible}
                  title={
                    incompatible
                      ? vi
                        ? `Không tương thích với ${mediaKindLabel(effectiveMediaKind, vi)}`
                        : `Not compatible with ${mediaKindLabel(effectiveMediaKind, vi)}`
                      : undefined
                  }
                  onClick={() => setFormat(opt.value)}
                  className={`min-h-[44px] w-full rounded-lg border px-2 font-mono text-xs font-semibold transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--c-accent)] sm:min-h-[40px] ${
                    formatLocked || incompatible
                      ? 'cursor-not-allowed border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-muted)] opacity-40'
                      : active
                        ? 'cursor-pointer border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                        : 'cursor-pointer border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-text-2)] hover:border-[var(--c-border-strong)]'
                  }`}
                >
                  {opt.label}
                </button>
              )
            })}
          </div>
        </div>

        {validationError && (
          <p className="rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-3 py-2 text-xs text-[var(--c-danger-text)]">
            {validationError}
          </p>
        )}

        <div className="flex flex-col gap-2.5 pt-1 pb-[max(0.25rem,env(safe-area-inset-bottom))] sm:flex-row sm:items-center sm:justify-end">
          <button
            type="submit"
            disabled={submitBlocked}
            className="cryo-btn-primary inline-flex min-h-[48px] w-full cursor-pointer items-center justify-center gap-2 rounded-xl px-6 text-sm font-semibold disabled:cursor-not-allowed disabled:opacity-50 sm:h-11 sm:w-auto sm:min-w-[180px] sm:rounded-lg"
          >
            {previewLoading ? (
              <>
                <span className="h-3.5 w-3.5 animate-spin rounded-full border-2 border-white/40 border-t-white" />
                <span>{vi ? 'Đang kiểm tra link...' : 'Checking link...'}</span>
              </>
            ) : albumItems.length > 1 ? (
              <span>
                {vi
                  ? `Tải ${selectedIndices.length} mục (${effectiveFormat.toUpperCase()})`
                  : `Download ${selectedIndices.length} items (${effectiveFormat.toUpperCase()})`}
              </span>
            ) : (
              <span>
                {vi
                  ? `Tải ${effectiveFormat.toUpperCase()}`
                  : `Download ${effectiveFormat.toUpperCase()}`}
              </span>
            )}
          </button>
        </div>

        {showThumbSection && (
          <div className="cryo-recessed space-y-3 rounded-xl border-t border-[var(--c-border)] p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                {thumbSectionTitle}
              </span>
              {!thumbReady && (
                <span className="font-mono text-[10px] text-[var(--c-muted)]">
                  {vi ? 'Mở khóa sau khi kiểm tra link' : 'Unlocks after preview loads'}
                </span>
              )}
            </div>
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap gap-2">
                {THUMB_FORMATS.map((opt) => {
                  const locked = disabled || !thumbReady
                  const active = thumbReady && thumbFormat === opt.value
                  return (
                    <button
                      key={opt.value}
                      type="button"
                      disabled={locked}
                      onClick={() => setThumbFormat(opt.value)}
                      className={`min-h-[38px] rounded-lg border px-3.5 font-mono text-xs font-semibold transition ${
                        locked
                          ? 'cursor-not-allowed border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-muted)] opacity-40'
                          : active
                            ? 'cursor-pointer border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                            : 'cursor-pointer border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text-2)] hover:border-[var(--c-border-strong)]'
                      }`}
                    >
                      {opt.label}
                    </button>
                  )
                })}
              </div>
              <button
                type="button"
                disabled={disabled || !thumbReady}
                onClick={handleThumbDownload}
                className="inline-flex h-10 cursor-pointer items-center justify-center rounded-lg border border-[var(--c-border-strong)] bg-[var(--c-surface)] px-4 text-xs font-semibold text-[var(--c-text)] transition hover:border-[var(--c-accent-border)] hover:text-[var(--c-accent-text)] disabled:cursor-not-allowed disabled:opacity-45"
              >
                {platform.id === 'youtube'
                  ? vi
                    ? `Tải Thumbnail ${thumbFormat.toUpperCase()}`
                    : `Download Thumbnail ${thumbFormat.toUpperCase()}`
                  : vi
                    ? `Tải Ảnh bìa ${thumbFormat.toUpperCase()}`
                    : `Download Cover ${thumbFormat.toUpperCase()}`}
              </button>
            </div>
          </div>
        )}
      </div>
    </form>
  )
}
