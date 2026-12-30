import { useEffect, useState } from 'react'
import type { JobToast, UiLang } from '../types'

interface JobToastStackProps {
  lang: UiLang
  toasts: JobToast[]
  onDismiss: (id: string) => void
  onFocusJob: (token: string) => void
}

function ToastCard({
  lang,
  toast,
  onDismiss,
  onFocusJob,
}: {
  lang: UiLang
  toast: JobToast
  onDismiss: (id: string) => void
  onFocusJob: (token: string) => void
}) {
  const [hovered, setHovered] = useState(false)
  const vi = lang === 'vi'

  useEffect(() => {
    if (hovered) return
    const timer = window.setTimeout(() => onDismiss(toast.id), 9500)
    return () => window.clearTimeout(timer)
  }, [hovered, onDismiss, toast.id])

  const isDone = toast.variant === 'done'

  return (
    <div
      role="status"
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      className={`cryo-popover cernia-pop-in pointer-events-auto rounded-xl border p-3 ${
        isDone ? 'border-[var(--c-ok-border)]' : 'border-[var(--c-danger-border)]'
      }`}
    >
      <div className="flex items-start gap-2.5">
        <div
          className={`mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border ${
            isDone
              ? 'border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] text-[var(--c-ok-text)]'
              : 'border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] text-[var(--c-danger-text)]'
          }`}
        >
          {isDone ? (
            <svg className="h-4 w-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2.2} d="M5 13l4 4L19 7" />
            </svg>
          ) : (
            <svg className="h-4 w-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path
                strokeLinecap="round"
                strokeLinejoin="round"
                strokeWidth={2}
                d="M12 9v2m0 4h.01M10.29 3.86l-7.5 13A1 1 0 003.65 18.4h16.7a1 1 0 00.86-1.54l-7.5-13a1 1 0 00-1.72 0z"
              />
            </svg>
          )}
        </div>

        <div className="min-w-0 flex-1">
          <div className="flex items-start justify-between gap-2">
            <p className="truncate font-display text-xs font-semibold text-[var(--c-text)]">{toast.title}</p>
            <button
              type="button"
              onClick={() => onDismiss(toast.id)}
              aria-label={vi ? 'Đóng thông báo' : 'Dismiss notification'}
              className="shrink-0 cursor-pointer rounded p-0.5 text-[var(--c-muted)] transition hover:text-[var(--c-text)]"
            >
              <svg className="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M6 18L18 6M6 6l12 12" />
              </svg>
            </button>
          </div>
          <p className="mt-0.5 line-clamp-2 text-[11px] text-[var(--c-text-2)]">{toast.subtitle}</p>

          <div className="mt-2 flex flex-wrap items-center gap-1.5">
            {isDone && toast.download_url && (
              <a
                href={toast.download_url}
                download={toast.filename || undefined}
                className="inline-flex items-center gap-1 rounded-md bg-[var(--c-primary)] px-2.5 py-1 text-[11px] font-semibold text-white transition hover:bg-[var(--c-primary-hover)]"
              >
                {vi ? 'Tải ngay' : 'Save'}
              </a>
            )}
            <button
              type="button"
              onClick={() => {
                onFocusJob(toast.token)
                onDismiss(toast.id)
              }}
              className="cursor-pointer rounded-md border border-[var(--c-border)] bg-[var(--c-surface)] px-2 py-1 text-[11px] font-medium text-[var(--c-text-2)] transition hover:border-[var(--c-border-strong)] hover:text-[var(--c-text)]"
            >
              {vi ? 'Chi tiết' : 'View'}
            </button>
          </div>
        </div>
      </div>
    </div>
  )
}

export function JobToastStack({
  lang,
  toasts,
  onDismiss,
  onFocusJob,
}: JobToastStackProps) {
  if (toasts.length === 0) return null

  return (
    <div
      aria-live="polite"
      className="pointer-events-none fixed top-16 right-3 z-50 flex w-[min(22rem,calc(100vw-1.5rem))] flex-col gap-2 sm:right-5"
    >
      {toasts.map((toast) => (
        <ToastCard
          key={toast.id}
          lang={lang}
          toast={toast}
          onDismiss={onDismiss}
          onFocusJob={onFocusJob}
        />
      ))}
    </div>
  )
}
