import { useEffect, useState } from 'react'
import { logoutAuth, unlinkOAuthProvider } from '../api'
import { resolveApiUrl } from '../apiClient'
import { ApiError, type AuthMeResponse, type UiLang } from '../types'

export interface AuthNotice {
  kind: 'ok' | 'err'
  text: string
}

interface AuthModalProps {
  open: boolean
  lang: UiLang
  auth: AuthMeResponse | null
  notice?: AuthNotice | null
  onClose: () => void
  onAuthChanged: () => Promise<void> | void
  onOpenUpgrade?: () => void
}

function GoogleIcon() {
  return (
    <svg className="h-4 w-4 shrink-0" viewBox="0 0 24 24" aria-hidden="true">
      <path fill="#4285F4" d="M23.49 12.27c0-.79-.07-1.55-.2-2.27H12v4.3h6.45a5.52 5.52 0 0 1-2.39 3.62v3h3.87c2.26-2.08 3.56-5.15 3.56-8.65z" />
      <path fill="#34A853" d="M12 24c3.24 0 5.95-1.07 7.93-2.9l-3.87-3c-1.07.72-2.44 1.15-4.06 1.15-3.12 0-5.77-2.11-6.71-4.95H1.29v3.1A12 12 0 0 0 12 24z" />
      <path fill="#FBBC05" d="M5.29 14.3a7.2 7.2 0 0 1 0-4.6V6.6H1.29a12 12 0 0 0 0 10.8l4-3.1z" />
      <path fill="#EA4335" d="M12 4.75c1.76 0 3.34.61 4.58 1.8l3.44-3.44C17.95 1.19 15.24 0 12 0A12 12 0 0 0 1.29 6.6l4 3.1C6.23 6.86 8.88 4.75 12 4.75z" />
    </svg>
  )
}

function DiscordIcon() {
  return (
    <svg className="h-4 w-4 shrink-0 text-[#5865F2]" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      <path d="M20.32 4.37a19.8 19.8 0 0 0-4.89-1.52.07.07 0 0 0-.08.04c-.21.38-.45.87-.61 1.25a18.27 18.27 0 0 0-5.48 0 12.64 12.64 0 0 0-.62-1.25.08.08 0 0 0-.08-.04A19.74 19.74 0 0 0 3.67 4.37a.07.07 0 0 0-.03.03C.53 9.05-.32 13.58.1 18.06a.08.08 0 0 0 .03.06 19.9 19.9 0 0 0 5.99 3.03.08.08 0 0 0 .08-.03c.46-.63.87-1.3 1.22-2a.08.08 0 0 0-.04-.11 13.1 13.1 0 0 1-1.87-.9.08.08 0 0 1-.01-.13c.13-.09.25-.19.37-.29a.07.07 0 0 1 .08-.01c3.93 1.79 8.18 1.79 12.06 0a.07.07 0 0 1 .08.01c.12.1.25.2.37.29a.08.08 0 0 1-.01.13c-.6.35-1.22.65-1.87.9a.08.08 0 0 0-.04.11c.36.7.77 1.37 1.22 2a.08.08 0 0 0 .08.03 19.84 19.84 0 0 0 6-3.03.08.08 0 0 0 .03-.06c.5-5.18-.84-9.68-3.55-13.66a.06.06 0 0 0-.03-.03zM8.02 15.33c-1.18 0-2.16-1.08-2.16-2.42 0-1.33.96-2.42 2.16-2.42 1.21 0 2.18 1.1 2.16 2.42 0 1.34-.96 2.42-2.16 2.42zm7.97 0c-1.18 0-2.16-1.08-2.16-2.42 0-1.33.96-2.42 2.16-2.42 1.21 0 2.18 1.1 2.16 2.42 0 1.34-.95 2.42-2.16 2.42z" />
    </svg>
  )
}

