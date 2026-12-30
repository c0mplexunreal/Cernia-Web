import { useEffect, useRef, useState, type ClipboardEvent, type DragEvent, type FormEvent } from 'react'
import { formatBytes, submitBugReport } from '../api'
import { ApiError, type BugReportCategory, type UiLang } from '../types'

export interface BugReportInitialContext {
  category?: BugReportCategory
  target_url?: string
  page_path?: string
  error_detail?: string
}

interface BugReportModalProps {
  open: boolean
  lang: UiLang
  enabled: boolean
  initial?: BugReportInitialContext | null
  onClose: () => void
}

const CATEGORIES: { value: BugReportCategory; labelVi: string; labelEn: string }[] = [
  { value: 'download', labelVi: 'Lỗi tải media', labelEn: 'Download issue' },
  { value: 'compress', labelVi: 'Lỗi nén file', labelEn: 'Compress issue' },
  { value: 'convert', labelVi: 'Lỗi đổi định dạng / GIF', labelEn: 'Convert / GIF issue' },
  { value: 'ui', labelVi: 'Lỗi giao diện', labelEn: 'UI / layout issue' },
  { value: 'other', labelVi: 'Khác', labelEn: 'Other' },
]

const MAX_IMAGE_BYTES = 10 * 1024 * 1024
const ALLOWED_IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/webp', 'image/gif']

