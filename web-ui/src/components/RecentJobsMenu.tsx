import { useEffect, useRef, useState } from 'react'
import { formatBytes } from '../api'
import { getWebCopy } from '../i18n'
import {
  getBrowserNotificationState,
  getTaskKindBadge,
  playNotificationSfx,
  requestBrowserNotificationPermission,
  type BrowserNotifyState,
} from '../notifications'
import { type NotificationPrefs, type RecentJobItem, type TrackedJob, type UiLang } from '../types'

interface RecentJobsMenuProps {
  lang: UiLang
  items: RecentJobItem[]
  trackedJobs: TrackedJob[]
  prefs: NotificationPrefs
  onUpdatePrefs: (next: NotificationPrefs) => void
  onFocusJob: (token: string) => void
  onRemove: (fileId: string) => void
  onClear: () => void
}

function formatRemaining(expiresAt: number, now: number, lang: UiLang): string {
  const sec = Math.max(0, Math.floor((expiresAt - now) / 1000))
  const m = Math.floor(sec / 60)
  const s = String(sec % 60).padStart(2, '0')
  return getWebCopy(lang).recent.left(m, s)
}

export function RecentJobsMenu({
  lang,
  items,
  trackedJobs,
  prefs,
  onUpdatePrefs,
  onFocusJob,
  onRemove,
  onClear,
}: RecentJobsMenuProps) {
  const [open, setOpen] = useState(false)
  const [tab, setTab] = useState<'tasks' | 'alerts'>('tasks')
  const [now, setNow] = useState(() => Date.now())
  const [copiedId, setCopiedId] = useState<string | null>(null)
  const [permState, setPermState] = useState<BrowserNotifyState>(() => getBrowserNotificationState())
  const wrapRef = useRef<HTMLDivElement | null>(null)
  const vi = lang === 'vi'
  const t = getWebCopy(lang).recent

  useEffect(() => {
    if (!open) return
    setNow(Date.now())
    setPermState(getBrowserNotificationState())
    const id = window.setInterval(() => setNow(Date.now()), 1000)
    const onDown = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) {
        setOpen(false)
      }
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setOpen(false)
    }
    window.addEventListener('mousedown', onDown)
    window.addEventListener('keydown', onKey)
    return () => {
      window.clearInterval(id)
      window.removeEventListener('mousedown', onDown)
      window.removeEventListener('keydown', onKey)
    }
  }, [open])

  const liveItems = items.filter((item) => item.expires_at > now)
  const runningJobs = trackedJobs.filter((j) => j.status === 'queued' || j.status === 'processing')
  const failedJobs = trackedJobs.filter((j) => j.status === 'failed')
  const alertsActive = (prefs.browserNotify && permState === 'granted') || prefs.soundEnabled

  const copyLink = async (item: RecentJobItem) => {
    try {
      const abs = new URL(item.download_url, window.location.origin).toString()
      await navigator.clipboard.writeText(abs)
      setCopiedId(item.file_id)
      window.setTimeout(() => setCopiedId((prev) => (prev === item.file_id ? null : prev)), 1500)
    } catch {
      // Clipboard may be restricted on plain HTTP
    }
  }

  const handleToggleBrowserNotify = async () => {
    if (prefs.browserNotify) {
      onUpdatePrefs({ ...prefs, browserNotify: false })
      return
    }
    const perm = await requestBrowserNotificationPermission()
    setPermState(perm)
    if (perm === 'granted') {
      onUpdatePrefs({ ...prefs, browserNotify: true })
    }
  }

  const handleToggleSound = () => {
    const next = !prefs.soundEnabled
    onUpdatePrefs({ ...prefs, soundEnabled: next })
    if (next) playNotificationSfx('done')
  }

  const badgeCount = runningJobs.length > 0 ? runningJobs.length : liveItems.length

  return (
    <div ref={wrapRef} className="relative">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        title={vi ? 'Tác vụ & Thông báo' : 'Tasks & Alerts'}
        className={`relative inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border px-2 text-xs font-medium transition focus-visible:outline-2 focus-visible:outline-[var(--c-accent)] sm:px-2.5 ${
          runningJobs.length > 0
            ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
            : 'border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text-2)] hover:border-[var(--c-border-strong)] hover:text-[var(--c-text)]'
        }`}
      >
        {runningJobs.length > 0 ? (
          <span className="h-3.5 w-3.5 animate-spin rounded-full border-2 border-[var(--c-accent-border)] border-t-[var(--c-accent)]" />
        ) : (
          <svg className="h-3.5 w-3.5 text-[var(--c-accent)]" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
            <path
              strokeLinecap="round"
              strokeLinejoin="round"
              strokeWidth={2}
              d="M15 17h5l-1.405-1.405A2.032 2.032 0 0118 14.158V11a6.002 6.002 0 00-4-5.659V5a2 2 0 10-4 0v.341C7.67 6.165 6 8.388 6 11v3.159c0 .538-.214 1.055-.595 1.436L4 17h5m6 0v1a3 3 0 11-6 0v-1m6 0H9"
            />
          </svg>
        )}

        <span className="hidden sm:inline">{vi ? 'Tác vụ' : 'Tasks'}</span>

        {badgeCount > 0 && (
          <span className="rounded bg-[var(--c-accent-soft)] px-1.5 font-mono text-[10px] font-semibold text-[var(--c-accent-text)]">
            {badgeCount}
          </span>
        )}

        {alertsActive && runningJobs.length === 0 && (
          <span
            aria-hidden="true"
            className="h-1.5 w-1.5 rounded-full bg-[var(--c-ok-text)]"
          />
        )}
      </button>

      {open && (
        <>
          <div
            aria-hidden="true"
            onClick={() => setOpen(false)}
            className="fixed inset-0 z-40 bg-black/35 sm:hidden"
          />
          <div className="cryo-popover cernia-pop-in fixed inset-x-3 top-16 z-50 max-h-[calc(100vh-5rem)] w-auto overflow-y-auto rounded-xl p-3 sm:absolute sm:inset-x-auto sm:top-full sm:right-0 sm:mt-2 sm:w-96 sm:max-w-[calc(100vw-2rem)]">
            <div className="mb-3 grid grid-cols-2 gap-1 rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] p-1">
              <button
                type="button"
                onClick={() => setTab('tasks')}
                className={`cursor-pointer rounded-md px-2.5 py-1.5 text-xs font-semibold transition ${
                  tab === 'tasks'
                    ? 'bg-[var(--c-primary)] text-white shadow-sm'
                    : 'text-[var(--c-text-2)] hover:text-[var(--c-text)]'
                }`}
              >
                {vi ? 'Tác vụ' : 'Tasks'}
                {runningJobs.length > 0 ? ` (${runningJobs.length})` : liveItems.length > 0 ? ` (${liveItems.length})` : ''}
              </button>
              <button
                type="button"
                onClick={() => setTab('alerts')}
                className={`flex cursor-pointer items-center justify-center gap-1.5 rounded-md px-2.5 py-1.5 text-xs font-semibold transition ${
                  tab === 'alerts'
                    ? 'bg-[var(--c-primary)] text-white shadow-sm'
                    : 'text-[var(--c-text-2)] hover:text-[var(--c-text)]'
                }`}
              >
                <span>{vi ? 'Thông báo' : 'Alerts'}</span>
                {alertsActive && (
                  <span className="h-1.5 w-1.5 rounded-full bg-emerald-400" />
                )}
              </button>
            </div>

            {tab === 'tasks' ? (
              <div className="space-y-3">
                {runningJobs.length > 0 && (
                  <div className="space-y-1.5">
                    <p className="px-1 font-mono text-[10px] font-semibold uppercase tracking-wider text-[var(--c-accent-text)]">
                      {vi ? `Đang chạy (${runningJobs.length})` : `Running (${runningJobs.length})`}
                    </p>
                    <div className="max-h-40 space-y-1.5 overflow-y-auto pr-0.5">
                      {runningJobs.map((job) => (
                        <button
                          key={job.token}
                          type="button"
                          onClick={() => {
                            onFocusJob(job.token)
                            setOpen(false)
                          }}
                          className="cryo-recessed block w-full cursor-pointer rounded-lg px-2.5 py-2 text-left transition hover:border-[var(--c-accent-border)]"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="rounded bg-[var(--c-accent-soft)] px-1.5 py-0.5 font-mono text-[9px] font-semibold uppercase text-[var(--c-accent-text)]">
                              {getTaskKindBadge(job.kind, lang)}
                            </span>
                            <span className="font-mono text-[11px] font-semibold text-[var(--c-text)]">
                              {job.progress}%
                            </span>
                          </div>
                          <p className="mt-1 truncate text-xs font-medium text-[var(--c-text)]">{job.label}</p>
                          <div className="mt-1.5 h-1.5 w-full overflow-hidden rounded-full bg-[var(--c-surface)]">
                            <div
                              className="h-full rounded-full bg-gradient-to-r from-[var(--c-primary)] to-[var(--c-accent)] transition-all duration-300"
                              style={{ width: `${Math.max(6, job.progress)}%` }}
                            />
                          </div>
                          <p className="mt-1 truncate text-[10px] text-[var(--c-muted)]">{job.message}</p>
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                {failedJobs.length > 0 && (
                  <div className="space-y-1.5">
                    <p className="px-1 font-mono text-[10px] font-semibold uppercase tracking-wider text-[var(--c-danger-text)]">
                      {vi ? 'Gặp lỗi' : 'Failed'}
                    </p>
                    {failedJobs.slice(0, 2).map((job) => (
                      <button
                        key={job.token}
                        type="button"
                        onClick={() => {
                          onFocusJob(job.token)
                          setOpen(false)
                        }}
                        className="block w-full cursor-pointer rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-2.5 py-2 text-left"
                      >
                        <p className="truncate text-xs font-semibold text-[var(--c-text)]">{job.label}</p>
                        <p className="mt-0.5 line-clamp-2 text-[10px] text-[var(--c-danger-text)]">{job.message}</p>
                      </button>
                    ))}
                  </div>
                )}

                <div>
                  <div className="mb-1.5 flex items-center justify-between gap-2 px-1">
                    <span className="font-mono text-[10px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                      {t.heading}
                    </span>
                    {liveItems.length > 0 && (
                      <button
                        type="button"
                        onClick={() => onClear()}
                        className="cursor-pointer font-mono text-[10px] font-medium text-[var(--c-muted)] transition hover:text-[var(--c-danger-text)]"
                      >
                        {t.clearAll}
                      </button>
                    )}
                  </div>

                  {liveItems.length === 0 ? (
                    <div className="cryo-recessed rounded-lg px-3 py-4 text-center text-xs text-[var(--c-muted)]">
                      {runningJobs.length > 0
                        ? vi
                          ? 'File xong sẽ tự hiện ở đây trong 3 phút.'
                          : 'Finished files will appear here for 3 minutes.'
                        : vi
                          ? 'Chưa có file nào. Bạn có thể chạy song song nhiều tool cùng lúc.'
                          : 'No recent files yet. You can run multiple tools at once.'}
                    </div>
                  ) : (
                    <div className="max-h-56 space-y-1.5 overflow-y-auto pr-0.5">
                      {liveItems.map((item) => {
                        return (
                          <div
                            key={item.file_id}
                            className="cryo-recessed flex items-center justify-between gap-2 rounded-lg px-2.5 py-2"
                          >
                            <div className="min-w-0 flex-1">
                              <p className="truncate text-xs font-semibold text-[var(--c-text)]" title={item.filename}>
                                {item.filename}
                              </p>
                              <p className="text-[10px] text-[var(--c-muted)]">
                                {item.output_bytes !== null ? `${formatBytes(item.output_bytes)} - ` : ''}
                                <span className="font-mono text-[var(--c-accent-text)]">
                                  {formatRemaining(item.expires_at, now, lang)}
                                </span>
                              </p>
                            </div>
                            <div className="flex shrink-0 items-center gap-1">
                              <button
                                type="button"
                                onClick={() => copyLink(item)}
                                title={vi ? 'Sao chép link' : 'Copy link'}
                                className="cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface)] px-1.5 py-1 text-[10px] font-medium text-[var(--c-text-2)] transition hover:border-[var(--c-accent-border)] hover:text-[var(--c-text)]"
                              >
                                {copiedId === item.file_id ? t.copied : t.copy}
                              </button>
                              <a
                                href={item.download_url}
                                download={item.filename}
                                className="rounded bg-[var(--c-primary)] px-2 py-1 text-[10px] font-semibold text-white transition hover:bg-[var(--c-primary-hover)]"
                              >
                                {t.save}
                              </a>
                              <button
                                type="button"
                                onClick={() => onRemove(item.file_id)}
                                title={vi ? 'Xóa khỏi lịch sử' : 'Remove from history'}
                                aria-label={vi ? 'Xóa khỏi lịch sử' : 'Remove from history'}
                                className="cursor-pointer rounded p-1 text-[var(--c-muted)] transition hover:text-[var(--c-danger-text)]"
                              >
                                <svg className="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                                  <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M6 18L18 6M6 6l12 12" />
                                </svg>
                              </button>
                            </div>
                          </div>
                        )
                      })}
                    </div>
                  )}
                </div>
              </div>
            ) : (
              <div className="space-y-3">
                <div className="cryo-recessed flex items-center justify-between gap-3 rounded-lg px-3 py-2.5">
                  <div className="min-w-0">
                    <p className="text-xs font-semibold text-[var(--c-text)]">
                      {vi ? 'Thông báo trình duyệt' : 'Browser Notifications'}
                    </p>
                    <p className="mt-0.5 text-[11px] text-[var(--c-muted)]">
                      {permState === 'unsupported'
                        ? vi
                          ? 'Trình duyệt này không hỗ trợ.'
                          : 'Not supported by this browser.'
                        : permState === 'denied'
                          ? vi
                            ? 'Đang bị chặn trong cài đặt trang web.'
                            : 'Blocked in browser site settings.'
                          : vi
                            ? 'Báo khi xong lúc bạn chuyển sang tab khác.'
                            : 'Alert when tasks finish while on another tab.'}
                    </p>
                  </div>
                  <button
                    type="button"
                    disabled={permState === 'unsupported' || permState === 'denied'}
                    onClick={handleToggleBrowserNotify}
                    className={`shrink-0 cursor-pointer rounded-lg border px-2.5 py-1 font-mono text-[11px] font-semibold transition disabled:cursor-not-allowed disabled:opacity-50 ${
                      prefs.browserNotify && permState === 'granted'
                        ? 'border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] text-[var(--c-ok-text)]'
                        : 'border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text-2)] hover:border-[var(--c-accent-border)]'
                    }`}
                  >
                    {prefs.browserNotify && permState === 'granted' ? 'ON' : 'OFF'}
                  </button>
                </div>

                <div className="cryo-recessed flex items-center justify-between gap-3 rounded-lg px-3 py-2.5">
                  <div className="min-w-0">
                    <p className="text-xs font-semibold text-[var(--c-text)]">
                      {vi ? 'Âm báo hoàn tất (SFX)' : 'Completion Sound (SFX)'}
                    </p>
                    <p className="mt-0.5 text-[11px] text-[var(--c-muted)]">
                      {vi ? 'Phát tiếng ting nhẹ khi tải hoặc xuất xong.' : 'Play a gentle chime when a task completes.'}
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={handleToggleSound}
                    className={`shrink-0 cursor-pointer rounded-lg border px-2.5 py-1 font-mono text-[11px] font-semibold transition ${
                      prefs.soundEnabled
                        ? 'border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] text-[var(--c-ok-text)]'
                        : 'border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text-2)] hover:border-[var(--c-accent-border)]'
                    }`}
                  >
                    {prefs.soundEnabled ? 'ON' : 'OFF'}
                  </button>
                </div>
              </div>
            )}
          </div>
        </>
      )}
    </div>
  )
}