export function AuthModal({
  open,
  lang,
  auth,
  notice,
  onClose,
  onAuthChanged,
  onOpenUpgrade,
}: AuthModalProps) {
  const vi = lang === 'vi'
  const [submitting, setSubmitting] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!open) return
    setError(null)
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

  const authenticated = Boolean(auth?.authenticated)
  const providers = auth?.providers ?? { discord: false, google: false }
  const linked = auth?.linked ?? { discord: false, google: false }
  const linkedCount = Number(linked.discord) + Number(linked.google)

  const handleLogout = async () => {
    if (submitting) return
    setError(null)
    setSubmitting(true)
    try {
      await logoutAuth()
      await onAuthChanged()
      onClose()
    } catch (err: unknown) {
      setError(
        err instanceof ApiError
          ? err.message
          : vi
            ? 'Không thể đăng xuất lúc này.'
            : 'Could not sign out right now.',
      )
    } finally {
      setSubmitting(false)
    }
  }

  const handleUnlink = async (provider: 'discord' | 'google') => {
    if (submitting) return
    setError(null)
    setSubmitting(true)
    try {
      await unlinkOAuthProvider(provider)
      await onAuthChanged()
    } catch (err: unknown) {
      setError(
        err instanceof ApiError
          ? err.message
          : vi
            ? 'Không thể gỡ liên kết lúc này.'
            : 'Could not unlink right now.',
      )
    } finally {
      setSubmitting(false)
    }
  }

  const quota = auth?.quota

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="auth-modal-title"
      className="fixed inset-0 z-[70] flex items-center justify-center p-3 sm:p-4"
    >
      <div aria-hidden="true" onClick={onClose} className="fixed inset-0 bg-black/70" />
      <div className="cryo-popover relative z-10 flex max-h-[calc(100dvh-1.5rem)] w-full max-w-sm flex-col overflow-hidden rounded-2xl">
        <div className="flex shrink-0 items-start justify-between gap-3 border-b border-[var(--c-border)] px-4 py-3.5 sm:px-5">
          <div>
            <h2 id="auth-modal-title" className="font-display text-lg font-bold text-[var(--c-text)]">
              {authenticated ? (vi ? 'Tài khoản' : 'Account') : vi ? 'Đăng nhập' : 'Sign in'}
            </h2>
            <p className="mt-0.5 text-xs text-[var(--c-muted)]">
              {authenticated
                ? vi
                  ? 'Hạn mức của bạn trong ngày hôm nay.'
                  : 'Your daily limits.'
                : vi
                  ? 'Đăng nhập để mở khóa hạn mức cao hơn.'
                  : 'Sign in to unlock higher limits.'}
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={vi ? 'Đóng' : 'Close'}
            className="flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-text-2)] hover:border-[var(--c-accent-border)]"
          >
            <svg className="h-4 w-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
              <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M6 18L18 6M6 6l12 12" />
            </svg>
          </button>
        </div>

        <div className="min-h-0 flex-1 space-y-4 overflow-y-auto overscroll-contain px-4 py-4 sm:px-5">
          {notice && (
            <p
              className={`rounded-lg border px-3 py-2 text-xs ${
                notice.kind === 'ok'
                  ? 'border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] text-[var(--c-ok-text)]'
                  : 'border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] text-[var(--c-danger-text)]'
              }`}
            >
              {notice.text}
            </p>
          )}

          {authenticated && auth ? (
            <>
              <div className="space-y-1">
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate text-sm font-semibold text-[var(--c-text)]">{auth.name}</span>
                  <span className="shrink-0 rounded-md border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] px-2 py-0.5 font-mono text-[10px] font-semibold text-[var(--c-accent-text)]">
                    {auth.plan_label}
                  </span>
                </div>
                <p className="font-mono text-[11px] text-[var(--c-muted)]">{auth.uid_short}</p>
              </div>

              <div className="overflow-hidden rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)]">
                <div className="flex items-center justify-between border-b border-[var(--c-border)] px-3 py-2 text-xs">
                  <span className="text-[var(--c-text-2)]">Download</span>
                  <span className="font-mono font-semibold text-[var(--c-text)]">
                    {quota ? `${quota.download_used}/${quota.download_limit}` : '-'}
                  </span>
                </div>
                <div className="flex items-center justify-between px-3 py-2 text-xs">
                  <span className="text-[var(--c-text-2)]">
                    {vi ? 'Nén / Đổi định dạng' : 'Compress / Convert'}
                  </span>
                  <span className="font-mono font-semibold text-[var(--c-text)]">
                    {quota ? `${quota.process_used}/${quota.process_limit}` : '-'}
                  </span>
                </div>
              </div>

              {onOpenUpgrade && (
                <button
                  type="button"
                  onClick={onOpenUpgrade}
                  className="min-h-[44px] w-full cursor-pointer rounded-xl border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] px-4 text-sm font-semibold text-[var(--c-accent-text)] transition hover:brightness-110 sm:h-10"
                >
                  {vi ? 'Nâng cấp Pro' : 'Upgrade to Pro'}
                </button>
              )}

              <div className="overflow-hidden rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)]">
                <p className="border-b border-[var(--c-border)] px-3 py-2 font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                  {vi ? 'Tài khoản liên kết' : 'Linked accounts'}
                </p>
                {(['discord', 'google'] as const).map((provider) => {
                  const isLinked = linked[provider]
                  const enabled = providers[provider]
                  const label = provider === 'discord' ? 'Discord' : 'Google'
                  const lastMethod = isLinked && linkedCount <= 1
                  const actionClass =
                    'cursor-pointer rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] px-2.5 py-1 font-mono text-[10px] font-semibold text-[var(--c-text-2)] transition hover:border-[var(--c-accent-border)] hover:text-[var(--c-text)] disabled:cursor-not-allowed disabled:opacity-50'
                  return (
                    <div
                      key={provider}
                      className="flex items-center justify-between gap-2 border-b border-[var(--c-border)] px-3 py-2 last:border-b-0"
                    >
                      <div className="flex min-w-0 items-center gap-2">
                        {provider === 'discord' ? <DiscordIcon /> : <GoogleIcon />}
                        <span className="text-xs font-semibold text-[var(--c-text)]">{label}</span>
                        <span
                          className={`shrink-0 rounded px-1.5 py-0.5 font-mono text-[10px] font-semibold ${
                            isLinked
                              ? 'bg-[var(--c-ok-soft)] text-[var(--c-ok-text)]'
                              : 'bg-[var(--c-surface)] text-[var(--c-muted)]'
                          }`}
                        >
                          {isLinked ? (vi ? 'Đã liên kết' : 'Linked') : vi ? 'Chưa liên kết' : 'Not linked'}
                        </span>
                      </div>
                      {isLinked ? (
                        <button
                          type="button"
                          onClick={() => void handleUnlink(provider)}
                          disabled={submitting || lastMethod}
                          title={
                            lastMethod
                              ? vi
                                ? 'Không thể gỡ phương thức đăng nhập cuối cùng'
                                : 'Cannot unlink your only sign-in method'
                              : undefined
                          }
                          className={actionClass}
                        >
                          {vi ? 'Gỡ liên kết' : 'Unlink'}
                        </button>
                      ) : enabled ? (
                        <button
                          type="button"
                          onClick={() => {
                            window.location.href = resolveApiUrl(`/api/auth/${provider}/start?mode=link`)
                          }}
                          className={actionClass}
                        >
                          {vi ? 'Liên kết' : 'Link'}
                        </button>
                      ) : null}
                    </div>
                  )
                })}
              </div>

              {error && (
                <p className="rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-3 py-2 text-xs text-[var(--c-danger-text)]">
                  {error}
                </p>
              )}

              <button
                type="button"
                onClick={handleLogout}
                disabled={submitting}
                className="min-h-[44px] w-full cursor-pointer rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)] px-4 text-sm font-medium text-[var(--c-text-2)] transition hover:border-[var(--c-danger-border)] hover:text-[var(--c-danger-text)] disabled:opacity-50 sm:h-10"
              >
                {vi ? 'Đăng xuất' : 'Sign out'}
              </button>
            </>
          ) : (
            <>
              {providers.discord || providers.google ? (
                <div className="space-y-2">
                  {providers.discord && (
                    <button
                      type="button"
                      onClick={() => {
                        window.location.href = resolveApiUrl('/api/auth/discord/start')
                      }}
                      className="flex min-h-[44px] w-full cursor-pointer items-center justify-center gap-2 rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)] px-4 text-sm font-semibold text-[var(--c-text)] transition hover:border-[var(--c-accent-border)] sm:h-10"
                    >
                      <DiscordIcon />
                      <span>{vi ? 'Tiếp tục với Discord' : 'Continue with Discord'}</span>
                    </button>
                  )}
                  {providers.google && (
                    <button
                      type="button"
                      onClick={() => {
                        window.location.href = resolveApiUrl('/api/auth/google/start')
                      }}
                      className="flex min-h-[44px] w-full cursor-pointer items-center justify-center gap-2 rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)] px-4 text-sm font-semibold text-[var(--c-text)] transition hover:border-[var(--c-accent-border)] sm:h-10"
                    >
                      <GoogleIcon />
                      <span>{vi ? 'Tiếp tục với Google' : 'Continue with Google'}</span>
                    </button>
                  )}
                </div>
              ) : (
                <p className="rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] px-3 py-2 text-xs text-[var(--c-muted)]">
                  {vi ? 'Đăng nhập hiện đang tạm tắt.' : 'Sign-in is currently unavailable.'}
                </p>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  )
}