export function BugReportModal({ open, lang, enabled, initial, onClose }: BugReportModalProps) {
  const vi = lang === 'vi'
  const [category, setCategory] = useState<BugReportCategory>('download')
  const [message, setMessage] = useState('')
  const [targetUrl, setTargetUrl] = useState('')
  const [contact, setContact] = useState('')
  const [website, setWebsite] = useState('')
  const [submitting, setSubmitting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [sent, setSent] = useState(false)
  const [imageFile, setImageFile] = useState<File | null>(null)
  const [imagePreview, setImagePreview] = useState<string | null>(null)
  const [dragging, setDragging] = useState(false)
  const fileInputRef = useRef<HTMLInputElement>(null)

  useEffect(() => {
    if (!open) return
    setCategory(initial?.category ?? 'download')
    setTargetUrl(initial?.target_url ?? '')
    setMessage('')
    setContact('')
    setWebsite('')
    setError(null)
    setSent(false)
    setImageFile(null)
    setDragging(false)
  }, [open, initial])

  useEffect(() => {
    if (!open) {
      setImageFile(null)
      setDragging(false)
    }
  }, [open])

  useEffect(() => {
    if (!imageFile) {
      setImagePreview(null)
      return
    }
    const url = URL.createObjectURL(imageFile)
    setImagePreview(url)
    return () => URL.revokeObjectURL(url)
  }, [imageFile])

  useEffect(() => {
    if (!open) return
    const previous = document.activeElement as HTMLElement | null
    document.body.style.overflow = 'hidden'
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('keydown', onKey)
      document.body.style.overflow = ''
      previous?.focus()
    }
  }, [open, onClose])

  if (!open) return null

  const attachImage = (file: File) => {
    if (!ALLOWED_IMAGE_TYPES.includes(file.type)) {
      setError(
        vi
          ? 'Chỉ chấp nhận ảnh PNG, JPEG, WebP hoặc GIF.'
          : 'Only PNG, JPEG, WebP or GIF images are allowed.',
      )
      return
    }
    if (file.size > MAX_IMAGE_BYTES) {
      setError(
        vi
          ? 'Ảnh vượt quá giới hạn 10 MB. Hãy chọn ảnh nhỏ hơn (PNG/JPEG/WebP/GIF, không tự nén).'
          : 'Image exceeds the 10 MB limit. Choose a smaller image (PNG/JPEG/WebP/GIF, not compressed).',
      )
      return
    }
    setError(null)
    setImageFile(file)
  }

  const handlePaste = (e: ClipboardEvent<HTMLDivElement>) => {
    const items = e.clipboardData?.items
    if (!items) return
    let found: File | null = null
    for (let i = 0; i < items.length; i++) {
      const item = items[i]
      if (item.kind === 'file' && item.type.startsWith('image/')) {
        found = item.getAsFile()
        if (found) break
      }
    }
    if (!found) return
    e.preventDefault()
    attachImage(found)
  }

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault()
    setDragging(false)
    const file = e.dataTransfer?.files?.[0]
    if (file) attachImage(file)
  }

  const handleSubmit = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    setError(null)
    const trimmedMsg = message.trim()
    if (trimmedMsg.length < 10 || trimmedMsg.length > 1000) {
      setError(
        vi
          ? 'Vui lòng mô tả lỗi từ 10 đến 1000 ký tự.'
          : 'Please describe the issue between 10 and 1000 characters.',
      )
      return
    }
    setSubmitting(true)
    try {
      await submitBugReport({
        category,
        message: trimmedMsg,
        target_url: targetUrl.trim() || undefined,
        page_path: initial?.page_path || window.location.pathname,
        error_detail: initial?.error_detail || undefined,
        contact: contact.trim() || undefined,
        website: website || undefined,
        image: imageFile,
      })
      setSent(true)
    } catch (err: unknown) {
      if (err instanceof ApiError && err.status === 429) {
        setError(
          vi
            ? 'Bạn gửi hơi nhanh. Vui lòng chờ 30 giây trước khi gửi lại.'
            : 'Rate limited. Please wait 30 seconds before sending another report.',
        )
      } else if (err instanceof ApiError && err.status === 503) {
        setError(
          vi
            ? 'Tính năng báo lỗi chưa được cấu hình webhook trên server.'
            : 'Bug reporting webhook is not configured on this server yet.',
        )
      } else if (err instanceof ApiError && err.status === 413) {
        setError(
          vi
            ? 'Ảnh vượt quá giới hạn tải lên. Ảnh tối đa 10 MB (PNG/JPEG/WebP/GIF) và không được tự động nén — hãy chọn ảnh nhỏ hơn.'
            : 'Image upload exceeds the limit. Maximum image size is 10 MB (PNG/JPEG/WebP/GIF), and images are not auto-compressed — please choose a smaller image.',
        )
      } else {
        setError(
          err instanceof Error
            ? err.message
            : vi
              ? 'Không thể gửi báo lỗi lúc này.'
              : 'Could not send bug report right now.',
        )
      }
    } finally {
      setSubmitting(false)
    }
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="bug-report-title"
      className="fixed inset-0 z-[70] flex items-center justify-center p-3 sm:p-4"
    >
      <div aria-hidden="true" onClick={onClose} className="fixed inset-0 bg-black/70" />
      <div
        onPaste={handlePaste}
        className="cryo-popover cernia-pop-in relative z-10 flex max-h-[calc(100dvh-1.5rem)] w-full max-w-lg flex-col overflow-hidden rounded-2xl"
      >
        <div className="flex shrink-0 items-start justify-between gap-3 border-b border-[var(--c-border)] px-4 py-3.5 sm:px-6 sm:py-4">
          <div>
            <h2 id="bug-report-title" className="font-display text-lg font-bold text-[var(--c-text)]">
              {vi ? 'Báo lỗi' : 'Report a Bug'}
            </h2>
            <p className="mt-0.5 text-xs text-[var(--c-muted)]">
              {vi
                ? 'Gửi nhanh lỗi gặp phải để được kiểm tra và sửa sớm.'
                : 'Share details of the issue so it can be investigated quickly.'}
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={vi ? 'Đóng' : 'Close'}
            className="flex h-9 w-9 shrink-0 cursor-pointer items-center justify-center rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-text-2)] hover:border-[var(--c-accent-border)]"
          >
            <svg className="h-4 w-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M6 18L18 6M6 6l12 12" />
            </svg>
          </button>
        </div>

        {sent ? (
          <div className="space-y-4 px-4 py-4 pb-[max(1rem,env(safe-area-inset-bottom))] sm:px-6 sm:py-5">
            <div className="rounded-xl border border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] px-4 py-3 text-sm text-[var(--c-ok-text)]">
              {vi ? 'Đã gửi báo lỗi thành công. Cảm ơn bạn!' : 'Bug report sent. Thank you!'}
            </div>
            <button
              type="button"
              onClick={onClose}
              className="cryo-btn-primary h-10 w-full cursor-pointer rounded-xl text-sm font-semibold"
            >
              {vi ? 'Đóng' : 'Done'}
            </button>
          </div>
        ) : (
          <form onSubmit={handleSubmit} className="flex min-h-0 flex-1 flex-col overflow-hidden">
            <div className="min-h-0 flex-1 space-y-3.5 overflow-y-auto overscroll-contain px-4 py-3.5 sm:px-6 sm:py-4">
            {!enabled && (
              <p className="rounded-lg border border-[var(--c-warn-border)] bg-[var(--c-warn-soft)] px-3 py-2 text-xs text-[var(--c-warn-text)]">
                {vi
                  ? 'Server hiện chưa bật webhook nhận báo lỗi (BUG_REPORT_WEBHOOK_URL).'
                  : 'Bug report webhook is not enabled on this server yet.'}
              </p>
            )}

            <input
              type="text"
              name="website"
              tabIndex={-1}
              autoComplete="off"
              value={website}
              onChange={(e) => setWebsite(e.target.value)}
              className="hidden"
              aria-hidden="true"
            />

            <div className="space-y-2">
              <span
                id="bug-category-label"
                className="block font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]"
              >
                {vi ? 'Loại lỗi' : 'Category'}
              </span>
              <div
                role="radiogroup"
                aria-labelledby="bug-category-label"
                className="grid grid-cols-2 gap-2"
              >
                {CATEGORIES.map((c, idx) => {
                  const active = category === c.value
                  const isLast = idx === CATEGORIES.length - 1
                  return (
                    <button
                      key={c.value}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      disabled={submitting}
                      onClick={() => setCategory(c.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'ArrowRight' || e.key === 'ArrowDown') {
                          e.preventDefault()
                          setCategory(CATEGORIES[(idx + 1) % CATEGORIES.length].value)
                        } else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') {
                          e.preventDefault()
                          setCategory(
                            CATEGORIES[(idx - 1 + CATEGORIES.length) % CATEGORIES.length].value,
                          )
                        }
                      }}
                      className={`flex min-h-[40px] cursor-pointer items-center gap-2 rounded-xl border px-2.5 py-2 text-left text-xs font-semibold transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--c-accent)] ${
                        isLast ? 'col-span-2' : ''
                      } ${
                        active
                          ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                          : 'border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-text-2)] hover:border-[var(--c-border-strong)] hover:text-[var(--c-text)]'
                      }`}
                    >
                      <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)]">
                        {c.value === 'download' && (
                          <svg className="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2} aria-hidden="true">
                            <path strokeLinecap="round" strokeLinejoin="round" d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4" />
                          </svg>
                        )}
                        {c.value === 'compress' && (
                          <svg className="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2} aria-hidden="true">
                            <path strokeLinecap="round" strokeLinejoin="round" d="M13 10V3L4 14h7v7l9-11h-7z" />
                          </svg>
                        )}
                        {c.value === 'convert' && (
                          <svg className="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2} aria-hidden="true">
                            <path strokeLinecap="round" strokeLinejoin="round" d="M8 7h12m0 0l-4-4m4 4l-4 4m0 6H4m0 0l4 4m-4-4l4-4" />
                          </svg>
                        )}
                        {c.value === 'ui' && (
                          <svg className="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2} aria-hidden="true">
                            <path strokeLinecap="round" strokeLinejoin="round" d="M4 5a1 1 0 011-1h14a1 1 0 011 1v2a1 1 0 01-1 1H5a1 1 0 01-1-1V5zM4 13a1 1 0 011-1h6a1 1 0 011 1v6a1 1 0 01-1 1H5a1 1 0 01-1-1v-6zM16 13a1 1 0 011-1h2a1 1 0 011 1v6a1 1 0 01-1 1h-2a1 1 0 01-1-1v-6z" />
                          </svg>
                        )}
                        {c.value === 'other' && (
                          <svg className="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2} aria-hidden="true">
                            <path strokeLinecap="round" strokeLinejoin="round" d="M8 10h.01M12 10h.01M16 10h.01M21 12c0 4.418-4.03 8-9 8a9.863 9.863 0 01-4.255-.949L3 20l1.395-3.72C3.512 15.042 3 13.574 3 12c0-4.418 4.03-8 9-8s9 3.582 9 8z" />
                          </svg>
                        )}
                      </span>
                      <span className="truncate">{vi ? c.labelVi : c.labelEn}</span>
                    </button>
                  )
                })}
              </div>
            </div>

            <div className="space-y-1.5">
              <div className="flex items-center justify-between">
                <label htmlFor="bug-message" className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                  {vi ? 'Mô tả lỗi *' : 'Description *'}
                </label>
                <span className="font-mono text-[10px] text-[var(--c-muted)]">{message.trim().length}/1000</span>
              </div>
              <textarea
                id="bug-message"
                rows={3}
                maxLength={1000}
                value={message}
                onChange={(e) => setMessage(e.target.value)}
                disabled={submitting}
                placeholder={
                  vi
                    ? 'Mô tả ngắn điều gì đã xảy ra (10-1000 ký tự)...'
                    : 'Briefly describe what went wrong (10-1000 characters)...'
                }
                className="cryo-input w-full resize-none rounded-lg px-3 py-2.5 text-base sm:text-sm"
              />
            </div>

            <div className="space-y-1.5">
              <label htmlFor="bug-url" className="block font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                {vi ? 'Link gặp lỗi (tùy chọn)' : 'Affected URL (optional)'}
              </label>
              <input
                id="bug-url"
                type="text"
                maxLength={500}
                value={targetUrl}
                onChange={(e) => setTargetUrl(e.target.value)}
                disabled={submitting}
                placeholder="https://..."
                className="cryo-input h-10 w-full rounded-lg px-3 text-base sm:text-sm"
              />
            </div>

            <div className="space-y-1.5">
              <div className="flex items-center justify-between">
                <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                  {vi ? 'Ảnh chụp lỗi (tùy chọn)' : 'Screenshot (optional)'}
                </span>
                <span className="font-mono text-[10px] text-[var(--c-muted)]">
                  {imageFile ? formatBytes(imageFile.size) : vi ? 'Tối đa 10 MB' : 'Max 10 MB'}
                </span>
              </div>
              <div
                onDragOver={(e) => {
                  e.preventDefault()
                  setDragging(true)
                }}
                onDragLeave={() => setDragging(false)}
                onDrop={handleDrop}
                className={`rounded-xl border border-dashed p-3 transition-colors ${
                  dragging
                    ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)]'
                    : 'border-[var(--c-border-strong)] bg-[var(--c-surface-2)]'
                }`}
              >
                {imageFile && imagePreview ? (
                  <div className="flex items-start gap-3">
                    <img
                      src={imagePreview}
                      alt={vi ? 'Ảnh xem trước' : 'Image preview'}
                      className="max-h-36 min-w-0 rounded-lg object-contain"
                    />
                    <div className="min-w-0 flex-1 space-y-1">
                      <p className="truncate text-xs font-medium text-[var(--c-text)]">
                        {imageFile.name}
                      </p>
                      <p className="font-mono text-[11px] text-[var(--c-muted)]">
                        {formatBytes(imageFile.size)}
                      </p>
                      <button
                        type="button"
                        onClick={() => {
                          setImageFile(null)
                          if (fileInputRef.current) fileInputRef.current.value = ''
                        }}
                        disabled={submitting}
                        className="min-h-[36px] cursor-pointer rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-3 text-xs font-semibold text-[var(--c-danger-text)] disabled:cursor-not-allowed disabled:opacity-50"
                      >
                        {vi ? 'Xóa ảnh' : 'Remove image'}
                      </button>
                    </div>
                  </div>
                ) : (
                  <div className="flex flex-col items-center gap-1.5 py-2 text-center">
                    <p className="text-xs text-[var(--c-text-2)]">
                      {vi
                        ? 'Kéo thả, dán (Ctrl+V) hoặc chọn ảnh để đính kèm.'
                        : 'Drop, paste (Ctrl+V) or choose an image to attach.'}
                    </p>
                    <button
                      type="button"
                      onClick={() => fileInputRef.current?.click()}
                      disabled={submitting}
                      className="min-h-[40px] cursor-pointer rounded-lg border border-[var(--c-border-strong)] bg-[var(--c-surface)] px-3 text-xs font-semibold text-[var(--c-text)] disabled:cursor-not-allowed disabled:opacity-50"
                    >
                      {vi ? 'Chọn ảnh' : 'Choose image'}
                    </button>
                    <p className="font-mono text-[10px] text-[var(--c-muted)]">
                      PNG / JPEG / WebP / GIF · {vi ? 'tối đa' : 'max'} 10 MB
                    </p>
                  </div>
                )}
              </div>
              <input
                ref={fileInputRef}
                type="file"
                accept="image/png,image/jpeg,image/webp,image/gif"
                className="hidden"
                onChange={(e) => {
                  const file = e.target.files?.[0]
                  if (file) attachImage(file)
                }}
                disabled={submitting}
              />
            </div>

            <div className="space-y-1.5">
              <label htmlFor="bug-contact" className="block font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                {vi ? 'Liên hệ (tùy chọn)' : 'Contact (optional)'}
              </label>
              <input
                id="bug-contact"
                type="text"
                maxLength={100}
                value={contact}
                onChange={(e) => setContact(e.target.value)}
                disabled={submitting}
                placeholder={vi ? 'Discord username hoặc email' : 'Discord handle or email'}
                className="cryo-input h-10 w-full rounded-lg px-3 text-base sm:text-sm"
              />
            </div>

            {error && (
              <p className="rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-3 py-2 text-xs text-[var(--c-danger-text)]">
                {error}
              </p>
            )}
            </div>

            <div className="flex shrink-0 items-center justify-end gap-2.5 border-t border-[var(--c-border)] bg-[var(--c-popover)] px-4 pt-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] sm:px-6 sm:pb-4">
              <button
                type="button"
                onClick={onClose}
                disabled={submitting}
                className="min-h-[44px] cursor-pointer rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)] px-4 text-sm font-medium text-[var(--c-text-2)] hover:border-[var(--c-border-strong)] sm:h-10"
              >
                {vi ? 'Hủy' : 'Cancel'}
              </button>
              <button
                type="submit"
                disabled={submitting || !enabled}
                className="cryo-btn-primary min-h-[44px] cursor-pointer rounded-xl px-5 text-sm font-semibold disabled:cursor-not-allowed disabled:opacity-50 sm:h-10"
              >
                {submitting ? (vi ? 'Đang gửi...' : 'Sending...') : vi ? 'Gửi báo lỗi' : 'Send Report'}
              </button>
            </div>
          </form>
        )}
      </div>
    </div>
  )
}
