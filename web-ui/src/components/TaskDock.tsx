import { useState } from 'react'
import { formatBytes } from '../api'
import { getTaskKindBadge } from '../notifications'
import type { TrackedJob, UiLang } from '../types'

interface TaskDockProps {
  lang: UiLang
  jobs: TrackedJob[]
  focusedToken: string | null
  isFocusedActive: boolean
  onFocusJob: (token: string) => void
  onDismissJob: (token: string) => void
}

export function TaskDock({
  lang,
  jobs,
  focusedToken,
  isFocusedActive,
  onFocusJob,
  onDismissJob,
}: TaskDockProps) {
  const [collapsed, setCollapsed] = useState(false)
  const vi = lang === 'vi'

  const visibleJobs = jobs.filter((job) => {
    if (job.dismissed_from_dock) return false
    const isCurrentlyShownOnStage = isFocusedActive && focusedToken === job.token
    if (isCurrentlyShownOnStage && jobs.filter((j) => j.status === 'queued' || j.status === 'processing').length <= 1) {
      return false
    }
    return true
  })

  if (visibleJobs.length === 0) return null

  const runningJobs = visibleJobs.filter((j) => j.status === 'queued' || j.status === 'processing')
  const avgProgress =
    runningJobs.length > 0
      ? Math.round(runningJobs.reduce((acc, j) => acc + (j.progress || 0), 0) / runningJobs.length)
      : 100

  const headerTitle =
    runningJobs.length > 0
      ? vi
        ? `${runningJobs.length} tác vụ đang chạy`
        : `${runningJobs.length} ${runningJobs.length === 1 ? 'task' : 'tasks'} running`
      : vi
        ? `${visibleJobs.length} tác vụ vừa xong`
        : `${visibleJobs.length} finished`

  return (
    <aside
      aria-label={vi ? 'Tiến độ chạy ngầm' : 'Background tasks'}
      className="fixed right-3 bottom-3 z-40 w-[min(21rem,calc(100vw-1.5rem))] sm:right-5 sm:bottom-5"
    >
      <div className="cryo-popover overflow-hidden rounded-xl">
        <button
          type="button"
          onClick={() => setCollapsed((c) => !c)}
          className="flex w-full cursor-pointer items-center justify-between gap-2 px-3 py-2.5 text-left transition hover:bg-[var(--c-surface-2)]/60"
        >
          <div className="flex min-w-0 items-center gap-2">
            {runningJobs.length > 0 ? (
              <span className="relative flex h-2 w-2 shrink-0">
                <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-[var(--c-accent)] opacity-75" />
                <span className="relative inline-flex h-2 w-2 rounded-full bg-[var(--c-accent)]" />
              </span>
            ) : (
              <span className="h-2 w-2 shrink-0 rounded-full bg-[var(--c-ok-text)]" />
            )}
            <span className="truncate font-display text-xs font-semibold text-[var(--c-text)]">
              {headerTitle}
            </span>
          </div>

          <div className="flex shrink-0 items-center gap-2">
            {runningJobs.length > 0 && (
              <span className="rounded bg-[var(--c-accent-soft)] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--c-accent-text)]">
                {avgProgress}%
              </span>
            )}
            <svg
              className={`h-3.5 w-3.5 text-[var(--c-muted)] transition-transform duration-200 ${
                collapsed ? 'rotate-180' : ''
              }`}
              fill="none"
              viewBox="0 0 24 24"
              stroke="currentColor"
              aria-hidden="true"
            >
              <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M19 9l-7 7-7-7" />
            </svg>
          </div>
        </button>

        {!collapsed && (
          <div className="max-h-64 space-y-1.5 overflow-y-auto border-t border-[var(--c-border)] p-2">
            {visibleJobs.map((job) => {
              const isRunning = job.status === 'queued' || job.status === 'processing'
              const isDone = job.status === 'done'
              const isFailed = job.status === 'failed'

              return (
                <div
                  key={job.token}
                  className="cryo-recessed rounded-lg px-2.5 py-2 transition hover:border-[var(--c-border-strong)]"
                >
                  <div className="flex items-start justify-between gap-2">
                    <button
                      type="button"
                      onClick={() => onFocusJob(job.token)}
                      className="min-w-0 flex-1 cursor-pointer text-left"
                    >
                      <div className="flex items-center gap-1.5">
                        <span className="rounded border border-[var(--c-border)] bg-[var(--c-surface)] px-1.5 py-0.2 font-mono text-[9px] font-semibold uppercase tracking-wider text-[var(--c-accent-text)]">
                          {getTaskKindBadge(job.kind, lang)}
                        </span>
                        {isRunning && (
                          <span className="font-mono text-[10px] font-semibold text-[var(--c-text)]">
                            {job.progress}%
                          </span>
                        )}
                        {isDone && (
                          <span className="font-mono text-[10px] font-semibold text-[var(--c-ok-text)]">
                            {vi ? 'Xong' : 'Done'}
                          </span>
                        )}
                        {isFailed && (
                          <span className="font-mono text-[10px] font-semibold text-[var(--c-danger-text)]">
                            {vi ? 'Lỗi' : 'Failed'}
                          </span>
                        )}
                      </div>
                      <p
                        className="mt-1 truncate text-xs font-medium text-[var(--c-text)]"
                        title={job.filename || job.label}
                      >
                        {job.filename || job.label}
                      </p>
                    </button>

                    {!isRunning && (
                      <button
                        type="button"
                        onClick={() => onDismissJob(job.token)}
                        title={vi ? 'Ẩn khỏi dock' : 'Dismiss'}
                        aria-label={vi ? 'Ẩn khỏi dock' : 'Dismiss'}
                        className="shrink-0 cursor-pointer rounded p-0.5 text-[var(--c-muted)] transition hover:text-[var(--c-text)]"
                      >
                        <svg className="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                          <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M6 18L18 6M6 6l12 12" />
                        </svg>
                      </button>
                    )}
                  </div>

                  {isRunning && (
                    <div className="mt-1.5 space-y-1">
                      <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--c-surface)]">
                        <div
                          className="h-full rounded-full bg-gradient-to-r from-[var(--c-primary)] to-[var(--c-accent)] transition-all duration-300"
                          style={{ width: `${Math.max(6, job.progress)}%` }}
                        />
                      </div>
                      <p className="truncate text-[10px] text-[var(--c-muted)]">{job.message}</p>
                    </div>
                  )}

                  {isDone && (
                    <div className="mt-1.5 flex items-center justify-between gap-2">
                      <span className="font-mono text-[10px] text-[var(--c-muted)]">
                        {job.output_bytes !== null ? formatBytes(job.output_bytes) : 'Ready'}
                      </span>
                      <div className="flex items-center gap-1">
                        {job.download_url ? (
                          <a
                            href={job.download_url}
                            download={job.filename || undefined}
                            className="rounded bg-[var(--c-primary)] px-2 py-0.5 text-[10px] font-semibold text-white transition hover:bg-[var(--c-primary-hover)]"
                          >
                            {vi ? 'Tải' : 'Save'}
                          </a>
                        ) : (
                          <button
                            type="button"
                            onClick={() => onFocusJob(job.token)}
                            className="cursor-pointer rounded bg-[var(--c-primary)] px-2 py-0.5 text-[10px] font-semibold text-white transition hover:bg-[var(--c-primary-hover)]"
                          >
                            {vi ? 'Xem' : 'View'}
                          </button>
                        )}
                      </div>
                    </div>
                  )}

                  {isFailed && (
                    <p className="mt-1 line-clamp-2 text-[10px] text-[var(--c-danger-text)]">
                      {job.message}
                    </p>
                  )}
                </div>
              )
            })}
          </div>
        )}
      </div>
    </aside>
  )
}
