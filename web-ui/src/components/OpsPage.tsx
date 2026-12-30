import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from 'react'
import { formatBytes } from '../api'
import { apiFetch, resolveApiUrl } from '../apiClient'
import type { OpsAccountView, PlanRequestView, UiLang } from '../types'

interface OpsEvent {
  ts: string
  level: string
  job_id: string
  message: string
}

interface OpsSample {
  ts_ms: number
  active: number
  queued: number
}

interface TmpArtifact {
  name: string
  bytes: number
  age_sec: number
  kind: string
}

interface OpsSnapshot {
  ts_ms: number
  uptime_sec: number
  active_jobs: number
  queued_jobs: number
  done_count: number
  failed_count: number
  fallback_count: number
  max_concurrent_jobs: number
  job_timeout_sec: number
  rss_mb: number | null
  tmp_bytes: number
  cookies_enabled: boolean
  tools: {
    ffmpeg: boolean
    ytdlp: boolean
    gallery_dl: boolean
    gifsicle: boolean
  }
  tool_paths: {
    ffmpeg: string | null
    ytdlp: string | null
    gallery_dl: string | null
    gifsicle: string | null
  }
  samples: OpsSample[]
  artifacts: TmpArtifact[]
  events: OpsEvent[]
}

interface PlanEntryView {
  id: string
  tier: string
  expires_at: string | null
  note: string
  updated_at: string
}

interface OpsAccountsResponse {
  accounts: OpsAccountView[]
  unassigned_plans: PlanEntryView[]
}

interface OpsRequestsResponse {
  requests: PlanRequestView[]
}

type AuthState = 'checking' | 'disabled' | 'login' | 'ready'
type LogFilter = 'ALL' | 'WARN' | 'ERROR'
type AccountFilter = 'ALL' | 'PAID' | 'FREE'
type RequestFilter = 'PENDING' | 'ALL'

const TMP_SOFT_CAP_BYTES = 6144 * 1024 * 1024

function formatUptime(sec: number): string {
  const h = Math.floor(sec / 3600)
  const m = Math.floor((sec % 3600) / 60)
  const s = sec % 60
  if (h > 0) return `${h}h ${m}m ${s}s`
  if (m > 0) return `${m}m ${s}s`
  return `${s}s`
}

function formatAge(sec: number): string {
  if (sec >= 3600) return `${(sec / 3600).toFixed(1)}h`
  if (sec >= 60) return `${Math.floor(sec / 60)}m ${sec % 60}s`
  return `${sec}s`
}

function requestStatusLabel(status: string, vi: boolean): string {
  if (status === 'approved') return vi ? 'Đã duyệt' : 'Approved'
  if (status === 'rejected') return vi ? 'Từ chối' : 'Rejected'
  return vi ? 'Chờ duyệt' : 'Pending'
}

function requestStatusClass(status: string): string {
  if (status === 'approved') return 'bg-[var(--c-ok-soft)] text-[var(--c-ok-text)]'
  if (status === 'rejected') return 'bg-[var(--c-danger-soft)] text-[var(--c-danger-text)]'
  return 'bg-[var(--c-warn-soft)] text-[var(--c-warn-text)]'
}

function planTierLabel(tier: string): string {
  if (tier === 'premium') return 'Pro'
  if (tier === 'donation') return 'Donation'
  if (tier === 'free') return 'Free'
  if (tier === 'developer') return 'Developer'
  return tier
}

function JobsAreaChart({ samples, maxConcurrent }: { samples: OpsSample[]; maxConcurrent: number }) {
  const w = 640
  const h = 150
  const padL = 28
  const padR = 10
  const padT = 12
  const padB = 22
  const iw = w - padL - padR
  const ih = h - padT - padB

  const maxY = Math.max(maxConcurrent, 2, ...samples.flatMap((s) => [s.active, s.queued]))
  const n = samples.length
  const xAt = (i: number) => (n <= 1 ? padL + iw : padL + (i / (n - 1)) * iw)
  const yAt = (v: number) => padT + ih - (Math.min(v, maxY) / maxY) * ih

  const linePath = (key: 'active' | 'queued') => {
    if (n === 0) return ''
    if (n === 1) return `M ${padL} ${yAt(samples[0][key])} L ${padL + iw} ${yAt(samples[0][key])}`
    return samples.map((s, i) => `${i === 0 ? 'M' : 'L'} ${xAt(i).toFixed(1)} ${yAt(s[key]).toFixed(1)}`).join(' ')
  }

  const areaPath = (key: 'active' | 'queued') => {
    const lp = linePath(key)
    if (!lp) return ''
    const base = padT + ih
    if (n === 1) return `${lp} L ${padL + iw} ${base} L ${padL} ${base} Z`
    return `${lp} L ${xAt(n - 1).toFixed(1)} ${base} L ${xAt(0).toFixed(1)} ${base} Z`
  }

  const gridTicks = [0, Math.round(maxY / 2), maxY]

  return (
    <svg viewBox={`0 0 ${w} ${h}`} className="h-[150px] w-full overflow-visible" role="img" aria-label="Active and queued jobs chart">
      {gridTicks.map((tv) => {
        const y = yAt(tv)
        return (
          <g key={tv}>
            <line x1={padL} y1={y} x2={w - padR} y2={y} stroke="var(--c-border)" strokeDasharray="3 3" />
            <text x={padL - 6} y={y + 3} textAnchor="end" fontSize="10" fill="var(--c-muted)" fontFamily="monospace">
              {tv}
            </text>
          </g>
        )
      })}
      <path d={areaPath('queued')} fill="rgba(245, 158, 11, 0.14)" />
      <path d={linePath('queued')} fill="none" stroke="#f59e0b" strokeWidth="1.75" />
      <path d={areaPath('active')} fill="rgba(56, 189, 248, 0.18)" />
      <path d={linePath('active')} fill="none" stroke="#38bdf8" strokeWidth="2" />
      <text x={padL} y={h - 4} fontSize="10" fill="var(--c-muted)" fontFamily="monospace">
        {n} samples (2s)
      </text>
      <text x={w - padR} y={h - 4} textAnchor="end" fontSize="10" fill="var(--c-muted)" fontFamily="monospace">
        max {maxY}
      </text>
    </svg>
  )
}

