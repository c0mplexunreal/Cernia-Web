import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react'
import { createPlanRequest, fetchAuthMe, fetchMyPlanRequests, fetchPlanCatalog } from '../api'
import {
  ApiError,
  type AuthMeResponse,
  type PlanCatalogResponse,
  type PlanRequestStatus,
  type PlanRequestView,
  type UiLang,
} from '../types'

interface UpgradeModalProps {
  open: boolean
  initialTab?: 'donation' | 'premium'
  lang: UiLang
  auth: AuthMeResponse | null
  onClose: () => void
  onOpenAuth: () => void
  onPlanActivated?: () => void
}

type AuthMeWithExpiry = AuthMeResponse & { plan_expires_at?: string | null }

function authExpiryMs(me: AuthMeResponse | null): number | null {
  const raw = (me as AuthMeWithExpiry | null)?.plan_expires_at
  if (!raw) return null
  const ms = Date.parse(raw)
  return Number.isFinite(ms) ? ms : null
}

export function UpgradeModal({
  open,
  initialTab = 'donation',
  lang,
  auth,
  onClose,
  onOpenAuth,
  onPlanActivated,
}: UpgradeModalProps) {
  const vi = lang === 'vi'
  const authenticated = Boolean(auth?.authenticated)
  const [catalog, setCatalog] = useState<PlanCatalogResponse | null>(null)
  const [requests, setRequests] = useState<PlanRequestView[]>([])
  const [loading, setLoading] = useState(false)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [tier, setTier] = useState<'donation' | 'premium'>('donation')
  const [amountNote, setAmountNote] = useState('')
  const [transferNote, setTransferNote] = useState('')
  const [submitting, setSubmitting] = useState(false)
  const [formError, setFormError] = useState<string | null>(null)
  const [formOk, setFormOk] = useState<string | null>(null)
  const [copied, setCopied] = useState<'account' | 'code' | 'amount' | null>(null)
  const [activated, setActivated] = useState(false)
  const authRef = useRef(auth)
  authRef.current = auth
  const onPlanActivatedRef = useRef(onPlanActivated)
  onPlanActivatedRef.current = onPlanActivated
  const pollSnapshotRef = useRef<{ plan: string; expiresAt: number | null } | null>(null)
  const reloadTimerRef = useRef<number | null>(null)

  useEffect(() => {
    if (open) setTier(initialTab)
  }, [open, initialTab])

  useEffect(() => {
    if (!open) return
    setActivated(false)
  }, [open])

  const load = useCallback(async () => {
    setLoading(true)
    setLoadError(null)
    try {
      const cat = await fetchPlanCatalog()
      setCatalog(cat)
      if (authenticated) {
        const mine = await fetchMyPlanRequests()
        setRequests(mine.requests)
      } else {
        setRequests([])
      }
    } catch (err) {
      setLoadError(
        err instanceof ApiError
          ? err.message
          : vi
            ? 'Không thể tải thông tin nâng cấp lúc này.'
            : 'Could not load upgrade details right now.',
      )
    } finally {
      setLoading(false)
    }
  }, [authenticated, vi])

  useEffect(() => {
    if (!open) return
    setFormError(null)
    setFormOk(null)
    void load()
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
  }, [open, onClose, load])

  useEffect(() => {
    if (!open || !authenticated || !catalog || activated) return
    const p = catalog.payment
    const ready = Boolean(
      catalog.enabled &&
        p.bank_name.trim() &&
        p.account_number.trim() &&
        p.account_holder.trim() &&
        catalog.transfer_code,
    )
    if (!ready) return
    pollSnapshotRef.current = {
      plan: authRef.current?.plan ?? '',
      expiresAt: authExpiryMs(authRef.current),
    }
    const timer = window.setInterval(() => {
      void (async () => {
        try {
          const me = await fetchAuthMe()
          if (!me.authenticated) return
          const snapshot = pollSnapshotRef.current
          if (!snapshot) return
          const nextExpiry = authExpiryMs(me)
          const upgraded =
            me.plan !== snapshot.plan ||
            (snapshot.expiresAt !== null &&
              nextExpiry !== null &&
              nextExpiry > snapshot.expiresAt)
          if (!upgraded) return
          pollSnapshotRef.current = null
          window.clearInterval(timer)
          setActivated(true)
          if (onPlanActivatedRef.current) {
            onPlanActivatedRef.current()
          } else {
            reloadTimerRef.current = window.setTimeout(() => window.location.reload(), 3000)
          }
        } catch {
          // Keep polling; a transient /api/auth/me failure must not stop confirmation.
        }
      })()
    }, 5000)
    return () => {
      window.clearInterval(timer)
      pollSnapshotRef.current = null
    }
  }, [open, authenticated, catalog, activated])

  useEffect(
    () => () => {
      if (reloadTimerRef.current !== null) window.clearTimeout(reloadTimerRef.current)
    },
    [],
  )

  if (!open) return null

  const handleCopy = async (text: string, which: 'account' | 'code' | 'amount') => {
    try {
      await navigator.clipboard.writeText(text)
      setCopied(which)
      window.setTimeout(() => setCopied(null), 1500)
    } catch {
      // clipboard unavailable
    }
  }

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault()
    if (!catalog?.enabled || submitting) return
    const amount = amountNote.trim()
    if (!amount) {
      setFormError(vi ? 'Vui lòng nhập số tiền đã chuyển.' : 'Please enter the transferred amount.')
      return
    }
    setSubmitting(true)
    setFormError(null)
    setFormOk(null)
    try {
      await createPlanRequest({
        target_tier: tier,
        amount_note: amount,
        transfer_note: transferNote.trim(),
      })
      setAmountNote('')
      setTransferNote('')
      setFormOk(vi ? 'Đã gửi xác nhận, vui lòng chờ admin duyệt.' : 'Confirmation sent. Please wait for admin approval.')
      const mine = await fetchMyPlanRequests()
      setRequests(mine.requests)
    } catch (err) {
      setFormError(
        err instanceof ApiError
          ? err.message
          : vi
            ? 'Không thể gửi xác nhận lúc này.'
            : 'Could not send confirmation right now.',
      )
    } finally {
      setSubmitting(false)
    }
  }

  const statusLabel = (status: PlanRequestStatus) => {
    if (status === 'approved') return vi ? 'Đã duyệt' : 'Approved'
    if (status === 'rejected') return vi ? 'Từ chối' : 'Rejected'
    return vi ? 'Chờ duyệt' : 'Pending'
  }

  const statusClass = (status: PlanRequestStatus) => {
    if (status === 'approved') return 'bg-[var(--c-ok-soft)] text-[var(--c-ok-text)]'
    if (status === 'rejected') return 'bg-[var(--c-danger-soft)] text-[var(--c-danger-text)]'
    return 'bg-[var(--c-warn-soft)] text-[var(--c-warn-text)]'
  }

  const payment = catalog?.payment
  const hasBankInfo = Boolean(
    catalog?.enabled &&
      payment?.bank_name.trim() &&
      payment?.account_number.trim() &&
      payment?.account_holder.trim(),
  )
  const selectedTier = catalog?.tiers[tier]
  const qrUrl = (() => {
    if (!payment) return ''
    if (payment.qr_image_url.trim()) return payment.qr_image_url.trim()
    if (!payment.bank_name.trim() || !payment.account_number.trim()) return ''
    const params = new URLSearchParams({
      acc: payment.account_number.trim(),
      bank: payment.bank_name.trim(),
    })
    if (selectedTier && selectedTier.amount_vnd > 0) params.set('amount', String(selectedTier.amount_vnd))
    if (catalog?.transfer_code) params.set('des', catalog.transfer_code)
    return `https://qr.sepay.vn/img?${params.toString()}`
  })()
  const autoApproveReady = Boolean(
    authenticated &&
      hasBankInfo &&
      catalog?.transfer_code,
  )
  const formatSizeMb = (mb: number) => {
    if (mb >= 1024) {
      const gb = mb / 1024
      return Number.isInteger(gb) ? `${gb} GB` : `${gb.toFixed(1)} GB`
    }
    return `${mb} MB`
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="upgrade-modal-title"
      className="fixed inset-0 z-[70] flex items-center justify-center p-3 sm:p-4"
    >
      <div aria-hidden="true" onClick={onClose} className="fixed inset-0 bg-black/70" />
      <div className="cryo-popover relative z-10 flex max-h-[calc(100dvh-1.5rem)] w-full max-w-lg flex-col overflow-hidden rounded-2xl">
        <div className="flex shrink-0 items-start justify-between gap-3 border-b border-[var(--c-border)] px-4 py-3.5 sm:px-5">
          <div>
            <h2 id="upgrade-modal-title" className="font-display text-lg font-bold text-[var(--c-text)]">
              {vi ? 'Ủng hộ / Nâng cấp' : 'Support / Upgrade'}
            </h2>
            <p className="mt-0.5 text-xs text-[var(--c-muted)]">
              {vi
                ? 'Chuyển khoản đúng mã nội dung để duyệt tự động qua SePay (hỗ trợ duyệt thủ công nếu quên ghi mã).'
                : 'Transfer with the exact code for automatic SePay approval (manual fallback if you forgot the code).'}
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
          {loading && (
            <p className="text-xs text-[var(--c-muted)]">
              {vi ? 'Đang tải thông tin...' : 'Loading details...'}
            </p>
          )}
          {loadError && (
            <div className="space-y-2">
              <p className="rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-3 py-2 text-xs text-[var(--c-danger-text)]">
                {loadError}
              </p>
              <button
                type="button"
                onClick={() => void load()}
                className="cursor-pointer rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2.5 py-1 font-mono text-[10px] font-semibold text-[var(--c-text-2)] hover:text-[var(--c-text)]"
              >
                {vi ? 'Thử lại' : 'Retry'}
              </button>
            </div>
          )}

          {catalog && (
            <>
              {!hasBankInfo && (
                <p className="rounded-lg border border-[var(--c-warn-border)] bg-[var(--c-warn-soft)] px-3 py-2 text-xs text-[var(--c-warn-text)]">
                  {vi
                    ? 'Thông tin chuyển khoản đang được cập nhật, vui lòng quay lại sau.'
                    : 'Transfer details are being updated, please check back later.'}
                </p>
              )}
              {activated && (
                <p className="rounded-lg border border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] px-3 py-2 text-xs text-[var(--c-ok-text)]">
                  {vi
                    ? 'Đã nhận thanh toán - Gói đã được kích hoạt tự động'
                    : 'Payment received - your plan was activated automatically'}
                </p>
              )}

              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                {(['donation', 'premium'] as const).map((key) => {
                  const t = catalog.tiers[key]
                  return (
                    <button
                      key={key}
                      type="button"
                      onClick={() => setTier(key)}
                      disabled={!catalog.enabled}
                      className={`rounded-xl border p-3 text-left disabled:cursor-not-allowed disabled:opacity-60 ${
                        tier === key && catalog.enabled
                          ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)]'
                          : 'border-[var(--c-border)] bg-[var(--c-surface-2)]'
                      }`}
                    >
                      <p className="text-sm font-semibold text-[var(--c-text)]">
                        {key === 'donation' ? 'Donation' : 'Pro'}
                      </p>
                      <p className="mt-1 text-[11px] font-semibold text-[var(--c-text-2)]">
                        {t.price_display} ·{' '}
                        {vi ? `${t.duration_days} ngày` : `${t.duration_days} days`} ·{' '}
                        {vi ? `Download ${formatSizeMb(t.max_download_mb)}` : `Download ${formatSizeMb(t.max_download_mb)}`}
                      </p>
                      <ul className="mt-2 space-y-0.5 font-mono text-[10px] text-[var(--c-text-2)]">
                        <li>
                          {vi ? 'Lượt tải' : 'Downloads'}: {t.daily_downloads}/{vi ? 'ngày' : 'day'}
                        </li>
                        <li>
                          {vi ? 'Dung lượng download' : 'Max download'}: {formatSizeMb(t.max_download_mb)}
                        </li>
                        <li>
                          {vi ? 'Nén / Đổi' : 'Compress / Convert'}: {t.daily_process}/{vi ? 'ngày' : 'day'}
                        </li>
                        <li>
                          {vi ? 'Dung lượng upload' : 'Max upload'}: {formatSizeMb(t.max_upload_mb)}
                        </li>
                      </ul>
                    </button>
                  )
                })}
              </div>

              {hasBankInfo && payment && selectedTier && (
                <div className="space-y-2 rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)] p-3 text-xs">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[var(--c-muted)]">{vi ? 'Ngân hàng' : 'Bank'}</span>
                    <span className="text-right font-semibold text-[var(--c-text)]">
                      {payment.bank_name || '—'}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[var(--c-muted)]">{vi ? 'Số tài khoản' : 'Account number'}</span>
                    <span className="flex items-center gap-2 font-mono font-semibold text-[var(--c-text)]">
                      {payment.account_number || '—'}
                      {payment.account_number && (
                        <button
                          type="button"
                          onClick={() => void handleCopy(payment.account_number, 'account')}
                          className="cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--c-text-2)] hover:text-[var(--c-text)]"
                        >
                          {copied === 'account' ? (vi ? 'Đã copy' : 'Copied') : vi ? 'Copy' : 'Copy'}
                        </button>
                      )}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[var(--c-muted)]">{vi ? 'Chủ tài khoản' : 'Account holder'}</span>
                    <span className="text-right font-semibold text-[var(--c-text)]">
                      {payment.account_holder || '—'}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[var(--c-muted)]">{vi ? 'Số tiền' : 'Amount'}</span>
                    <span className="flex items-center gap-2 font-mono font-semibold text-[var(--c-text)]">
                      {selectedTier.price_display}
                      {selectedTier.amount_vnd > 0 && (
                        <button
                          type="button"
                          onClick={() => void handleCopy(String(selectedTier.amount_vnd), 'amount')}
                          className="cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--c-text-2)] hover:text-[var(--c-text)]"
                        >
                          {copied === 'amount' ? (vi ? 'Đã copy' : 'Copied') : vi ? 'Copy' : 'Copy'}
                        </button>
                      )}
                    </span>
                  </div>
                  {authenticated ? (
                    <>
                      {qrUrl && (
                        <div className="pt-1">
                          <p className="mb-1.5 text-[var(--c-muted)]">QR</p>
                          <img
                            src={qrUrl}
                            alt={vi ? 'Mã QR chuyển khoản' : 'Bank transfer QR'}
                            className="mx-auto max-h-56 w-auto rounded-lg border border-[var(--c-border)] bg-white p-1"
                          />
                        </div>
                      )}
                      <div className="space-y-1.5 border-t border-[var(--c-border)] pt-2">
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-[var(--c-muted)]">
                            {vi ? 'Nội dung chuyển khoản (bắt buộc)' : 'Transfer note (required)'}
                          </span>
                          <span className="flex items-center gap-2 font-mono font-semibold text-[var(--c-accent-text)]">
                            {catalog.transfer_code || '—'}
                            {catalog.transfer_code && (
                              <button
                                type="button"
                                onClick={() => void handleCopy(catalog.transfer_code ?? '', 'code')}
                                className="cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--c-text-2)] hover:text-[var(--c-text)]"
                              >
                                {copied === 'code' ? (vi ? 'Đã copy' : 'Copied') : vi ? 'Copy' : 'Copy'}
                              </button>
                            )}
                          </span>
                        </div>
                        <p className="text-[11px] text-[var(--c-muted)]">
                          {vi
                            ? 'Bắt buộc ghi đúng mã trên để SePay tự động cộng gói sau vài giây. Nếu quên ghi mã, gửi xác nhận thủ công bên dưới.'
                            : 'Include the exact code above so SePay activates your plan automatically within seconds. If you forgot it, submit manual confirmation below.'}
                        </p>
                      </div>
                    </>
                  ) : (
                    <div className="space-y-2 border-t border-[var(--c-border)] pt-2">
                      <p className="text-[11px] text-[var(--c-muted)]">
                        {vi
                          ? 'Đăng nhập trước để nhận mã chuyển khoản riêng và ảnh QR tự động duyệt.'
                          : 'Sign in first to get your personal transfer code and auto-approval QR.'}
                      </p>
                      <button
                        type="button"
                        onClick={onOpenAuth}
                        className="cryo-btn-primary min-h-[44px] w-full cursor-pointer rounded-xl px-4 text-sm font-semibold sm:h-10"
                      >
                        {vi ? 'Đăng nhập' : 'Sign in'}
                      </button>
                    </div>
                  )}
                  {autoApproveReady && !activated && (
                    <p className="border-t border-[var(--c-border)] pt-2 text-[11px] text-[var(--c-muted)]">
                      {vi
                        ? 'Đang chờ hệ thống tự xác nhận giao dịch sau khi chuyển khoản...'
                        : 'Waiting for automatic payment confirmation after transfer...'}
                    </p>
                  )}
                </div>
              )}

              {!authenticated ? (
                <button
                  type="button"
                  onClick={onOpenAuth}
                  className="cryo-btn-primary min-h-[44px] w-full cursor-pointer rounded-xl px-4 text-sm font-semibold sm:h-10"
                >
                  {vi ? 'Đăng nhập để gửi xác nhận' : 'Sign in to send confirmation'}
                </button>
              ) : (
                <details className="rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)]">
                  <summary className="cursor-pointer px-3 py-2 text-xs font-semibold text-[var(--c-text-2)]">
                    {vi
                      ? 'Chuyển hơn 2 phút chưa tự kích hoạt? Gửi yêu cầu duyệt tay'
                      : 'Transferred over 2 minutes ago and not activated? Send a manual request'}
                  </summary>
                  <form onSubmit={handleSubmit} className="space-y-2 border-t border-[var(--c-border)] p-3">
                  <div className="grid grid-cols-2 gap-2">
                    {(['donation', 'premium'] as const).map((key) => (
                      <button
                        key={key}
                        type="button"
                        onClick={() => setTier(key)}
                        disabled={!catalog.enabled}
                        className={`cursor-pointer rounded-lg border px-3 py-2 text-xs font-semibold transition disabled:cursor-not-allowed disabled:opacity-50 ${
                          tier === key
                            ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                            : 'border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-text-2)]'
                        }`}
                      >
                        {key === 'donation' ? 'Donation' : 'Pro'}
                      </button>
                    ))}
                  </div>
                  <label className="block space-y-1">
                    <span className="block font-mono text-[10px] uppercase tracking-wider text-[var(--c-muted)]">
                      {vi ? 'Số tiền đã chuyển' : 'Transferred amount'}
                    </span>
                    <input
                      value={amountNote}
                      onChange={(e) => setAmountNote(e.target.value)}
                      maxLength={80}
                      disabled={!catalog.enabled}
                      placeholder={vi ? 'Ví dụ: 50.000đ' : 'e.g. 50,000'}
                      className="w-full rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] px-3 py-2 text-sm text-[var(--c-text)] outline-none focus:border-[var(--c-accent-border)] disabled:opacity-50"
                    />
                  </label>
                  <label className="block space-y-1">
                    <span className="block font-mono text-[10px] uppercase tracking-wider text-[var(--c-muted)]">
                      {vi ? 'Ghi chú chuyển khoản' : 'Transfer note (optional)'}
                    </span>
                    <input
                      value={transferNote}
                      onChange={(e) => setTransferNote(e.target.value)}
                      maxLength={200}
                      disabled={!catalog.enabled}
                      placeholder={vi ? 'Tùy chọn' : 'Optional'}
                      className="w-full rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] px-3 py-2 text-sm text-[var(--c-text)] outline-none focus:border-[var(--c-accent-border)] disabled:opacity-50"
                    />
                  </label>
                  {formError && (
                    <p className="rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-3 py-2 text-xs text-[var(--c-danger-text)]">
                      {formError}
                    </p>
                  )}
                  {formOk && (
                    <p className="rounded-lg border border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] px-3 py-2 text-xs text-[var(--c-ok-text)]">
                      {formOk}
                    </p>
                  )}
                  <button
                    type="submit"
                    disabled={!hasBankInfo || submitting || !amountNote.trim()}
                    className="cryo-btn-primary min-h-[44px] w-full cursor-pointer rounded-xl px-4 text-sm font-semibold disabled:cursor-not-allowed disabled:opacity-50 sm:h-10"
                  >
                    {submitting
                      ? vi
                        ? 'Đang gửi...'
                        : 'Sending...'
                      : vi
                        ? 'Đã chuyển - Gửi duyệt'
                        : 'Transferred - Send for approval'}
                  </button>
                  </form>
                </details>
              )}

              {authenticated && requests.length > 0 && (
                <div className="overflow-hidden rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)]">
                  <p className="border-b border-[var(--c-border)] px-3 py-2 font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                    {vi ? 'Yêu cầu của bạn' : 'Your requests'}
                  </p>
                  {requests.map((req) => (
                    <div
                      key={req.request_id}
                      className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--c-border)] px-3 py-2 text-[11px] last:border-b-0"
                    >
                      <div className="min-w-0">
                        <p className="font-semibold text-[var(--c-text)]">
                          {req.target_tier === 'premium' ? 'Pro' : 'Donation'} · {req.amount_note}
                        </p>
                        <p className="font-mono text-[10px] text-[var(--c-muted)]">
                          {new Date(req.created_at).toLocaleString()}
                        </p>
                        {req.admin_note && (
                          <p className="text-[10px] text-[var(--c-muted)]">{req.admin_note}</p>
                        )}
                      </div>
                      <span
                        className={`shrink-0 rounded px-1.5 py-0.5 font-mono text-[10px] font-semibold ${statusClass(req.status)}`}
                      >
                        {statusLabel(req.status)}
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  )
}