export function OpsPage({ lang, onBackStudio }: { lang: UiLang; onBackStudio: () => void }) {
  const vi = lang === 'vi'
  const [auth, setAuth] = useState<AuthState>('checking')
  const [token, setToken] = useState('')
  const [loginErr, setLoginErr] = useState('')
  const [submitting, setSubmitting] = useState(false)
  const [connected, setConnected] = useState(false)
  const [latencyMs, setLatencyMs] = useState<number | null>(null)
  const [snap, setSnap] = useState<OpsSnapshot | null>(null)
  const [filter, setFilter] = useState<LogFilter>('ALL')
  const [paused, setPaused] = useState(false)
  const [clearedAfterTs, setClearedAfterTs] = useState<number>(0)
  const [copied, setCopied] = useState(false)
  const [accounts, setAccounts] = useState<OpsAccountView[]>([])
  const [unassignedPlans, setUnassignedPlans] = useState<PlanEntryView[]>([])
  const [accountFilter, setAccountFilter] = useState<AccountFilter>('ALL')
  const [planType, setPlanType] = useState<'account' | 'discord' | 'google'>('account')
  const [planId, setPlanId] = useState('')
  const [planTier, setPlanTier] = useState('free')
  const [planDays, setPlanDays] = useState('30')
  const [planNote, setPlanNote] = useState('')
  const [planSearch, setPlanSearch] = useState('')
  const [planMsg, setPlanMsg] = useState('')
  const [planErr, setPlanErr] = useState('')
  const [planBusy, setPlanBusy] = useState(false)
  const [requests, setRequests] = useState<PlanRequestView[]>([])
  const [requestFilter, setRequestFilter] = useState<RequestFilter>('PENDING')
  const [requestMsg, setRequestMsg] = useState('')
  const [requestErr, setRequestErr] = useState('')
  const [requestBusy, setRequestBusy] = useState(false)
  const esRef = useRef<EventSource | null>(null)
  const logRef = useRef<HTMLDivElement | null>(null)

  const closeStream = useCallback(() => {
    if (esRef.current) {
      esRef.current.close()
      esRef.current = null
    }
    setConnected(false)
  }, [])

  const openStream = useCallback(() => {
    closeStream()
    const es = new EventSource(resolveApiUrl('/api/ops/stream'), { withCredentials: true })
    esRef.current = es
    es.onopen = () => setConnected(true)
    es.onmessage = (ev) => {
      try {
        const data = JSON.parse(ev.data) as OpsSnapshot
        const skew = Date.now() - data.ts_ms
        setLatencyMs(Math.max(0, Math.round(skew)))
        setSnap(data)
        setConnected(true)
      } catch {
        // ignore malformed chunk
      }
    }
    es.onerror = () => setConnected(false)
  }, [closeStream])

  const probeAuth = useCallback(async () => {
    try {
      const res = await apiFetch('/api/ops/stream', {
        method: 'GET',
        credentials: 'same-origin',
        headers: { Accept: 'text/event-stream' },
      })
      if (res.status === 404) {
        setAuth('disabled')
        return
      }
      if (res.status === 401) {
        setAuth('login')
        return
      }
      if (res.ok) {
        await res.body?.cancel().catch(() => undefined)
        setAuth('ready')
        openStream()
        return
      }
      setAuth('login')
    } catch {
      setAuth('login')
    }
  }, [openStream])

  useEffect(() => {
    void probeAuth()
    return () => closeStream()
  }, [probeAuth, closeStream])

  const handleLogin = async (e: FormEvent) => {
    e.preventDefault()
    if (!token.trim() || submitting) return
    setSubmitting(true)
    setLoginErr('')
    try {
      const res = await apiFetch('/api/ops/login', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ token: token.trim() }),
      })
      if (res.status === 404) {
        setAuth('disabled')
        return
      }
      if (!res.ok) {
        setLoginErr(vi ? 'Token không hợp lệ.' : 'Invalid token.')
        return
      }
      setToken('')
      setAuth('ready')
      openStream()
    } catch {
      setLoginErr(vi ? 'Không thể kết nối máy chủ.' : 'Could not reach server.')
    } finally {
      setSubmitting(false)
    }
  }

  const handleLogout = async () => {
    closeStream()
    await apiFetch('/api/ops/logout', { method: 'POST', credentials: 'same-origin' }).catch(() => undefined)
    setSnap(null)
    setLatencyMs(null)
    setAuth('login')
  }

  const loadAccounts = useCallback(async () => {
    try {
      const res = await apiFetch('/api/ops/accounts', { credentials: 'same-origin' })
      if (!res.ok) return
      const data = (await res.json()) as Partial<OpsAccountsResponse>
      setAccounts(Array.isArray(data.accounts) ? data.accounts : [])
      setUnassignedPlans(Array.isArray(data.unassigned_plans) ? data.unassigned_plans : [])
    } catch {
      // keep current list
    }
  }, [])

  const loadRequests = useCallback(async () => {
    try {
      const res = await apiFetch('/api/ops/requests', { credentials: 'same-origin' })
      if (!res.ok) return
      const data = (await res.json()) as Partial<OpsRequestsResponse>
      setRequests(Array.isArray(data.requests) ? data.requests : [])
    } catch {
      // keep current list
    }
  }, [])

  useEffect(() => {
    if (auth === 'ready') {
      void loadAccounts()
      void loadRequests()
    } else {
      setAccounts([])
      setUnassignedPlans([])
      setRequests([])
    }
  }, [auth, loadAccounts, loadRequests])

  const putPlan = async (
    id: string,
    body: Record<string, unknown>,
  ): Promise<{ ok: boolean; data: { detail?: string } | null }> => {
    try {
      const res = await apiFetch(`/api/ops/plans/${encodeURIComponent(id)}`, {
        method: 'PUT',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
      })
      const data = (await res.json().catch(() => null)) as { detail?: string } | null
      return { ok: res.ok, data }
    } catch {
      return { ok: false, data: null }
    }
  }

  const handleSavePlan = async (e: FormEvent) => {
    e.preventDefault()
    const label = planId.trim()
    if (!label || planBusy) return
    setPlanErr('')
    setPlanMsg('')
    const body: Record<string, unknown> = { tier: planTier, note: planNote }
    if (planDays.trim()) {
      const days = Number(planDays)
      if (!Number.isFinite(days) || days <= 0) {
        setPlanErr(vi ? 'Số ngày không hợp lệ.' : 'Invalid number of days.')
        return
      }
      body.days = Math.floor(days)
    } else {
      body.permanent = true
    }
    setPlanBusy(true)
    const id = planType === 'account' ? label : `${planType}:${label}`
    const res = await putPlan(id, body)
    if (!res.ok) {
      setPlanErr(res.data?.detail ?? (vi ? 'Lưu plan thất bại.' : 'Failed to save plan.'))
    } else {
      setPlanMsg(vi ? 'Đã lưu plan.' : 'Plan saved.')
      await loadAccounts()
    }
    setPlanBusy(false)
  }

  const handleAddDays = async (id: string, tier: string) => {
    setPlanErr('')
    setPlanMsg('')
    const res = await putPlan(id, { tier, add_days: 30 })
    if (!res.ok) {
      setPlanErr(res.data?.detail ?? (vi ? 'Không thể gia hạn plan.' : 'Failed to extend plan.'))
      return
    }
    setPlanMsg(vi ? `Đã cộng 30 ngày cho ${id}.` : `Added 30 days to ${id}.`)
    await loadAccounts()
  }

  const handleManualGrant = async (acc: OpsAccountView, tier: 'donation' | 'premium') => {
    const label = tier === 'donation' ? 'Donation' : 'Pro'
    const days = tier === 'donation' ? 15 : 30
    const who = acc.display_name || acc.account_id
    if (
      !window.confirm(
        vi
          ? `Cộng tay +${label} (${days} ngày) cho ${who}?`
          : `Manually add +${label} (${days} days) for ${who}?`,
      )
    ) {
      return
    }
    setPlanErr('')
    setPlanMsg('')
    const res = await putPlan(acc.plan_id, {
      tier,
      add_days: days,
      note: acc.note || `Manual ${label}`,
    })
    if (!res.ok) {
      setPlanErr(res.data?.detail ?? (vi ? 'Cộng tay thất bại.' : 'Manual grant failed.'))
      return
    }
    setPlanMsg(
      vi
        ? `Đã cộng tay +${label} (${days} ngày) cho ${who}.`
        : `Manually added +${label} (${days} days) for ${who}.`,
    )
    await loadAccounts()
  }

  const handleDeletePlan = async (id: string) => {
    if (!window.confirm(vi ? `Xóa plan ${id}?` : `Delete plan ${id}?`)) return
    setPlanErr('')
    setPlanMsg('')
    try {
      const res = await apiFetch(`/api/ops/plans/${encodeURIComponent(id)}`, {
        method: 'DELETE',
        credentials: 'same-origin',
      })
      if (!res.ok) {
        setPlanErr(vi ? 'Xóa plan thất bại.' : 'Failed to delete plan.')
        return
      }
      setPlanMsg(vi ? 'Đã xóa plan.' : 'Plan deleted.')
      await loadAccounts()
    } catch {
      setPlanErr(vi ? 'Không thể kết nối máy chủ.' : 'Could not reach server.')
    }
  }

  const handleDeleteAccount = async (acc: OpsAccountView) => {
    const label = acc.display_name || acc.account_id
    if (!window.confirm(vi ? `Xóa tài khoản ${label}?` : `Delete account ${label}?`)) return
    setPlanErr('')
    setPlanMsg('')
    try {
      const res = await apiFetch(`/api/ops/accounts/${encodeURIComponent(acc.account_id)}`, {
        method: 'DELETE',
        credentials: 'same-origin',
      })
      if (!res.ok) {
        setPlanErr(vi ? 'Xóa tài khoản thất bại.' : 'Failed to delete account.')
        return
      }
      setPlanMsg(vi ? 'Đã xóa tài khoản.' : 'Account deleted.')
      await loadAccounts()
    } catch {
      setPlanErr(vi ? 'Không thể kết nối máy chủ.' : 'Could not reach server.')
    }
  }

  const handleEditAccount = (acc: OpsAccountView) => {
    setPlanType('account')
    setPlanId(acc.plan_id)
    setPlanTier(acc.tier)
    setPlanNote(acc.note)
  }

  const handleReloadPlans = async () => {
    setPlanErr('')
    setPlanMsg('')
    try {
      const res = await apiFetch('/api/ops/plans/reload', { method: 'POST', credentials: 'same-origin' })
      const data = (await res.json().catch(() => null)) as
        | { count?: number; accounts?: number; requests?: number; catalog?: boolean; detail?: string }
        | null
      if (!res.ok) {
        setPlanErr(data?.detail ?? (vi ? 'Tải lại thất bại.' : 'Reload failed.'))
        return
      }
      setPlanMsg(
        vi
          ? `Đã tải lại (${data?.count ?? 0} plan, ${data?.accounts ?? 0} tài khoản, ${data?.requests ?? 0} yêu cầu, catalog ${data?.catalog ? 'bật' : 'tắt'}).`
          : `Reloaded (${data?.count ?? 0} plans, ${data?.accounts ?? 0} accounts, ${data?.requests ?? 0} requests, catalog ${data?.catalog ? 'enabled' : 'disabled'}).`,
      )
      await loadAccounts()
      await loadRequests()
    } catch {
      setPlanErr(vi ? 'Không thể kết nối máy chủ.' : 'Could not reach server.')
    }
  }

  const handleApproveRequest = async (req: PlanRequestView) => {
    if (requestBusy) return
    if (
      !window.confirm(
        vi
          ? `Duyệt yêu cầu ${req.request_id} (${planTierLabel(req.target_tier)})?`
          : `Approve request ${req.request_id} (${planTierLabel(req.target_tier)})?`,
      )
    ) {
      return
    }
    setRequestErr('')
    setRequestMsg('')
    setRequestBusy(true)
    try {
      const res = await apiFetch(
        `/api/ops/requests/${encodeURIComponent(req.request_id)}/approve`,
        {
          method: 'POST',
          credentials: 'same-origin',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({}),
        },
      )
      const data = (await res.json().catch(() => null)) as { detail?: string } | null
      if (!res.ok) {
        setRequestErr(
          data?.detail ??
            (res.status === 500
              ? vi
                ? 'Duyệt đã ghi nhận nhưng cộng plan lỗi. Hãy bấm +Donation / +Pro thủ công.'
                : 'Approval recorded but plan update failed. Use +Donation / +Pro manually.'
              : vi
                ? 'Duyệt yêu cầu thất bại.'
                : 'Failed to approve request.'),
        )
        await loadRequests()
        await loadAccounts()
        return
      }
      setRequestMsg(vi ? `Đã duyệt ${req.request_id}.` : `Approved ${req.request_id}.`)
      await loadRequests()
      await loadAccounts()
    } catch {
      setRequestErr(vi ? 'Không thể kết nối máy chủ.' : 'Could not reach server.')
    } finally {
      setRequestBusy(false)
    }
  }

  const handleRejectRequest = async (req: PlanRequestView) => {
    if (requestBusy) return
    if (
      !window.confirm(
        vi
          ? `Từ chối yêu cầu ${req.request_id} (${planTierLabel(req.target_tier)})?`
          : `Reject request ${req.request_id} (${planTierLabel(req.target_tier)})?`,
      )
    ) {
      return
    }
    setRequestErr('')
    setRequestMsg('')
    setRequestBusy(true)
    try {
      const res = await apiFetch(
        `/api/ops/requests/${encodeURIComponent(req.request_id)}/reject`,
        {
          method: 'POST',
          credentials: 'same-origin',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({}),
        },
      )
      const data = (await res.json().catch(() => null)) as { detail?: string } | null
      if (!res.ok) {
        setRequestErr(
          data?.detail ?? (vi ? 'Từ chối yêu cầu thất bại.' : 'Failed to reject request.'),
        )
        await loadRequests()
        return
      }
      setRequestMsg(vi ? `Đã từ chối ${req.request_id}.` : `Rejected ${req.request_id}.`)
      await loadRequests()
    } catch {
      setRequestErr(vi ? 'Không thể kết nối máy chủ.' : 'Could not reach server.')
    } finally {
      setRequestBusy(false)
    }
  }

  const filteredEvents = useMemo(() => {
    const raw = snap?.events ?? []
    return raw.filter((ev) => {
      if (Date.parse(ev.ts) <= clearedAfterTs) return false
      if (filter === 'WARN') return ev.level === 'warn'
      if (filter === 'ERROR') return ev.level === 'error'
      return true
    })
  }, [snap?.events, clearedAfterTs, filter])

  const filteredAccounts = useMemo(() => {
    const q = planSearch.trim().toLowerCase()
    return accounts.filter((a) => {
      if (accountFilter === 'PAID' && !(a.has_explicit_plan && a.tier !== 'free')) return false
      if (accountFilter === 'FREE' && !(!a.has_explicit_plan || a.tier === 'free')) return false
      if (!q) return true
      return [
        a.account_id,
        a.display_name,
        a.discord_id ?? '',
        a.google_id ?? '',
        a.tier,
        planTierLabel(a.tier),
        a.note,
      ].some((v) => v.toLowerCase().includes(q))
    })
  }, [accounts, accountFilter, planSearch])

  const filteredRequests = useMemo(
    () =>
      requestFilter === 'PENDING'
        ? requests.filter((req) => req.status === 'pending')
        : requests,
    [requests, requestFilter],
  )

  useEffect(() => {
    if (!paused && logRef.current) {
      logRef.current.scrollTop = 0
    }
  }, [filteredEvents, paused])

  const handleCopyLog = async () => {
    const text = filteredEvents
      .map((ev) => `${ev.ts} [${ev.level.toUpperCase()}] ${ev.job_id} ${ev.message}`)
      .join('\n')
    try {
      await navigator.clipboard.writeText(text)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1500)
    } catch {
      // clipboard unavailable
    }
  }

  const headerBar = (
    <header className="sticky top-0 z-30 border-b border-[var(--c-border)] bg-[var(--c-topbar)]">
      <div className="mx-auto flex h-14 max-w-[1380px] flex-wrap items-center justify-between gap-3 px-4 sm:px-6">
        <div className="flex items-center gap-3">
          <span className="font-mono text-xs font-semibold tracking-wider text-[var(--c-text)]">CERNIA / OPS</span>
          {auth === 'ready' && (
            <span
              className={`inline-flex items-center gap-1.5 rounded-md border px-2 py-1 font-mono text-[11px] font-medium ${
                connected
                  ? 'border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] text-[var(--c-ok-text)]'
                  : 'border-[var(--c-warn-border)] bg-[var(--c-warn-soft)] text-[var(--c-warn-text)]'
              }`}
            >
              <span className={`h-1.5 w-1.5 rounded-full ${connected ? 'bg-[var(--c-ok-text)]' : 'bg-[var(--c-warn-text)]'}`} />
              {connected ? `Live${latencyMs !== null ? ` · ${latencyMs}ms` : ''}` : 'Reconnecting'}
            </span>
          )}
        </div>
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={onBackStudio}
            className="cursor-pointer rounded-md border border-[var(--c-border)] bg-[var(--c-surface)] px-2.5 py-1.5 font-mono text-[11px] font-medium text-[var(--c-text-2)] hover:border-[var(--c-border-strong)] hover:text-[var(--c-text)]"
          >
            {vi ? 'Về Studio' : 'Back to Studio'}
          </button>
          {auth === 'ready' && (
            <>
              <button
                type="button"
                onClick={() => setClearedAfterTs(Date.now())}
                className="cursor-pointer rounded-md border border-[var(--c-border)] bg-[var(--c-surface)] px-2.5 py-1.5 font-mono text-[11px] font-medium text-[var(--c-text-2)] hover:border-[var(--c-border-strong)] hover:text-[var(--c-text)]"
              >
                {vi ? 'Xóa log' : 'Clear log'}
              </button>
              <button
                type="button"
                onClick={handleLogout}
                className="cursor-pointer rounded-md border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-2.5 py-1.5 font-mono text-[11px] font-medium text-[var(--c-danger-text)] hover:brightness-110"
              >
                {vi ? 'Đăng xuất' : 'Sign out'}
              </button>
            </>
          )}
        </div>
      </div>
    </header>
  )

  const done = snap?.done_count ?? 0
  const failed = snap?.failed_count ?? 0
  const fallback = snap?.fallback_count ?? 0
  const totalJobs = done + failed + fallback
  const pct = (n: number) => (totalJobs > 0 ? (n / totalJobs) * 100 : 0)
  const tmpBytes = snap?.tmp_bytes ?? 0
  const tmpScaleMax = Math.max(tmpBytes, TMP_SOFT_CAP_BYTES)
  const tmpPct = snap ? (tmpBytes / tmpScaleMax) * 100 : 0
  const tmpOverSoftCap = tmpBytes > TMP_SOFT_CAP_BYTES

  return (
    <div className="min-h-screen bg-[var(--c-bg)] text-[var(--c-text)]">
      {headerBar}
      <main className="mx-auto w-full max-w-[1380px] px-4 py-6 sm:px-6">
        {auth === 'checking' && (
          <div className="cryo-panel rounded-xl border border-[var(--c-border)] p-6 font-mono text-xs text-[var(--c-text-2)]">
            {vi ? 'Đang kiểm tra trạng thái Ops...' : 'Checking Ops access...'}
          </div>
        )}

        {auth === 'disabled' && (
          <div className="cryo-panel mx-auto mt-10 max-w-md space-y-2 rounded-xl border border-[var(--c-border)] p-6">
            <p className="font-mono text-[11px] uppercase tracking-wider text-[var(--c-muted)]">404 // OPS DISABLED</p>
            <h1 className="font-display text-lg font-semibold text-[var(--c-text)]">
              {vi ? 'Chưa cấu hình OPS_TOKEN' : 'OPS_TOKEN not configured'}
            </h1>
            <p className="text-sm text-[var(--c-text-2)]">
              {vi
                ? 'Trang giám sát đang tắt vì server chưa đặt biến OPS_TOKEN trong .env. Hãy thêm OPS_TOKEN=<chuỗi_bí_mật> vào .env rồi khởi động lại backend.'
                : 'The Ops dashboard is disabled because OPS_TOKEN is not set on the server. Add OPS_TOKEN=<secret> to .env and restart the backend.'}
            </p>
          </div>
        )}

        {auth === 'login' && (
          <form
            onSubmit={handleLogin}
            className="cryo-panel mx-auto mt-12 max-w-md space-y-4 rounded-xl border border-[var(--c-border)] p-6"
          >
            <div>
              <p className="font-mono text-[11px] uppercase tracking-wider text-[var(--c-accent-text)]">DEV ONLY // AUTH</p>
              <h1 className="mt-1 font-display text-xl font-semibold text-[var(--c-text)]">
                {vi ? 'Đăng nhập giám sát' : 'Ops Sign In'}
              </h1>
            </div>
            <div className="space-y-1.5">
              <label htmlFor="ops-token" className="block font-mono text-[11px] uppercase tracking-wider text-[var(--c-muted)]">
                OPS_TOKEN
              </label>
              <input
                id="ops-token"
                type="password"
                value={token}
                onChange={(e) => setToken(e.target.value)}
                placeholder="••••••••••••"
                autoComplete="current-password"
                className="w-full rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] px-3.5 py-2.5 font-mono text-sm text-[var(--c-text)] outline-none focus:border-[var(--c-accent-border)]"
              />
            </div>
            {loginErr && <p className="text-xs font-medium text-[var(--c-danger-text)]">{loginErr}</p>}
            <button
              type="submit"
              disabled={!token.trim() || submitting}
              className="cryo-btn-primary w-full cursor-pointer rounded-lg px-4 py-2.5 text-sm font-semibold disabled:opacity-60"
            >
              {submitting ? (vi ? 'Đang xác thực...' : 'Signing in...') : vi ? 'Đăng nhập' : 'Sign in'}
            </button>
          </form>
        )}

        {auth === 'ready' && (
          <div className="space-y-5">
            <div className="grid grid-cols-2 gap-3 lg:grid-cols-5">
              <MetricCard label="Uptime" value={snap ? formatUptime(snap.uptime_sec) : '—'} />
              <MetricCard
                label="Active / Queue"
                value={snap ? `${snap.active_jobs} / ${snap.queued_jobs}` : '—'}
              />
              <MetricCard
                label="RSS RAM"
                value={snap && snap.rss_mb !== null ? `${snap.rss_mb.toFixed(1)} MB` : 'N/A'}
              />
              <MetricCard label="TMP_DIR" value={snap ? formatBytes(snap.tmp_bytes) : '—'} />
              <MetricCard
                label="Timeout / Max"
                value={snap ? `${snap.job_timeout_sec}s / ${snap.max_concurrent_jobs}` : '—'}
              />
            </div>

            <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
              <div className="cryo-panel rounded-xl border border-[var(--c-border)] p-4 lg:col-span-2">
                <div className="mb-2 flex items-center justify-between gap-2">
                  <h2 className="font-mono text-[11px] uppercase tracking-wider text-[var(--c-muted)]">
                    Jobs Timeseries
                  </h2>
                  <div className="flex items-center gap-3 font-mono text-[10px]">
                    <span className="inline-flex items-center gap-1.5 text-sky-400">
                      <span className="h-2 w-2 rounded-sm bg-sky-400" /> active_jobs
                    </span>
                    <span className="inline-flex items-center gap-1.5 text-amber-400">
                      <span className="h-2 w-2 rounded-sm bg-amber-400" /> queue_depth
                    </span>
                  </div>
                </div>
                <JobsAreaChart
                  samples={snap?.samples ?? []}
                  maxConcurrent={snap?.max_concurrent_jobs ?? 3}
                />
              </div>

              <div className="cryo-panel flex flex-col justify-between gap-4 rounded-xl border border-[var(--c-border)] p-4">
                <div className="space-y-2">
                  <div className="flex items-center justify-between gap-2 font-mono text-[11px]">
                    <span className="uppercase tracking-wider text-[var(--c-muted)]">TMP_DIR Usage</span>
                    <span className="text-[var(--c-text)]">
                      {snap
                        ? `${formatBytes(tmpBytes)} (soft cap ${formatBytes(TMP_SOFT_CAP_BYTES)})`
                        : '—'}
                    </span>
                  </div>
                  <div className="h-2.5 w-full overflow-hidden rounded-full bg-[var(--c-surface-2)]">
                    <div
                      className={`h-full ${tmpOverSoftCap ? 'bg-amber-500' : tmpPct >= 80 ? 'bg-amber-400' : 'bg-sky-400'}`}
                      style={{ width: `${tmpPct.toFixed(1)}%` }}
                    />
                  </div>
                </div>

                <div className="space-y-2">
                  <div className="flex items-center justify-between font-mono text-[11px]">
                    <span className="uppercase tracking-wider text-[var(--c-muted)]">Job Outcomes</span>
                    <span className="text-[var(--c-text)]">{totalJobs} total</span>
                  </div>
                  <div className="flex h-3 w-full overflow-hidden rounded-full bg-[var(--c-surface-2)]">
                    <div className="bg-emerald-500" style={{ width: `${pct(done).toFixed(1)}%` }} />
                    <div className="bg-amber-400" style={{ width: `${pct(fallback).toFixed(1)}%` }} />
                    <div className="bg-rose-500" style={{ width: `${pct(failed).toFixed(1)}%` }} />
                  </div>
                  <div className="grid grid-cols-3 gap-2 pt-1 font-mono text-[11px]">
                    <div>
                      <p className="text-emerald-400">done</p>
                      <p className="font-semibold tabular-nums text-[var(--c-text)]">{done}</p>
                    </div>
                    <div>
                      <p className="text-amber-400">fallback</p>
                      <p className="font-semibold tabular-nums text-[var(--c-text)]">{fallback}</p>
                    </div>
                    <div>
                      <p className="text-rose-400">failed</p>
                      <p className="font-semibold tabular-nums text-[var(--c-text)]">{failed}</p>
                    </div>
                  </div>
                </div>
              </div>
            </div>

            <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
              <div className="cryo-panel overflow-hidden rounded-xl border border-[var(--c-border)]">
                <div className="flex items-center justify-between border-b border-[var(--c-border)] px-4 py-2.5">
                  <h2 className="font-mono text-[11px] uppercase tracking-wider text-[var(--c-muted)]">
                    {vi ? 'Công cụ & đường dẫn' : 'Tools & Resolved Paths'}
                  </h2>
                  <span
                    className={`rounded border px-2 py-0.5 font-mono text-[10px] font-semibold ${
                      snap?.cookies_enabled
                        ? 'border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] text-[var(--c-ok-text)]'
                        : 'border-[var(--c-warn-border)] bg-[var(--c-warn-soft)] text-[var(--c-warn-text)]'
                    }`}
                  >
                    cookies: {snap?.cookies_enabled ? 'ON' : 'OFF'}
                  </span>
                </div>
                <table className="w-full text-left font-mono text-xs">
                  <tbody className="divide-y divide-[var(--c-border)]">
                    {(
                      [
                        ['ffmpeg', snap?.tools.ffmpeg, snap?.tool_paths.ffmpeg],
                        ['yt-dlp', snap?.tools.ytdlp, snap?.tool_paths.ytdlp],
                        ['gallery-dl', snap?.tools.gallery_dl, snap?.tool_paths.gallery_dl],
                        ['gifsicle', snap?.tools.gifsicle, snap?.tool_paths.gifsicle],
                      ] as const
                    ).map(([name, ok, path]) => (
                      <tr key={name}>
                        <td className="whitespace-nowrap px-4 py-2 font-semibold text-[var(--c-text)]">{name}</td>
                        <td className="whitespace-nowrap px-3 py-2">
                          <span
                            className={
                              ok ? 'text-[var(--c-ok-text)]' : 'text-[var(--c-danger-text)]'
                            }
                          >
                            {ok ? 'OK' : 'MISSING'}
                          </span>
                        </td>
                        <td className="max-w-[260px] px-4 py-2 text-[11px] text-[var(--c-muted)]">
                          <span className="block truncate" title={path ?? ''}>
                            {path ?? '—'}
                          </span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>

              <div className="cryo-panel overflow-hidden rounded-xl border border-[var(--c-border)]">
                <div className="flex items-center justify-between border-b border-[var(--c-border)] px-4 py-2.5">
                  <h2 className="font-mono text-[11px] uppercase tracking-wider text-[var(--c-muted)]">
                    {vi ? 'File tạm / rác trong TMP_DIR (chỉ đọc)' : 'TMP_DIR Artifacts (read-only)'}
                  </h2>
                  <span className="font-mono text-[10px] text-[var(--c-muted)]">
                    {snap?.artifacts.length ?? 0}
                  </span>
                </div>
                {snap && snap.artifacts.length > 0 ? (
                  <div className="max-h-[240px] overflow-y-auto overflow-x-auto pb-2">
                    <table className="w-full text-left font-mono text-[11px]">
                      <thead className="sticky top-0 z-10 border-b border-[var(--c-border)] bg-[var(--c-surface-2)] text-[10px] uppercase text-[var(--c-muted)]">
                        <tr>
                          <th className="px-4 py-2">Name</th>
                          <th className="px-2 py-2">Kind</th>
                          <th className="px-2 py-2">Size</th>
                          <th className="px-3 py-2">Age</th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-[var(--c-border)]">
                        {snap.artifacts.map((art) => (
                          <tr key={art.name}>
                            <td className="max-w-[220px] truncate px-4 py-2 leading-snug text-[var(--c-text)]" title={art.name}>
                              {art.name}
                            </td>
                            <td className="whitespace-nowrap px-2 py-2 leading-snug text-amber-400">{art.kind}</td>
                            <td className="whitespace-nowrap px-2 py-2 leading-snug text-[var(--c-text-2)]">{formatBytes(art.bytes)}</td>
                            <td className="whitespace-nowrap px-3 py-2 leading-snug text-[var(--c-muted)]">{formatAge(art.age_sec)}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                ) : (
                  <p className="px-4 py-8 text-center font-mono text-xs text-[var(--c-muted)]">
                    {vi ? 'TMP_DIR sạch (không có passlog/mbtree/quá hạn).' : 'Clean TMP_DIR (no stale or stray artifacts).'}
                  </p>
                )}
              </div>
            </div>

            <div className="cryo-panel overflow-hidden rounded-xl border border-[var(--c-border)]">
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--c-border)] px-4 py-2.5">
                <h2 className="font-mono text-[11px] uppercase tracking-wider text-[var(--c-muted)]">
                  {vi ? 'Yêu cầu chờ duyệt (Plan Requests)' : 'Plan Requests'}
                </h2>
                <div className="flex items-center gap-1.5">
                  {(['PENDING', 'ALL'] as const).map((f) => (
                    <button
                      key={f}
                      type="button"
                      onClick={() => setRequestFilter(f)}
                      className={`cursor-pointer rounded border px-2 py-0.5 font-mono text-[10px] font-semibold ${
                        requestFilter === f
                          ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                          : 'border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-muted)] hover:text-[var(--c-text)]'
                      }`}
                    >
                      {f === 'PENDING' ? (vi ? 'Chờ duyệt' : 'Pending') : vi ? 'Tất cả' : 'All'}
                    </button>
                  ))}
                  <span className="ml-1 font-mono text-[10px] text-[var(--c-muted)]">
                    {filteredRequests.length}
                  </span>
                </div>
              </div>

              {(requestMsg || requestErr) && (
                <p
                  className={`px-4 pt-3 text-xs font-medium ${
                    requestErr ? 'text-[var(--c-danger-text)]' : 'text-[var(--c-ok-text)]'
                  }`}
                >
                  {requestErr || requestMsg}
                </p>
              )}

              {filteredRequests.length > 0 ? (
                <div className="overflow-x-auto">
                  <table className="w-full min-w-[960px] text-left font-mono text-[11px]">
                    <thead className="border-b border-[var(--c-border)] text-[10px] uppercase text-[var(--c-muted)]">
                      <tr>
                        <th className="px-4 py-2">{vi ? 'Yêu cầu / Tài khoản' : 'Request / Account'}</th>
                        <th className="px-2 py-2">{vi ? 'Gói' : 'Tier'}</th>
                        <th className="px-2 py-2">{vi ? 'Nội dung CK' : 'Transfer code'}</th>
                        <th className="px-2 py-2">{vi ? 'Số tiền' : 'Amount'}</th>
                        <th className="px-2 py-2">{vi ? 'Ghi chú' : 'Note'}</th>
                        <th className="px-2 py-2">{vi ? 'Trạng thái' : 'Status'}</th>
                        <th className="px-4 py-2" />
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-[var(--c-border)]">
                      {filteredRequests.map((req) => (
                        <tr key={req.request_id}>
                          <td className="px-4 py-2 align-top">
                            <p className="break-all text-[var(--c-text)]">{req.request_id}</p>
                            <p className="text-[var(--c-text-2)]">{req.display_name || '—'}</p>
                            <p className="break-all text-[10px] text-[var(--c-muted)]">{req.account_id}</p>
                          </td>
                          <td className="whitespace-nowrap px-2 py-2 align-top text-[var(--c-text)]">
                            {planTierLabel(req.target_tier)}
                          </td>
                          <td className="break-all px-2 py-2 align-top text-[var(--c-text-2)]">
                            {req.transfer_code || '—'}
                          </td>
                          <td className="break-all px-2 py-2 align-top text-[var(--c-text)]">
                            {req.amount_note}
                          </td>
                          <td className="max-w-[220px] break-words px-2 py-2 align-top text-[var(--c-text-2)]">
                            {req.transfer_note || '—'}
                          </td>
                          <td className="px-2 py-2 align-top">
                            <span
                              className={`inline-block rounded px-1.5 py-0.5 font-mono text-[10px] font-semibold ${requestStatusClass(req.status)}`}
                            >
                              {requestStatusLabel(req.status, vi)}
                            </span>
                            <p className="mt-1 text-[10px] text-[var(--c-muted)]">
                              {new Date(req.created_at).toLocaleString()}
                            </p>
                            {req.admin_note && (
                              <p className="mt-1 break-words text-[10px] text-[var(--c-muted)]">
                                {req.admin_note}
                              </p>
                            )}
                          </td>
                          <td className="whitespace-nowrap px-4 py-2 text-right align-top">
                            {req.status === 'pending' && (
                              <>
                                <button
                                  type="button"
                                  disabled={requestBusy}
                                  onClick={() => void handleApproveRequest(req)}
                                  className="mr-2 cursor-pointer rounded border border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] px-2 py-0.5 font-mono text-[10px] font-semibold text-[var(--c-ok-text)] disabled:opacity-50"
                                >
                                  {vi ? 'Duyệt' : 'Approve'}
                                </button>
                                <button
                                  type="button"
                                  disabled={requestBusy}
                                  onClick={() => void handleRejectRequest(req)}
                                  className="cursor-pointer rounded border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-2 py-0.5 font-mono text-[10px] font-semibold text-[var(--c-danger-text)] disabled:opacity-50"
                                >
                                  {vi ? 'Từ chối' : 'Reject'}
                                </button>
                              </>
                            )}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              ) : (
                <p className="px-4 py-6 text-center font-mono text-xs text-[var(--c-muted)]">
                  {requestFilter === 'PENDING'
                    ? vi
                      ? 'Không có yêu cầu chờ duyệt.'
                      : 'No pending requests.'
                    : vi
                      ? 'Chưa có yêu cầu nào.'
                      : 'No requests yet.'}
                </p>
              )}
            </div>

            <div className="cryo-panel overflow-hidden rounded-xl border border-[var(--c-border)]">
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--c-border)] px-4 py-2.5">
                <h2 className="font-mono text-[11px] uppercase tracking-wider text-[var(--c-muted)]">
                  {vi ? 'Quản lý Plan (Plan Manager)' : 'Plan Manager'}
                </h2>
                <div className="flex flex-wrap items-center gap-2">
                  <input
                    value={planSearch}
                    onChange={(e) => setPlanSearch(e.target.value)}
                    placeholder={vi ? 'Tìm tài khoản / ID / plan / ghi chú' : 'Search account / id / plan / note'}
                    className="w-52 rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-1 font-mono text-[11px] text-[var(--c-text)] outline-none focus:border-[var(--c-accent-border)]"
                  />
                  {(['ALL', 'PAID', 'FREE'] as const).map((f) => (
                    <button
                      key={f}
                      type="button"
                      onClick={() => setAccountFilter(f)}
                      className={`cursor-pointer rounded border px-2 py-1 font-mono text-[10px] font-semibold ${
                        accountFilter === f
                          ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                          : 'border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-muted)] hover:text-[var(--c-text)]'
                      }`}
                    >
                      {f === 'ALL' ? (vi ? 'Tất cả' : 'All') : f === 'PAID' ? (vi ? 'Có Plan' : 'Paid') : 'Free'}
                    </button>
                  ))}
                  <button
                    type="button"
                    onClick={() => void handleReloadPlans()}
                    className="cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-1 font-mono text-[10px] font-medium text-[var(--c-text-2)] hover:text-[var(--c-text)]"
                  >
                    {vi ? 'Tải lại từ file' : 'Reload from file'}
                  </button>
                </div>
              </div>

              <form
                onSubmit={handleSavePlan}
                className="flex flex-wrap items-end gap-2 border-b border-[var(--c-border)] px-4 py-3"
              >
                <label className="flex flex-col gap-1 font-mono text-[10px] uppercase text-[var(--c-muted)]">
                  {vi ? 'Loại' : 'Type'}
                  <select
                    value={planType}
                    onChange={(e) => setPlanType(e.target.value as 'account' | 'discord' | 'google')}
                    className="rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-1 font-mono text-[11px] text-[var(--c-text)]"
                  >
                    <option value="account">account</option>
                    <option value="discord">discord</option>
                    <option value="google">google</option>
                  </select>
                </label>
                <label className="flex flex-col gap-1 font-mono text-[10px] uppercase text-[var(--c-muted)]">
                  ID
                  <input
                    value={planId}
                    onChange={(e) => setPlanId(e.target.value)}
                    placeholder={planType === 'account' ? 'acc_...' : '123456789'}
                    className="w-48 rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-1 font-mono text-[11px] text-[var(--c-text)] outline-none focus:border-[var(--c-accent-border)]"
                  />
                </label>
                <label className="flex flex-col gap-1 font-mono text-[10px] uppercase text-[var(--c-muted)]">
                  Plan
                  <select
                    value={planTier}
                    onChange={(e) => setPlanTier(e.target.value)}
                    className="rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-1 font-mono text-[11px] text-[var(--c-text)]"
                  >
                    <option value="free">free</option>
                    <option value="donation">donation</option>
                    <option value="premium">pro (premium)</option>
                    <option value="developer">developer</option>
                  </select>
                </label>
                <label className="flex flex-col gap-1 font-mono text-[10px] uppercase text-[var(--c-muted)]">
                  {vi ? 'Số ngày' : 'Days'}
                  <input
                    value={planDays}
                    onChange={(e) => setPlanDays(e.target.value)}
                    inputMode="numeric"
                    placeholder="∞"
                    className="w-20 rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-1 font-mono text-[11px] text-[var(--c-text)] outline-none focus:border-[var(--c-accent-border)]"
                  />
                </label>
                <label className="flex flex-col gap-1 font-mono text-[10px] uppercase text-[var(--c-muted)]">
                  {vi ? 'Ghi chú' : 'Note'}
                  <input
                    value={planNote}
                    onChange={(e) => setPlanNote(e.target.value)}
                    className="w-52 rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-1 font-mono text-[11px] text-[var(--c-text)] outline-none focus:border-[var(--c-accent-border)]"
                  />
                </label>
                <button
                  type="submit"
                  disabled={!planId.trim() || planBusy}
                  className="cryo-btn-primary cursor-pointer rounded px-3 py-1.5 font-mono text-[11px] font-semibold disabled:opacity-60"
                >
                  {planBusy ? (vi ? 'Đang lưu...' : 'Saving...') : vi ? 'Lưu Plan' : 'Save Plan'}
                </button>
              </form>

              {(planMsg || planErr) && (
                <p
                  className={`px-4 pt-3 text-xs font-medium ${
                    planErr ? 'text-[var(--c-danger-text)]' : 'text-[var(--c-ok-text)]'
                  }`}
                >
                  {planErr || planMsg}
                </p>
              )}

              {filteredAccounts.length > 0 ? (
                <div className="overflow-x-auto">
                  <table className="w-full min-w-[820px] text-left font-mono text-[11px]">
                    <thead className="border-b border-[var(--c-border)] text-[10px] uppercase text-[var(--c-muted)]">
                      <tr>
                        <th className="px-4 py-2">{vi ? 'Tài khoản' : 'Account'}</th>
                        <th className="px-2 py-2">Provider</th>
                        <th className="px-2 py-2">{vi ? 'Plan & Hết hạn' : 'Plan & Expires'}</th>
                        <th className="px-2 py-2">{vi ? 'Đăng nhập cuối' : 'Last login'}</th>
                        <th className="px-4 py-2" />
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-[var(--c-border)]">
                      {filteredAccounts.map((acc) => (
                        <tr key={acc.account_id}>
                          <td className="px-4 py-2 align-top">
                            <p className="text-[var(--c-text)]">{acc.display_name || '—'}</p>
                            <p className="break-all text-[10px] text-[var(--c-muted)]">{acc.account_id}</p>
                          </td>
                          <td className="space-y-0.5 px-2 py-2 align-top text-[var(--c-text-2)]">
                            {acc.discord_id && <p className="break-all">discord:{acc.discord_id}</p>}
                            {acc.google_id && <p className="break-all">google:{acc.google_id}</p>}
                            {!acc.discord_id && !acc.google_id && (
                              <p className="text-[var(--c-muted)]">—</p>
                            )}
                          </td>
                          <td className="px-2 py-2 align-top text-[var(--c-text-2)]">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span className="rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-1.5 py-0.5 text-[10px] font-semibold text-[var(--c-text)]">
                                {planTierLabel(acc.tier)}
                              </span>
                              <span className="text-[10px] text-[var(--c-muted)]">
                                {acc.has_explicit_plan
                                  ? acc.expires_at
                                    ? new Date(acc.expires_at).toLocaleString()
                                    : vi
                                      ? 'Vĩnh viễn'
                                      : 'Permanent'
                                  : '-'}
                              </span>
                            </div>
                            {acc.note && (
                              <p className="mt-1 break-words text-[10px] text-[var(--c-muted)]">
                                {acc.note}
                              </p>
                            )}
                          </td>
                          <td className="whitespace-nowrap px-2 py-2 align-top text-[var(--c-text-2)]">
                            {new Date(acc.last_login_at).toLocaleString()}
                          </td>
                          <td className="whitespace-nowrap px-4 py-2 text-right align-top">
                            <button
                              type="button"
                              onClick={() => void handleManualGrant(acc, 'donation')}
                              className="mr-2 cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-0.5 font-mono text-[10px] font-medium text-[var(--c-text-2)] hover:text-[var(--c-text)]"
                            >
                              +Donation (+15d)
                            </button>
                            <button
                              type="button"
                              onClick={() => void handleManualGrant(acc, 'premium')}
                              className="mr-2 cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-0.5 font-mono text-[10px] font-medium text-[var(--c-text-2)] hover:text-[var(--c-text)]"
                            >
                              +Pro (+30d)
                            </button>
                            {acc.tier !== 'free' && (
                              <button
                                type="button"
                                onClick={() => void handleAddDays(acc.plan_id, acc.tier)}
                                className="mr-2 cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-0.5 font-mono text-[10px] font-medium text-[var(--c-text-2)] hover:text-[var(--c-text)]"
                              >
                                +30 {vi ? 'ngày' : 'days'}
                              </button>
                            )}
                            <button
                              type="button"
                              onClick={() => handleEditAccount(acc)}
                              className="mr-2 cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-0.5 font-mono text-[10px] font-medium text-[var(--c-text-2)] hover:text-[var(--c-text)]"
                            >
                              {vi ? 'Sửa' : 'Edit'}
                            </button>
                            {acc.has_explicit_plan && (
                              <button
                                type="button"
                                onClick={() => void handleDeletePlan(acc.plan_id)}
                                className="mr-2 cursor-pointer rounded border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-2 py-0.5 font-mono text-[10px] font-medium text-[var(--c-danger-text)]"
                              >
                                {vi ? 'Xóa Plan' : 'Delete Plan'}
                              </button>
                            )}
                            <button
                              type="button"
                              onClick={() => void handleDeleteAccount(acc)}
                              className="cursor-pointer rounded border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-2 py-0.5 font-mono text-[10px] font-medium text-[var(--c-danger-text)]"
                            >
                              {vi ? 'Xóa TK' : 'Delete Account'}
                            </button>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              ) : (
                <p className="px-4 py-6 text-center font-mono text-xs text-[var(--c-muted)]">
                  {vi ? 'Chưa có tài khoản nào.' : 'No accounts yet.'}
                </p>
              )}

              {unassignedPlans.length > 0 && (
                <div className="border-t border-[var(--c-border)] px-4 py-3">
                  <p className="mb-2 font-mono text-[10px] uppercase tracking-wider text-[var(--c-muted)]">
                    {vi ? 'Plan chưa gắn tài khoản (legacy)' : 'Unassigned legacy plans'}
                  </p>
                  <div className="space-y-1.5">
                    {unassignedPlans.map((entry) => (
                      <div
                        key={entry.id}
                        className="flex flex-wrap items-center justify-between gap-2 rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-1.5"
                      >
                        <span className="break-all font-mono text-[11px] text-[var(--c-text)]">
                          {entry.id}
                        </span>
                        <span className="font-mono text-[10px] text-[var(--c-text-2)]">
                          {planTierLabel(entry.tier)}
                          {' · '}
                          {entry.expires_at
                            ? new Date(entry.expires_at).toLocaleString()
                            : vi
                              ? 'Vĩnh viễn'
                              : 'Permanent'}
                        </span>
                        <span className="flex items-center gap-2">
                          <button
                            type="button"
                            onClick={() => void handleAddDays(entry.id, entry.tier)}
                            className="cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-0.5 font-mono text-[10px] font-medium text-[var(--c-text-2)] hover:text-[var(--c-text)]"
                          >
                            +30 {vi ? 'ngày' : 'days'}
                          </button>
                          <button
                            type="button"
                            onClick={() => void handleDeletePlan(entry.id)}
                            className="cursor-pointer rounded border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-2 py-0.5 font-mono text-[10px] font-medium text-[var(--c-danger-text)]"
                          >
                            {vi ? 'Xóa' : 'Delete'}
                          </button>
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>

            <div className="cryo-panel overflow-hidden rounded-xl border border-[var(--c-border)]">
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--c-border)] px-4 py-2.5">
                <div className="flex items-center gap-1.5">
                  <span className="mr-1 font-mono text-[11px] uppercase tracking-wider text-[var(--c-muted)]">Log</span>
                  {(['ALL', 'WARN', 'ERROR'] as const).map((lv) => (
                    <button
                      key={lv}
                      type="button"
                      onClick={() => setFilter(lv)}
                      className={`cursor-pointer rounded border px-2 py-0.5 font-mono text-[10px] font-semibold ${
                        filter === lv
                          ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                          : 'border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-muted)] hover:text-[var(--c-text)]'
                      }`}
                    >
                      {lv}
                    </button>
                  ))}
                </div>
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={() => setPaused((p) => !p)}
                    className={`cursor-pointer rounded border px-2 py-0.5 font-mono text-[10px] font-medium ${
                      paused
                        ? 'border-[var(--c-warn-border)] bg-[var(--c-warn-soft)] text-[var(--c-warn-text)]'
                        : 'border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-text-2)]'
                    }`}
                  >
                    {paused ? (vi ? 'Tiếp tục cuộn' : 'Resume') : vi ? 'Tạm dừng cuộn' : 'Pause'}
                  </button>
                  <button
                    type="button"
                    onClick={handleCopyLog}
                    className="cursor-pointer rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-0.5 font-mono text-[10px] font-medium text-[var(--c-text-2)] hover:text-[var(--c-text)]"
                  >
                    {copied ? (vi ? 'Đã copy' : 'Copied') : vi ? 'Copy log' : 'Copy log'}
                  </button>
                </div>
              </div>
              <div ref={logRef} className="max-h-[260px] overflow-auto">
                {filteredEvents.length > 0 ? (
                  <table className="w-full min-w-[540px] text-left font-mono text-[11px]">
                    <tbody className="divide-y divide-[var(--c-border)]">
                      {filteredEvents.map((ev, idx) => (
                        <tr key={`${ev.ts}-${ev.job_id}-${idx}`}>
                          <td className="whitespace-nowrap px-4 py-1.5 text-[var(--c-muted)]">
                            {new Date(ev.ts).toLocaleTimeString()}
                          </td>
                          <td className="whitespace-nowrap px-2 py-1.5 font-semibold">
                            <span
                              className={
                                ev.level === 'error'
                                  ? 'text-[var(--c-danger-text)]'
                                  : ev.level === 'warn'
                                    ? 'text-[var(--c-warn-text)]'
                                    : 'text-[var(--c-ok-text)]'
                              }
                            >
                              {ev.level.toUpperCase()}
                            </span>
                          </td>
                          <td className="whitespace-nowrap px-2 py-1.5 text-[var(--c-text-2)]">{ev.job_id}</td>
                          <td className="break-words px-4 py-1.5 text-[var(--c-text)]">{ev.message}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                ) : (
                  <p className="px-4 py-6 text-center font-mono text-xs text-[var(--c-muted)]">
                    {vi ? 'Không có log phù hợp bộ lọc.' : 'No events matching current filter.'}
                  </p>
                )}
              </div>
            </div>
          </div>
        )}
      </main>
    </div>
  )
}

function MetricCard({ label, value }: { label: string; value: string }) {
  return (
    <div className="cryo-panel rounded-xl border border-[var(--c-border)] px-4 py-3">
      <p className="font-mono text-[10px] uppercase tracking-wider text-[var(--c-muted)]">{label}</p>
      <p className="mt-1 font-mono text-lg font-semibold tabular-nums text-[var(--c-text)]">{value}</p>
    </div>
  )
}
