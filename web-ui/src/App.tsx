import { useCallback, useEffect, useRef, useState } from 'react'
import {
  fetchAuthMe,
  fetchJobStatus,
  fetchPublicConfig,
  fetchPublicStats,
  fetchSession,
  startCompressWithProgress,
  startConvertWithProgress,
  startWebDownload,
  uploadFileWithProgress,
  type UploadProgressInfo,
} from './api'
import { BrandLogo } from './components/BrandLogo'
import { AuthModal, type AuthNotice } from './components/AuthModal'
import { BugReportModal, type BugReportInitialContext } from './components/BugReportModal'
import { CommandPalette, type CommandItem } from './components/CommandPalette'
import { CompressHub } from './components/CompressHub'
import { CompressToolPage } from './components/CompressToolPage'
import { ConvertHub } from './components/ConvertHub'
import { ConvertToolPage } from './components/ConvertToolPage'
import { DownloadHub } from './components/DownloadHub'
import { DropZone } from './components/DropZone'
import { JobToastStack } from './components/JobToastStack'
import { LegalPage } from './components/LegalPage'
import { OpsPage } from './components/OpsPage'
import { PlatformDownloadPage } from './components/PlatformDownloadPage'
import { PlatformIcon } from './components/PlatformIcons'
import { ProgressBar } from './components/ProgressBar'
import { RecentJobsMenu } from './components/RecentJobsMenu'
import { StatusCard } from './components/StatusCard'
import { StudioHub } from './components/StudioHub'
import { TaskDock } from './components/TaskDock'
import { UpgradeModal } from './components/UpgradeModal'
import { VideoToGifPage } from './components/VideoToGifPage'
import { getWebCopy } from './i18n'
import {
  createInitialTrackedJob,
  fireBrowserNotification,
  getTaskKindBadge,
  loadNotificationPrefs,
  loadTrackedJobs,
  playNotificationSfx,
  saveNotificationPrefs,
  saveTrackedJobs,
} from './notifications'
import {
  PLATFORM_SPECS,
  detectDownloadPlatform,
  extractFirstUrl,
  getPlatformSpec,
  isPlatformEnabled,
  type DownloadPlatformId,
} from './platforms'
import {
  addRecentJob,
  clearRecentJobs,
  loadColorMode,
  loadLang,
  loadRecentJobs,
  removeRecentJob,
  saveColorMode,
  saveLang,
} from './recentJobs'
import {
  ApiError,
  type AuthMeResponse,
  type ColorMode,
  type CompressRequest,
  type ConvertRequest,
  type DownloadRequest,
  type JobStatusResponse,
  type JobToast,
  type MediaCategory,
  type MediaPreview,
  type NotificationPrefs,
  type PublicConfigFeatures,
  type PublicStats,
  type RecentJobItem,
  type SessionInfo,
  type TaskKind,
  type TrackedJob,
  type UiLang,
} from './types'

type PagePhase = 'loading' | 'ready' | 'uploading' | 'polling' | 'done' | 'error' | 'expired'
type AppRoute =
  | 'studio'
  | 'download'
  | 'compress'
  | 'convert'
  | 'terms'
  | 'ops'
  | 'upload'
  | 'notfound'

type SidebarGroup = 'download' | 'compress' | 'convert'

interface ParsedRoute {
  route: AppRoute
  platform: DownloadPlatformId | null
  mediaKind: MediaCategory | null
  convertSpecial: 'video-to-gif' | null
  uploadToken: string | null
}

const SUPPORT_SERVER_URL = 'https://discord.gg/WJtaFq7NV6'
const DEFAULT_MAX_MB = 300
const DEFAULT_MAX_DOWNLOAD_MB = 800

function parseMediaCategory(raw: string): MediaCategory | null {
  if (raw === 'video' || raw === 'audio' || raw === 'image' || raw === 'gif') return raw
  return null
}

function parseRoute(pathname: string): ParsedRoute {
  const uploadMatch = pathname.match(/^\/u\/([^/]+)\/?$/)
  if (uploadMatch) {
    return {
      route: 'upload',
      platform: null,
      mediaKind: null,
      convertSpecial: null,
      uploadToken: decodeURIComponent(uploadMatch[1]),
    }
  }

  const clean = pathname.replace(/\/+$/, '') || '/'
  if (clean === '/') {
    return { route: 'studio', platform: null, mediaKind: null, convertSpecial: null, uploadToken: null }
  }
  if (clean === '/download') {
    return { route: 'download', platform: null, mediaKind: null, convertSpecial: null, uploadToken: null }
  }
  const dlMatch = clean.match(/^\/download\/([^/]+)$/)
  if (dlMatch) {
    const slug = dlMatch[1].toLowerCase()
    const spec = PLATFORM_SPECS.find((p) => p.slug === slug)
    if (spec) {
      return { route: 'download', platform: spec.id, mediaKind: null, convertSpecial: null, uploadToken: null }
    }
  }

  if (clean === '/compress') {
    return { route: 'compress', platform: null, mediaKind: null, convertSpecial: null, uploadToken: null }
  }
  const compMatch = clean.match(/^\/compress\/([^/]+)$/)
  if (compMatch) {
    const kind = parseMediaCategory(compMatch[1])
    if (kind) {
      return { route: 'compress', platform: null, mediaKind: kind, convertSpecial: null, uploadToken: null }
    }
  }

  if (clean === '/convert') {
    return { route: 'convert', platform: null, mediaKind: null, convertSpecial: null, uploadToken: null }
  }
  if (clean === '/convert/video-to-gif') {
    return { route: 'convert', platform: null, mediaKind: null, convertSpecial: 'video-to-gif', uploadToken: null }
  }
  const convMatch = clean.match(/^\/convert\/([^/]+)$/)
  if (convMatch) {
    const kind = parseMediaCategory(convMatch[1])
    if (kind) {
      return { route: 'convert', platform: null, mediaKind: kind, convertSpecial: null, uploadToken: null }
    }
  }

  if (clean === '/terms' || clean === '/privacy' || clean === '/legal') {
    return { route: 'terms', platform: null, mediaKind: null, convertSpecial: null, uploadToken: null }
  }

  if (clean === '/ops') {
    return { route: 'ops', platform: null, mediaKind: null, convertSpecial: null, uploadToken: null }
  }

  return { route: 'notfound', platform: null, mediaKind: null, convertSpecial: null, uploadToken: null }
}

function extractQueryParam(key: string): string {
  try {
    return (new URLSearchParams(window.location.search).get(key) ?? '').trim()
  } catch {
    return ''
  }
}

export default function App() {
  const initialPathname = window.location.pathname
  const initialQueryUrl = extractFirstUrl(extractQueryParam('url'))

  const [pathname, setPathname] = useState<string>(() => {
    const initial = parseRoute(initialPathname)
    if (initial.route === 'studio' && /^https?:\/\/\S+/i.test(initialQueryUrl)) {
      const detected = detectDownloadPlatform(initialQueryUrl)
      const next = detected ? `/download/${detected}` : '/download'
      window.history.replaceState(null, '', `${next}?url=${encodeURIComponent(initialQueryUrl)}`)
      return next
    }
    return initialPathname
  })

  const parsed = parseRoute(pathname)
  const {
    route,
    platform: activePlatformId,
    mediaKind: activeMediaKind,
    convertSpecial,
    uploadToken,
  } = parsed
  const activePlatformSpec = activePlatformId ? getPlatformSpec(activePlatformId) : null

  const isMainApp =
    route === 'studio' ||
    route === 'download' ||
    route === 'compress' ||
    route === 'convert' ||
    route === 'terms' ||
    route === 'ops'

  const [phase, setPhase] = useState<PagePhase>(
    route === 'upload' ? 'loading' : isMainApp ? 'ready' : 'error',
  )
  const [injectedUrl, setInjectedUrl] = useState<string>(() =>
    /^https?:\/\/\S+/i.test(initialQueryUrl) ? initialQueryUrl : '',
  )
  const [injectedUrlSeq, setInjectedUrlSeq] = useState(0)
  const [pasteToast, setPasteToast] = useState<string | null>(null)
  const [colorMode, setColorMode] = useState<ColorMode>(() => loadColorMode())
  const [lang, setLang] = useState<UiLang>(() => loadLang())
  const [recentJobs, setRecentJobs] = useState<RecentJobItem[]>(() => loadRecentJobs())
  const [trackedJobs, setTrackedJobs] = useState<TrackedJob[]>(() => loadTrackedJobs())
  const [notifyPrefs, setNotifyPrefs] = useState<NotificationPrefs>(() => loadNotificationPrefs())
  const [jobToasts, setJobToasts] = useState<JobToast[]>([])
  const [unseenDoneCount, setUnseenDoneCount] = useState(0)
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false)
  const [sidebarCollapsed, setSidebarCollapsed] = useState<boolean>(() => {
    try {
      return window.localStorage.getItem('cernia_sidebar_collapsed') === '1'
    } catch {
      return false
    }
  })
  const [paletteOpen, setPaletteOpen] = useState(false)
  const [bugModalOpen, setBugModalOpen] = useState(false)
  const [bugInitial, setBugInitial] = useState<BugReportInitialContext | null>(null)
  const [authModalOpen, setAuthModalOpen] = useState(false)
  const [authNotice, setAuthNotice] = useState<AuthNotice | null>(null)
  const [upgradeModalOpen, setUpgradeModalOpen] = useState(false)
  const [upgradeTab, setUpgradeTab] = useState<'donation' | 'premium'>('donation')
  const openBugReport = useCallback((ctx?: BugReportInitialContext) => {
    setMobileMenuOpen(false)
    setBugInitial(ctx ?? { page_path: window.location.pathname })
    setBugModalOpen(true)
  }, [])
  const openUpgradeModal = useCallback((tab: 'donation' | 'premium' = 'donation') => {
    setMobileMenuOpen(false)
    setUpgradeTab(tab)
    setUpgradeModalOpen(true)
  }, [])
  const [openGroups, setOpenGroups] = useState<Record<SidebarGroup, boolean>>(() => ({
    download: route === 'download' || route === 'studio',
    compress: route === 'compress',
    convert: route === 'convert',
  }))

  const t = getWebCopy(lang)
  const vi = lang === 'vi'

  const [session, setSession] = useState<SessionInfo | null>(null)
  const [stats, setStats] = useState<PublicStats | null>(null)
  const [maxDownloadMb, setMaxDownloadMb] = useState(DEFAULT_MAX_DOWNLOAD_MB)
  const [maxUploadMb, setMaxUploadMb] = useState(DEFAULT_MAX_MB)
  const [authMe, setAuthMe] = useState<AuthMeResponse | null>(null)
  const [features, setFeatures] = useState<PublicConfigFeatures>({
    pinterest: true,
    reddit: true,
    pixiv: true,
    spotify: true,
    soundcloud: true,
    gifsicle: false,
    cookies_configured: false,
    bug_report: false,
  })
  const [activeToken, setActiveToken] = useState<string | null>(uploadToken)
  const [uploadPercent, setUploadPercent] = useState(0)
  const [uploadInfo, setUploadInfo] = useState<UploadProgressInfo | null>(null)
  const [job, setJob] = useState<JobStatusResponse | null>(null)
  const [activePreview, setActivePreview] = useState<MediaPreview | null>(null)
  const [errorMsg, setErrorMsg] = useState<string>(route === 'notfound' ? t.nav.invalidRoute : '')
  const configMaxDownloadMbRef = useRef(DEFAULT_MAX_DOWNLOAD_MB)

  const applyAuthMe = useCallback((me: AuthMeResponse) => {
    setAuthMe(me)
    setMaxUploadMb(me.max_upload_mb)
    setMaxDownloadMb(me.authenticated ? me.max_download_mb : configMaxDownloadMbRef.current)
  }, [])

  const refreshAuth = useCallback(async () => {
    try {
      applyAuthMe(await fetchAuthMe())
    } catch {
      // Keep the last known auth state when the status request fails.
    }
  }, [applyAuthMe])

  const trackedJobsRef = useRef<TrackedJob[]>(trackedJobs)
  trackedJobsRef.current = trackedJobs
  const activeTokenRef = useRef<string | null>(activeToken)
  activeTokenRef.current = activeToken
  const phaseRef = useRef<PagePhase>(phase)
  phaseRef.current = phase
  const notifyPrefsRef = useRef<NotificationPrefs>(notifyPrefs)
  notifyPrefsRef.current = notifyPrefs
  const langRef = useRef<UiLang>(lang)
  langRef.current = lang
  const notifiedTokensRef = useRef<Set<string>>(new Set())

  useEffect(() => {
    saveTrackedJobs(trackedJobs)
  }, [trackedJobs])

  useEffect(() => {
    if (route === 'download' || route === 'compress' || route === 'convert') {
      setOpenGroups((prev) => (prev[route] ? prev : { ...prev, [route]: true }))
    }
  }, [route])

  const toggleGroup = (group: SidebarGroup) => {
    setOpenGroups((prev) => ({ ...prev, [group]: !prev[group] }))
  }

  const updateNotifyPrefs = useCallback((next: NotificationPrefs) => {
    setNotifyPrefs(next)
    saveNotificationPrefs(next)
  }, [])

  const registerTrackedJob = useCallback(
    (params: {
      token: string
      kind: TaskKind
      label: string
      message: string
      preview?: MediaPreview | null
    }) => {
      const entry = createInitialTrackedJob(params)
      setTrackedJobs((prev) => [entry, ...prev.filter((j) => j.token !== params.token)].slice(0, 12))
    },
    [],
  )

  const handleFocusTrackedJob = useCallback((token: string) => {
    const found = trackedJobsRef.current.find((j) => j.token === token)
    if (!found) return
    const asResponse: JobStatusResponse = {
      token: found.token,
      status: found.status,
      progress: found.progress,
      message: found.message,
      file_id: found.file_id,
      download_url: found.download_url,
      filename: found.filename,
      original_bytes: found.original_bytes,
      output_bytes: found.output_bytes,
      duration_sec: found.duration_sec,
      discord_sent: found.discord_sent,
      note: found.note,
      files: found.files,
    }
    setActiveToken(found.token)
    setActivePreview(found.preview ?? null)
    setJob(asResponse)
    if (found.status === 'done') {
      setErrorMsg('')
      setPhase('done')
      setTrackedJobs((prev) =>
        prev.map((j) => (j.token === token ? { ...j, dismissed_from_dock: true } : j)),
      )
    } else if (found.status === 'failed') {
      setErrorMsg(found.message || 'Media processing failed.')
      setPhase('error')
      setTrackedJobs((prev) =>
        prev.map((j) => (j.token === token ? { ...j, dismissed_from_dock: true } : j)),
      )
    } else {
      setErrorMsg('')
      setPhase('polling')
    }
    window.scrollTo({ top: 0, behavior: 'smooth' })
  }, [])

  const handleDismissDockJob = useCallback((token: string) => {
    setTrackedJobs((prev) =>
      prev.map((j) => (j.token === token ? { ...j, dismissed_from_dock: true } : j)),
    )
  }, [])

  const handleDismissToast = useCallback((id: string) => {
    setJobToasts((prev) => prev.filter((item) => item.id !== id))
  }, [])

  useEffect(() => {
    const onVisibility = () => {
      if (!document.hidden) setUnseenDoneCount(0)
    }
    document.addEventListener('visibilitychange', onVisibility)
    return () => document.removeEventListener('visibilitychange', onVisibility)
  }, [])

  useEffect(() => {
    const running = trackedJobs.filter((j) => j.status === 'queued' || j.status === 'processing')
    if (running.length === 1) {
      const only = running[0]
      document.title = `${only.progress}% - ${getTaskKindBadge(only.kind, lang)} - Cernia`
      return
    }
    if (running.length > 1) {
      const avg = Math.round(running.reduce((sum, j) => sum + (j.progress || 0), 0) / running.length)
      document.title =
        lang === 'vi'
          ? `${running.length} tác vụ (${avg}%) - Cernia`
          : `${running.length} tasks (${avg}%) - Cernia`
      return
    }
    if (unseenDoneCount > 0) {
      document.title =
        lang === 'vi' ? `(${unseenDoneCount}) Xong - Cernia` : `(${unseenDoneCount}) Done - Cernia`
      return
    }
    document.title = 'Cernia - Media Studio'
  }, [lang, trackedJobs, unseenDoneCount])

  useEffect(() => {
    document.documentElement.setAttribute('data-theme', colorMode)
    saveColorMode(colorMode)
  }, [colorMode])

  useEffect(() => {
    document.documentElement.lang = lang
  }, [lang])

  useEffect(() => {
    try {
      window.localStorage.setItem('cernia_sidebar_collapsed', sidebarCollapsed ? '1' : '0')
    } catch {
      // ignore storage failure
    }
  }, [sidebarCollapsed])

  const toggleSidebarCollapsed = useCallback(() => {
    setSidebarCollapsed((prev) => !prev)
  }, [])

  useEffect(() => {
    if (!isMainApp) return
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault()
        setPaletteOpen((prev) => !prev)
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'b') {
        e.preventDefault()
        setSidebarCollapsed((prev) => !prev)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [isMainApp])

  useEffect(() => {
    if (!mobileMenuOpen) return
    const prevOverflow = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setMobileMenuOpen(false)
    }
    window.addEventListener('keydown', onKey)
    return () => {
      document.body.style.overflow = prevOverflow
      window.removeEventListener('keydown', onKey)
    }
  }, [mobileMenuOpen])

  const navigate = useCallback((nextPath: string) => {
    setMobileMenuOpen(false)
    window.history.pushState(null, '', nextPath)
    setPathname(nextPath)
    setJob(null)
    setActivePreview(null)
    setActiveToken(null)
    setErrorMsg('')
    setPhase('ready')
    window.scrollTo({ top: 0, behavior: 'auto' })
  }, [])

  const handleSwitchDownloadPlatform = useCallback(
    (id: DownloadPlatformId, url: string) => {
      setInjectedUrl(url)
      setInjectedUrlSeq((n) => n + 1)
      navigate(`/download/${id}`)
    },
    [navigate],
  )

  useEffect(() => {
    const onPopState = () => {
      const next = window.location.pathname
      setPathname(next)
      const nextParsed = parseRoute(next)
      if (nextParsed.route === 'download') {
        const q = extractQueryParam('url')
        if (/^https?:\/\/\S+/i.test(q)) {
          setInjectedUrl(q)
          setInjectedUrlSeq((n) => n + 1)
        }
      }
      if (nextParsed.route !== 'upload' && nextParsed.route !== 'notfound') {
        setJob(null)
        setActivePreview(null)
        setActiveToken(null)
        setErrorMsg('')
        setPhase('ready')
      }
    }
    window.addEventListener('popstate', onPopState)
    return () => window.removeEventListener('popstate', onPopState)
  }, [])

  useEffect(() => {
    const params = new URLSearchParams(window.location.search)
    const linked = params.get('auth_linked')
    const error = params.get('auth_error')
    if (!linked && !error) return
    if (linked === 'discord' || linked === 'google') {
      const label = linked === 'discord' ? 'Discord' : 'Google'
      setAuthNotice({
        kind: 'ok',
        text: lang === 'vi' ? `Đã liên kết tài khoản ${label}.` : `Linked your ${label} account.`,
      })
    } else if (error === 'already_linked') {
      setAuthNotice({
        kind: 'err',
        text:
          lang === 'vi'
            ? 'Tài khoản này đã được liên kết với một tài khoản Cernia khác.'
            : 'This account is already linked to another Cernia account.',
      })
    } else if (error === 'link_session') {
      setAuthNotice({
        kind: 'err',
        text:
          lang === 'vi'
            ? 'Phiên đăng nhập không khớp, vui lòng thử liên kết lại.'
            : 'Your session did not match. Please try linking again.',
      })
    } else if (error === 'link_failed') {
      setAuthNotice({
        kind: 'err',
        text:
          lang === 'vi'
            ? 'Không thể liên kết tài khoản này. Hãy gỡ liên kết cũ trước.'
            : 'Could not link this account. Unlink the existing one first.',
      })
    } else {
      setAuthNotice({
        kind: 'err',
        text: lang === 'vi' ? 'Không thể liên kết tài khoản.' : 'Could not link the account.',
      })
    }
    params.delete('auth_linked')
    params.delete('auth_error')
    const query = params.toString()
    window.history.replaceState(
      null,
      '',
      `${window.location.pathname}${query ? `?${query}` : ''}${window.location.hash}`,
    )
    setAuthModalOpen(true)
  }, [lang])

  useEffect(() => {
    if (!isMainApp) return
    let cancelled = false
    Promise.all([fetchPublicConfig(), fetchAuthMe().catch(() => null)]).then(([cfg, me]) => {
      if (cancelled) return
      setFeatures(cfg.features)
      configMaxDownloadMbRef.current = cfg.max_download_mb
      if (me) {
        applyAuthMe(me)
      } else {
        setMaxUploadMb(cfg.max_upload_mb)
        setMaxDownloadMb(cfg.max_download_mb)
      }
    })
    fetchPublicStats().then((s) => {
      if (!cancelled && s) setStats(s)
    })
    return () => {
      cancelled = true
    }
  }, [isMainApp, route, applyAuthMe])

  useEffect(() => {
    if (!uploadToken) return
    let cancelled = false

    fetchSession(uploadToken)
      .then((info) => {
        if (cancelled) return
        setSession(info)
        if (info.consumed || info.job_status) {
          registerTrackedJob({
            token: uploadToken,
            kind: 'upload',
            label: info.mode === 'compress' ? 'Discord Compress' : 'Discord Convert',
            message: 'Processing...',
          })
          setActiveToken(uploadToken)
          setPhase('polling')
        } else {
          setPhase('ready')
        }
      })
      .catch((err: unknown) => {
        if (cancelled) return
        if (err instanceof ApiError && err.status === 410) {
          setPhase('expired')
          setErrorMsg(err.message)
        } else if (err instanceof ApiError) {
          setPhase('error')
          setErrorMsg(err.message)
        } else {
          setPhase('error')
          setErrorMsg('Could not connect to the Cernia server.')
        }
      })

    return () => {
      cancelled = true
    }
  }, [registerTrackedJob, uploadToken])

  const runningTokensKey = trackedJobs
    .filter((j) => j.status === 'queued' || j.status === 'processing')
    .map((j) => j.token)
    .join(',')

  useEffect(() => {
    if (!runningTokensKey) return
    let cancelled = false
    let timerId: number | undefined

    const pollAll = async () => {
      const running = trackedJobsRef.current.filter(
        (j) => j.status === 'queued' || j.status === 'processing',
      )
      if (running.length === 0) return

      const results = await Promise.all(
        running.map(async (item) => {
          try {
            const status = await fetchJobStatus(item.token)
            return { item, status, expired: false as const, error: false as const }
          } catch (err: unknown) {
            if (err instanceof ApiError && err.status === 404) {
              return { item, status: null, expired: true as const, error: false as const }
            }
            return { item, status: null, expired: false as const, error: true as const }
          }
        }),
      )
      if (cancelled) return

      const expiredTokens = new Set<string>()
      const updatedMap = new Map<string, JobStatusResponse>()
      const newlyFinished: Array<{ item: TrackedJob; status: JobStatusResponse }> = []

      for (const r of results) {
        if (r.expired) {
          expiredTokens.add(r.item.token)
          if (activeTokenRef.current === r.item.token && phaseRef.current === 'polling') {
            setPhase('expired')
            setErrorMsg('This session has expired or no longer exists.')
          }
          continue
        }
        if (!r.status) continue
        updatedMap.set(r.item.token, r.status)

        if (activeTokenRef.current === r.item.token) {
          setJob(r.status)
          if (r.status.status === 'done' && phaseRef.current === 'polling') {
            setPhase('done')
          } else if (r.status.status === 'failed' && phaseRef.current === 'polling') {
            setPhase('error')
            setErrorMsg(r.status.message || 'Media processing failed.')
          }
        }

        if (
          (r.status.status === 'done' || r.status.status === 'failed') &&
          !notifiedTokensRef.current.has(r.item.token)
        ) {
          notifiedTokensRef.current.add(r.item.token)
          newlyFinished.push({ item: r.item, status: r.status })
        }
      }

      if (expiredTokens.size > 0 || updatedMap.size > 0) {
        setTrackedJobs((prev) =>
          prev
            .filter((j) => !expiredTokens.has(j.token))
            .map((j) => {
              const st = updatedMap.get(j.token)
              if (!st) return j
              const isFocusedDone =
                activeTokenRef.current === j.token &&
                (st.status === 'done' || st.status === 'failed')
              return {
                ...j,
                status: st.status,
                progress: st.progress,
                message: st.message,
                file_id: st.file_id,
                download_url: st.download_url,
                filename: st.filename,
                original_bytes: st.original_bytes,
                output_bytes: st.output_bytes,
                duration_sec: st.duration_sec,
                discord_sent: st.discord_sent,
                note: st.note,
                files: st.files,
                dismissed_from_dock: isFocusedDone ? true : j.dismissed_from_dock,
              }
            }),
        )
      }

      for (const { item, status } of newlyFinished) {
        const curLang = langRef.current
        const curVi = curLang === 'vi'
        const prefs = notifyPrefsRef.current
        const isDone = status.status === 'done'
        const isFocused = activeTokenRef.current === item.token && !document.hidden

        if (isDone && status.file_id && status.download_url) {
          setRecentJobs(
            addRecentJob({
              file_id: status.file_id,
              download_url: status.download_url,
              filename: status.filename || item.label || 'cernia_output',
              output_bytes: status.output_bytes,
            }),
          )
        }

        if (prefs.soundEnabled) {
          playNotificationSfx(isDone ? 'done' : 'failed')
        }

        const badge = getTaskKindBadge(item.kind, curLang)
        const title = isDone
          ? curVi
            ? `${badge} đã xong`
            : `${badge} ready`
          : curVi
            ? `${badge} gặp lỗi`
            : `${badge} failed`
        const subtitle = isDone
          ? status.filename || item.label
          : status.message || (curVi ? 'Không thể xử lý file này.' : 'Media processing failed.')

        if (!isFocused) {
          const toastEntry: JobToast = {
            id: `${item.token}-${Date.now()}`,
            token: item.token,
            kind: item.kind,
            variant: isDone ? 'done' : 'failed',
            title,
            subtitle,
            file_id: status.file_id,
            download_url: status.download_url,
            filename: status.filename,
          }
          setJobToasts((prev) =>
            [toastEntry, ...prev.filter((x) => x.token !== item.token)].slice(0, 4),
          )
        }

        if (document.hidden) {
          if (isDone) setUnseenDoneCount((c) => c + 1)
          if (prefs.browserNotify) {
            fireBrowserNotification(title, subtitle, () => handleFocusTrackedJob(item.token))
          }
        }
      }

      const stillRunning = results.some(
        (r) =>
          !r.expired &&
          (!r.status || r.status.status === 'queued' || r.status.status === 'processing'),
      )
      if (!cancelled && stillRunning) {
        timerId = window.setTimeout(pollAll, 1000)
      }
    }

    pollAll()
    return () => {
      cancelled = true
      if (timerId !== undefined) window.clearTimeout(timerId)
    }
  }, [handleFocusTrackedJob, runningTokensKey])

  const isWideWorkspace = phase === 'ready' && isMainApp

  useEffect(() => {
    if (!isWideWorkspace) return
    let toastTimer: number | undefined
    const showToast = (msg: string) => {
      setPasteToast(msg)
      if (toastTimer !== undefined) window.clearTimeout(toastTimer)
      toastTimer = window.setTimeout(() => setPasteToast(null), 2200)
    }

    const onGlobalPaste = (e: ClipboardEvent) => {
      const target = e.target as HTMLElement | null
      if (
        target &&
        (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable)
      ) {
        return
      }
      const clipText = extractFirstUrl(e.clipboardData?.getData('text/plain') ?? '')
      if (/^https?:\/\/\S+/i.test(clipText)) {
        e.preventDefault()
        const detected = detectDownloadPlatform(clipText)
        const targetPlatform =
          detected && isPlatformEnabled(getPlatformSpec(detected), features) ? detected : null
        setInjectedUrl(clipText)
        setInjectedUrlSeq((n) => n + 1)
        navigate(targetPlatform ? `/download/${targetPlatform}` : '/download')
        showToast(t.statusRail.pasteUrl)
      }
    }

    window.addEventListener('paste', onGlobalPaste)
    return () => {
      window.removeEventListener('paste', onGlobalPaste)
      if (toastTimer !== undefined) window.clearTimeout(toastTimer)
    }
  }, [features, isWideWorkspace, navigate, t.statusRail.pasteUrl])

  const toggleColorMode = () => setColorMode((prev) => (prev === 'dark' ? 'light' : 'dark'))

  const toggleLang = () => {
    setLang((prev) => {
      const next: UiLang = prev === 'en' ? 'vi' : 'en'
      saveLang(next)
      return next
    })
  }

  const handleUploadProgress = useCallback((pct: number, info?: UploadProgressInfo) => {
    setUploadPercent(pct)
    setUploadInfo(info ?? { percent: pct, savingOnServer: pct >= 100 })
  }, [])

  const runToolUpload = async (
    fn: (cb: (p: number, info?: UploadProgressInfo) => void) => Promise<{ token: string }>,
    fallback: string,
    meta: { kind: TaskKind; label: string; message: string },
  ) => {
    setJob(null)
    setActivePreview(null)
    setErrorMsg('')
    setUploadPercent(0)
    setUploadInfo(null)
    setPhase('uploading')
    try {
      const res = await fn(handleUploadProgress)
      registerTrackedJob({
        token: res.token,
        kind: meta.kind,
        label: meta.label,
        message: meta.message,
      })
      setActiveToken(res.token)
      setPhase('polling')
    } catch (err: unknown) {
      setActiveToken(null)
      setPhase('error')
      setErrorMsg(err instanceof ApiError ? err.message : fallback)
    }
  }

  const handleUpload = async (file: File) => {
    if (!uploadToken) return
    setPhase('uploading')
    setUploadPercent(0)
    try {
      await uploadFileWithProgress(uploadToken, file, setUploadPercent)
      registerTrackedJob({
        token: uploadToken,
        kind: 'upload',
        label: file.name,
        message: 'Queued for processing...',
      })
      setActiveToken(uploadToken)
      setPhase('polling')
    } catch (err: unknown) {
      if (err instanceof ApiError && err.status === 410) {
        setPhase('expired')
        setErrorMsg(err.message)
      } else if (err instanceof ApiError) {
        setPhase('error')
        setErrorMsg(err.message)
      } else {
        setPhase('error')
        setErrorMsg('File upload failed.')
      }
    }
  }

  const handleWebDownload = async (payload: DownloadRequest, preview: MediaPreview | null) => {
    setJob(null)
    setActivePreview(preview)
    setErrorMsg('')
    setPhase('polling')
    try {
      const res = await startWebDownload(payload)
      const label = preview?.title?.trim() || payload.url.replace(/^https?:\/\//i, '').slice(0, 48)
      registerTrackedJob({
        token: res.token,
        kind: 'download',
        label,
        message: 'Download request queued...',
        preview,
      })
      setActiveToken(res.token)
    } catch (err: unknown) {
      setActiveToken(null)
      setPhase('error')
      setErrorMsg(
        err instanceof ApiError ? err.message : 'Could not send download request to the server.',
      )
    }
  }

  const handleCompress = (payload: CompressRequest) =>
    runToolUpload((cb) => startCompressWithProgress(payload, cb), 'Failed to compress file.', {
      kind: 'compress',
      label: payload.file.name,
      message: 'Compression queued...',
    })

  const handleConvert = (payload: ConvertRequest) =>
    runToolUpload((cb) => startConvertWithProgress(payload, cb), 'Failed to convert file.', {
      kind: 'convert',
      label: payload.file.name,
      message: 'Conversion queued...',
    })

  const resetToCurrentTool = () => {
    setJob(null)
    setActivePreview(null)
    setActiveToken(null)
    setErrorMsg('')
    setPhase('ready')
  }

  const visiblePlatforms = PLATFORM_SPECS.filter((p) => isPlatformEnabled(p, features))

  const compressChildren: { kind: MediaCategory; path: string; label: string }[] = [
    { kind: 'video', path: '/compress/video', label: vi ? 'Video' : 'Video' },
    { kind: 'audio', path: '/compress/audio', label: vi ? 'Âm thanh' : 'Audio' },
    { kind: 'image', path: '/compress/image', label: vi ? 'Ảnh' : 'Image' },
    { kind: 'gif', path: '/compress/gif', label: 'GIF' },
  ]

  const convertChildren: { id: string; path: string; label: string }[] = [
    { id: 'video', path: '/convert/video', label: vi ? 'Video' : 'Video' },
    { id: 'audio', path: '/convert/audio', label: vi ? 'Âm thanh' : 'Audio' },
    { id: 'image', path: '/convert/image', label: vi ? 'Ảnh' : 'Image' },
    { id: 'gif', path: '/convert/gif', label: 'GIF' },
    { id: 'video-to-gif', path: '/convert/video-to-gif', label: vi ? 'Video sang GIF' : 'Video to GIF' },
  ]

  const commandItems: CommandItem[] = [
    {
      id: 'nav-studio',
      group: 'workspace',
      code: '00',
      title: t.nav.studio,
      subtitle: vi ? 'Trang tổng quan Cernia Media Studio' : 'Cernia Media Studio overview',
      keywords: 'home studio hub overview',
      onSelect: () => navigate('/'),
    },
    ...visiblePlatforms.map((spec) => ({
      id: `nav-dl-${spec.id}`,
      group: 'workspace' as const,
      code: 'DL',
      title: `${spec.label} Download`,
      subtitle: vi ? spec.descVi : spec.descEn,
      keywords: `download ${spec.id} ${spec.label.toLowerCase()}`,
      onSelect: () => navigate(`/download/${spec.slug}`),
    })),
    ...compressChildren.map((item) => ({
      id: `nav-comp-${item.kind}`,
      group: 'workspace' as const,
      code: 'CMP',
      title: vi ? `Nén ${item.label}` : `Compress ${item.label}`,
      subtitle: item.path,
      keywords: `compress nen ${item.kind} ${item.label.toLowerCase()}`,
      onSelect: () => navigate(item.path),
    })),
    ...convertChildren.map((item) => ({
      id: `nav-conv-${item.id}`,
      group: 'workspace' as const,
      code: 'CVT',
      title: item.id === 'video-to-gif' ? item.label : vi ? `Đổi định dạng ${item.label}` : `Convert ${item.label}`,
      subtitle: item.path,
      keywords: `convert doi dinh dang ${item.id} ${item.label.toLowerCase()}`,
      onSelect: () => navigate(item.path),
    })),
    {
      id: 'act-theme',
      group: 'action',
      code: 'THEME',
      title:
        colorMode === 'dark'
          ? vi
            ? 'Chuyển giao diện Sáng'
            : 'Switch to Light Mode'
          : vi
            ? 'Chuyển giao diện Tối'
            : 'Switch to Dark Mode',
      subtitle: vi ? 'Đổi tông Cryo Dark / Light' : 'Toggle Cryo Dark or Light theme',
      keywords: 'theme dark light mode color',
      onSelect: toggleColorMode,
    },
    {
      id: 'act-lang',
      group: 'action',
      code: lang === 'en' ? 'VI' : 'EN',
      title: lang === 'en' ? 'Chuyển sang Tiếng Việt' : 'Switch to English',
      subtitle: vi ? 'Đổi ngôn ngữ giao diện EN / VI' : 'Toggle interface language',
      keywords: 'language english vietnamese en vi',
      onSelect: toggleLang,
    },
    {
      id: 'act-terms',
      group: 'action',
      code: 'LEGAL',
      title: t.nav.termsPrivacy,
      subtitle: vi ? 'Điều khoản & Chính sách bảo mật' : 'Terms of Service and Privacy Policy',
      keywords: 'terms privacy legal policy',
      onSelect: () => navigate('/terms'),
    },
  ]

  const routeBadge: Record<AppRoute, string> = {
    studio: '00 // STUDIO',
    download: activePlatformSpec
      ? `01 // ${activePlatformSpec.label.toUpperCase()}`
      : '01 // DOWNLOAD',
    compress: activeMediaKind
      ? `02 // COMPRESS ${activeMediaKind.toUpperCase()}`
      : '02 // COMPRESS',
    convert:
      convertSpecial === 'video-to-gif'
        ? '03 // VIDEO -> GIF'
        : activeMediaKind
          ? `03 // CONVERT ${activeMediaKind.toUpperCase()}`
          : '03 // CONVERT',
    terms: 'LEGAL // TERMS',
    ops: 'OPS // MONITOR',
    upload: 'UPLOAD',
    notfound: '404',
  }

  const taskBadge = session
    ? session.mode === 'compress' && session.target_mb !== null
      ? `Compress ~${session.target_mb} MB`
      : `To ${(session.target_format ?? '').toUpperCase()}${
          session.target_mb !== null ? ` (~${session.target_mb} MB)` : ''
        }`
    : null

  const planDotClass =
    authMe?.plan === 'developer'
      ? 'bg-[var(--c-ok)]'
      : authMe?.plan === 'premium'
        ? 'bg-[var(--c-warn)]'
        : authMe?.plan === 'donation'
          ? 'bg-[var(--c-accent)]'
          : 'bg-[var(--c-muted)]'

  const doneActionLabel =
    route === 'download'
      ? t.doneActions.download
      : route === 'compress'
        ? t.doneActions.compress
        : route === 'convert'
          ? t.doneActions.convert
          : t.doneActions.studio

  const cirnoStatus =
    phase === 'uploading'
      ? t.statusRail.uploading(uploadPercent)
      : phase === 'polling'
        ? job?.status === 'processing'
          ? t.statusRail.processing(job.progress)
          : t.statusRail.queued
        : phase === 'done'
          ? t.statusRail.done
          : phase === 'error' || phase === 'expired'
            ? t.statusRail.error
            : route === 'download'
              ? t.statusRail.download
              : route === 'compress'
                ? t.statusRail.compress
                : route === 'convert'
                  ? t.statusRail.convert
                  : t.statusRail.studio

  const statusDotClass =
    phase === 'error' || phase === 'expired'
      ? 'bg-[var(--c-danger)]'
      : phase === 'uploading' || phase === 'polling'
        ? 'bg-[var(--c-accent)]'
        : 'bg-[var(--c-ok)]'

  const renderNavTree = (compact = false) => (
    <div className="space-y-1.5">
      <button
        type="button"
        onClick={() => navigate('/')}
        aria-label={t.nav.studio}
        data-tooltip={compact ? t.nav.studio : undefined}
        className={`flex w-full cursor-pointer items-center rounded-xl border text-left text-[13px] font-semibold transition-colors ${
          compact ? 'cernia-tip-right justify-center px-0 py-2.5' : 'gap-3 px-3 py-2.5'
        } ${
          route === 'studio'
            ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-text)]'
            : 'border-transparent text-[var(--c-muted)] hover:bg-[var(--c-surface-hover)] hover:text-[var(--c-text)]'
        }`}
      >
        <svg className={`h-[19px] w-[19px] shrink-0 ${route === 'studio' ? 'text-[var(--c-accent-text)]' : 'text-[var(--c-muted)]'}`} fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
          <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={1.9} d="M4 6a2 2 0 012-2h2a2 2 0 012 2v2a2 2 0 01-2 2H6a2 2 0 01-2-2V6zm10 0a2 2 0 012-2h2a2 2 0 012 2v2a2 2 0 01-2 2h-2a2 2 0 01-2-2V6zM4 16a2 2 0 012-2h2a2 2 0 012 2v2a2 2 0 01-2 2H6a2 2 0 01-2-2v-2zm10 0a2 2 0 012-2h2a2 2 0 012 2v2a2 2 0 01-2 2h-2a2 2 0 01-2-2v-2z" />
        </svg>
        {!compact && <span className="min-w-0 flex-1 truncate">{t.nav.studio}</span>}
        {!compact && (
          <span className={`font-mono text-[11px] ${route === 'studio' ? 'text-[var(--c-accent-text)]' : 'text-[var(--c-muted)]/60'}`}>
            00
          </span>
        )}
      </button>

      {compact ? (
        <div className="my-3 h-px bg-[var(--c-border)]" />
      ) : (
        <div className="my-3.5 flex items-center gap-2 px-0">
          <span className="font-mono text-[10px] font-semibold uppercase tracking-[0.2em] text-[var(--c-muted)]">
            {t.studio.workspacesLabel}
          </span>
          <span className="h-px flex-1 bg-[var(--c-border)]" />
        </div>
      )}

      <div className="space-y-0.5">
        <button
          type="button"
          onClick={() => (compact ? navigate('/download') : toggleGroup('download'))}
          aria-expanded={!compact && openGroups.download}
          aria-label={t.nav.download}
          data-tooltip={compact ? t.nav.download : undefined}
          className={`flex w-full cursor-pointer items-center rounded-xl border text-left text-[13px] font-semibold transition-colors ${
            compact ? 'cernia-tip-right justify-center px-0 py-2.5' : 'gap-3 px-3 py-2.5'
          } ${
            route === 'download' && (!activePlatformId || compact)
              ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-text)]'
              : 'border-transparent text-[var(--c-muted)] hover:bg-[var(--c-surface-hover)] hover:text-[var(--c-text)]'
          }`}
        >
          <svg className={`h-[19px] w-[19px] shrink-0 ${route === 'download' ? 'text-[var(--c-accent-text)]' : 'text-[var(--c-muted)]'}`} fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
            <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={1.9} d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4" />
          </svg>
          {!compact && <span className="min-w-0 flex-1 truncate">{t.nav.download}</span>}
          {!compact && (
            <svg
              className={`h-4 w-4 shrink-0 transition-transform duration-200 ${openGroups.download ? 'rotate-180' : ''}`}
              fill="none"
              viewBox="0 0 24 24"
              stroke="currentColor"
              aria-hidden="true"
            >
              <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M19 9l-7 7-7-7" />
            </svg>
          )}
        </button>
        {!compact && (
          <div className="cernia-accordion" data-open={openGroups.download ? 'true' : 'false'}>
            <div className="cernia-accordion-inner">
              <div className="ml-4 mt-0.5 space-y-0.5 border-l border-[var(--c-border)] pl-2.5 pb-1">
                {visiblePlatforms.map((spec) => {
                  const active = route === 'download' && activePlatformId === spec.id
                  return (
                    <button
                      key={spec.id}
                      type="button"
                      onClick={() => navigate(`/download/${spec.slug}`)}
                      className={`flex w-full cursor-pointer items-center gap-2.5 rounded-lg border px-2.5 py-2 text-left text-xs font-medium transition-colors ${
                        active
                          ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-text)]'
                          : 'border-transparent text-[var(--c-muted)] hover:bg-[var(--c-surface-hover)] hover:text-[var(--c-text)]'
                      }`}
                    >
                      <PlatformIcon id={spec.id} className={`h-4 w-4 shrink-0 ${spec.iconClass}`} />
                      <span className="truncate">{spec.label}</span>
                    </button>
                  )
                })}
              </div>
            </div>
          </div>
        )}
      </div>

      <div className="space-y-0.5">
        <button
          type="button"
          onClick={() => (compact ? navigate('/compress') : toggleGroup('compress'))}
          aria-expanded={!compact && openGroups.compress}
          aria-label={t.nav.compress}
          data-tooltip={compact ? t.nav.compress : undefined}
          className={`flex w-full cursor-pointer items-center rounded-xl border text-left text-[13px] font-semibold transition-colors ${
            compact ? 'cernia-tip-right justify-center px-0 py-2.5' : 'gap-3 px-3 py-2.5'
          } ${
            route === 'compress' && (!activeMediaKind || compact)
              ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-text)]'
              : 'border-transparent text-[var(--c-muted)] hover:bg-[var(--c-surface-hover)] hover:text-[var(--c-text)]'
          }`}
        >
          <svg className={`h-[19px] w-[19px] shrink-0 ${route === 'compress' ? 'text-[var(--c-accent-text)]' : 'text-[var(--c-muted)]'}`} fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
            <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={1.9} d="M13 10V3L4 14h7v7l9-11h-7z" />
          </svg>
          {!compact && <span className="min-w-0 flex-1 truncate">{t.nav.compress}</span>}
          {!compact && (
            <svg
              className={`h-4 w-4 shrink-0 transition-transform duration-200 ${openGroups.compress ? 'rotate-180' : ''}`}
              fill="none"
              viewBox="0 0 24 24"
              stroke="currentColor"
              aria-hidden="true"
            >
              <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M19 9l-7 7-7-7" />
            </svg>
          )}
        </button>
        {!compact && (
          <div className="cernia-accordion" data-open={openGroups.compress ? 'true' : 'false'}>
            <div className="cernia-accordion-inner">
              <div className="ml-4 mt-0.5 space-y-0.5 border-l border-[var(--c-border)] pl-2.5 pb-1">
                {compressChildren.map((item) => {
                  const active = route === 'compress' && activeMediaKind === item.kind
                  return (
                    <button
                      key={item.path}
                      type="button"
                      onClick={() => navigate(item.path)}
                      className={`flex w-full cursor-pointer items-center justify-between rounded-lg border px-2.5 py-2 text-left text-xs font-medium transition-colors ${
                        active
                          ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-text)]'
                          : 'border-transparent text-[var(--c-muted)] hover:bg-[var(--c-surface-hover)] hover:text-[var(--c-text)]'
                      }`}
                    >
                      <span className="truncate">{item.label}</span>
                    </button>
                  )
                })}
              </div>
            </div>
          </div>
        )}
      </div>

      <div className="space-y-0.5">
        <button
          type="button"
          onClick={() => (compact ? navigate('/convert') : toggleGroup('convert'))}
          aria-expanded={!compact && openGroups.convert}
          aria-label={t.nav.convert}
          data-tooltip={compact ? t.nav.convert : undefined}
          className={`flex w-full cursor-pointer items-center rounded-xl border text-left text-[13px] font-semibold transition-colors ${
            compact ? 'cernia-tip-right justify-center px-0 py-2.5' : 'gap-3 px-3 py-2.5'
          } ${
            route === 'convert' && ((!activeMediaKind && !convertSpecial) || compact)
              ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-text)]'
              : 'border-transparent text-[var(--c-muted)] hover:bg-[var(--c-surface-hover)] hover:text-[var(--c-text)]'
          }`}
        >
          <svg className={`h-[19px] w-[19px] shrink-0 ${route === 'convert' ? 'text-[var(--c-accent-text)]' : 'text-[var(--c-muted)]'}`} fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
            <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={1.9} d="M8 7h12m0 0l-4-4m4 4l-4 4m0 6H4m0 0l4 4m-4-4l4-4" />
          </svg>
          {!compact && <span className="min-w-0 flex-1 truncate">{t.nav.convert}</span>}
          {!compact && (
            <svg
              className={`h-4 w-4 shrink-0 transition-transform duration-200 ${openGroups.convert ? 'rotate-180' : ''}`}
              fill="none"
              viewBox="0 0 24 24"
              stroke="currentColor"
              aria-hidden="true"
            >
              <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M19 9l-7 7-7-7" />
            </svg>
          )}
        </button>
        {!compact && (
          <div className="cernia-accordion" data-open={openGroups.convert ? 'true' : 'false'}>
            <div className="cernia-accordion-inner">
              <div className="ml-4 mt-0.5 space-y-0.5 border-l border-[var(--c-border)] pl-2.5 pb-1">
                {convertChildren.map((item) => {
                  const active =
                    route === 'convert' &&
                    (item.id === 'video-to-gif'
                      ? convertSpecial === 'video-to-gif'
                      : activeMediaKind === item.id)
                  return (
                    <button
                      key={item.path}
                      type="button"
                      onClick={() => navigate(item.path)}
                      className={`flex w-full cursor-pointer items-center justify-between rounded-lg border px-2.5 py-2 text-left text-xs font-medium transition-colors ${
                        active
                          ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-text)]'
                          : 'border-transparent text-[var(--c-muted)] hover:bg-[var(--c-surface-hover)] hover:text-[var(--c-text)]'
                      }`}
                    >
                      <span className="truncate">{item.label}</span>
                    </button>
                  )
                })}
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  )

  const sidebarFooterItems: {
    id: string
    label: string
    iconPath: string
    href?: string
    onClick?: () => void
    active?: boolean
    external?: boolean
  }[] = [
    {
      id: 'donate',
      label: vi ? 'Ủng hộ' : 'Donate',
      iconPath:
        'M4.318 6.318a4.5 4.5 0 000 6.364L12 20.364l7.682-7.682a4.5 4.5 0 00-6.364-6.364L12 7.636l-1.318-1.318a4.5 4.5 0 00-6.364 0z',
      onClick: () => openUpgradeModal('donation'),
    },
    {
      id: 'pro',
      label: vi ? 'Nâng cấp Pro' : 'Upgrade to Pro',
      iconPath:
        'M11.049 2.927c.3-.921 1.603-.921 1.902 0l1.519 4.674a1 1 0 00.95.69h4.915c.969 0 1.371 1.24.588 1.81l-3.976 2.888a1 1 0 00-.363 1.118l1.518 4.674c.3.922-.755 1.688-1.538 1.118l-3.976-2.888a1 1 0 00-1.176 0l-3.976 2.888c-.783.57-1.838-.197-1.538-1.118l1.518-4.674a1 1 0 00-.363-1.118l-3.976-2.888c-.784-.57-.38-1.81.588-1.81h4.914a1 1 0 00.951-.69l1.519-4.674z',
      onClick: () => openUpgradeModal('premium'),
    },
    {
      id: 'support',
      label: t.nav.supportServer,
      iconPath:
        'M8 10h.01M12 10h.01M16 10h.01M21 12c0 4.418-4.03 8-9 8a9.863 9.863 0 01-4.255-.949L3 20l1.395-3.72C3.512 15.042 3 13.574 3 12c0-4.418 4.03-8 9-8s9 3.582 9 8z',
      href: SUPPORT_SERVER_URL,
      external: true,
    },
    {
      id: 'bug',
      label: vi ? 'Báo lỗi' : 'Report bug',
      iconPath:
        'M12 9v2m0 4h.01M5.07 19h13.86a2 2 0 001.73-3L13.73 4a2 2 0 00-3.46 0L3.34 16a2 2 0 001.73 3z',
      onClick: () => openBugReport(),
    },
    {
      id: 'terms',
      label: t.nav.termsPrivacy,
      iconPath:
        'M9 12h6m-6 4h6m2 5H7a2 2 0 01-2-2V5a2 2 0 012-2h5.586a1 1 0 01.707.293l5.414 5.414a1 1 0 01.293.707V19a2 2 0 01-2 2z',
      onClick: () => navigate('/terms'),
      active: route === 'terms',
    },
  ]

  const renderFooterItems = (compact = false) => (
    <div className={compact ? 'flex flex-col items-center gap-2' : 'space-y-1'}>
      {sidebarFooterItems.map((item) => {
        const icon = (
          <svg
            className={`h-4 w-4 shrink-0 ${
              item.active ? 'text-[var(--c-accent-text)]' : 'text-[var(--c-muted)]'
            }`}
            fill="none"
            viewBox="0 0 24 24"
            stroke="currentColor"
            aria-hidden="true"
          >
            <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={1.9} d={item.iconPath} />
          </svg>
        )
        const baseCls = compact
          ? `cernia-tip-right flex h-9 w-9 cursor-pointer items-center justify-center rounded-xl transition ${
              item.active
                ? 'bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                : 'text-[var(--c-text-2)] hover:bg-[var(--c-surface-hover)] hover:text-[var(--c-text)]'
            }`
          : `flex w-full cursor-pointer items-center gap-3 rounded-xl px-3 py-2 text-left font-medium transition ${
              item.active
                ? 'bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                : 'text-[var(--c-text-2)] hover:bg-[var(--c-surface-hover)] hover:text-[var(--c-text)]'
            }`

        if (item.href) {
          return (
            <a
              key={item.id}
              href={item.href}
              target="_blank"
              rel="noopener noreferrer"
              aria-label={item.label}
              data-tooltip={compact ? item.label : undefined}
              className={baseCls}
            >
              {icon}
              {!compact && <span className="min-w-0 flex-1 truncate">{item.label}</span>}
              {!compact && item.external && (
                <span aria-hidden="true" className="font-mono text-[11px] text-[var(--c-muted)]">
                  ↗
                </span>
              )}
            </a>
          )
        }

        return (
          <button
            key={item.id}
            type="button"
            onClick={item.onClick}
            aria-label={item.label}
            data-tooltip={compact ? item.label : undefined}
            className={baseCls}
          >
            {icon}
            {!compact && <span className="min-w-0 flex-1 truncate">{item.label}</span>}
          </button>
        )
      })}
    </div>
  )

  if (route === 'ops') {
    return <OpsPage lang={lang} onBackStudio={() => navigate('/')} />
  }

  return (
    <div className="cryo-dot-grid relative flex min-h-screen overflow-x-clip">
      <BugReportModal
        open={bugModalOpen}
        lang={lang}
        enabled={Boolean(features.bug_report)}
        initial={bugInitial}
        onClose={() => setBugModalOpen(false)}
      />
      <AuthModal
        open={authModalOpen}
        lang={lang}
        auth={authMe}
        notice={authNotice}
        onClose={() => {
          setAuthModalOpen(false)
          setAuthNotice(null)
        }}
        onAuthChanged={refreshAuth}
        onOpenUpgrade={() => {
          setAuthModalOpen(false)
          setAuthNotice(null)
          setUpgradeTab('premium')
          setUpgradeModalOpen(true)
        }}
      />
      <UpgradeModal
        open={upgradeModalOpen}
        initialTab={upgradeTab}
        lang={lang}
        auth={authMe}
        onClose={() => setUpgradeModalOpen(false)}
        onOpenAuth={() => {
          setUpgradeModalOpen(false)
          setAuthModalOpen(true)
        }}
      />

      <CommandPalette
        open={paletteOpen}
        lang={lang}
        items={commandItems}
        onClose={() => setPaletteOpen(false)}
      />

      {isMainApp && (
        <aside
          className={`cernia-sidebar-transition fixed inset-y-0 left-0 z-30 hidden flex-col justify-between border-r border-[var(--c-border)] bg-[var(--c-topbar)] lg:flex ${
            sidebarCollapsed ? 'w-[72px] overflow-visible' : 'w-[264px] overflow-x-hidden'
          }`}
        >
          <div className="flex min-h-0 flex-1 flex-col">
            <div
              className={`flex h-16 shrink-0 items-center border-b border-[var(--c-border)] ${
                sidebarCollapsed ? 'justify-center px-2' : 'justify-between px-4'
              }`}
            >
              <button
                type="button"
                onClick={() => navigate('/')}
                aria-label="CERNIA Media Studio"
                title={sidebarCollapsed ? undefined : 'CERNIA Media Studio'}
                data-tooltip={sidebarCollapsed ? 'CERNIA Media Studio' : undefined}
                className={`flex cursor-pointer items-center gap-3 text-left ${
                  sidebarCollapsed ? 'cernia-tip-right' : ''
                }`}
              >
                <div className="flex aspect-square h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-[var(--c-border-strong)] bg-[var(--c-surface-2)] p-1.5 text-[var(--c-text)]">
                  <BrandLogo className="h-full w-full" />
                </div>
                {!sidebarCollapsed && (
                  <div className="flex flex-col">
                    <span className="font-display text-[15px] font-bold leading-none tracking-tight text-[var(--c-text)]">
                      CERNIA
                    </span>
                    <span className="mt-1 font-mono text-[9.5px] font-medium uppercase tracking-widest text-[var(--c-accent-text)]">
                      MEDIA STUDIO
                    </span>
                  </div>
                )}
              </button>
              {!sidebarCollapsed && (
                <button
                  type="button"
                  onClick={toggleSidebarCollapsed}
                  title={vi ? 'Thu gọn menu (Ctrl+B)' : 'Collapse sidebar (Ctrl+B)'}
                  aria-label={vi ? 'Thu gọn menu' : 'Collapse sidebar'}
                  className="flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-muted)] transition hover:border-[var(--c-accent-border)] hover:text-[var(--c-text)]"
                >
                  <svg className="h-4 w-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                    <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M15 19l-7-7 7-7" />
                  </svg>
                </button>
              )}
            </div>

            {sidebarCollapsed && (
              <div className="flex shrink-0 justify-center border-b border-[var(--c-border)] py-2">
                <button
                  type="button"
                  onClick={toggleSidebarCollapsed}
                  aria-label={vi ? 'Mở rộng menu' : 'Expand sidebar'}
                  data-tooltip={vi ? 'Mở rộng menu (Ctrl+B)' : 'Expand sidebar (Ctrl+B)'}
                  className="cernia-tip-right flex h-8 w-8 cursor-pointer items-center justify-center rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-muted)] transition hover:border-[var(--c-accent-border)] hover:text-[var(--c-text)]"
                >
                  <svg className="h-4 w-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                    <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M9 5l7 7-7 7" />
                  </svg>
                </button>
              </div>
            )}

            <nav
              aria-label="Cernia Sidebar"
              className={
                sidebarCollapsed
                  ? 'flex-1 overflow-visible px-3 py-4'
                  : 'cernia-sidebar-scroll flex-1 overflow-y-auto overflow-x-hidden pl-4 pr-[11px] pt-4 pb-6'
              }
            >
              {renderNavTree(sidebarCollapsed)}
            </nav>
          </div>

          <div
            className={`shrink-0 border-t border-[var(--c-border)] text-xs ${
              sidebarCollapsed ? 'p-3' : 'space-y-2 px-4 py-3'
            }`}
          >
            {!sidebarCollapsed && (
              <div className="flex items-center justify-between rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)] px-3 py-2 font-mono text-[11px]">
                <span className="inline-flex items-center gap-1.5 font-semibold text-[var(--c-ok-text)]">
                  <span className="h-1.5 w-1.5 rounded-full bg-[var(--c-ok)]" />
                  ONLINE
                </span>
                <span className="tabular-nums text-[var(--c-muted)]">
                  {stats ? stats.total_completed.toLocaleString('en-US') : '--'}{' '}
                  {vi ? 'lượt' : 'jobs'}
                </span>
              </div>
            )}
            {renderFooterItems(sidebarCollapsed)}
          </div>
        </aside>
      )}

      {isMainApp && (
        <div
          aria-hidden={!mobileMenuOpen}
          className={`fixed inset-0 z-50 flex lg:hidden ${
            mobileMenuOpen ? 'pointer-events-auto' : 'pointer-events-none'
          }`}
        >
          <div
            aria-hidden="true"
            onClick={() => setMobileMenuOpen(false)}
            className={`cernia-drawer-backdrop fixed inset-0 bg-black/70 ${
              mobileMenuOpen ? 'opacity-100' : 'opacity-0'
            }`}
          />
          <aside
            className={`cernia-drawer-panel relative z-10 flex h-full w-72 max-w-[84vw] flex-col justify-between border-r border-[var(--c-border)] bg-[var(--c-surface)] ${
              mobileMenuOpen ? 'translate-x-0' : '-translate-x-full'
            }`}
          >
            <div className="flex min-h-0 flex-1 flex-col">
              <div className="flex h-16 items-center justify-between border-b border-[var(--c-border)] px-4">
                <div className="flex items-center gap-2.5">
                  <div className="flex aspect-square h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-[var(--c-border-strong)] bg-[var(--c-surface-2)] p-1.5 text-[var(--c-text)]">
                    <BrandLogo className="h-full w-full" />
                  </div>
                  <span className="font-display text-base font-bold tracking-tight text-[var(--c-text)]">
                    CERNIA
                  </span>
                </div>
                <button
                  type="button"
                  onClick={() => setMobileMenuOpen(false)}
                  aria-label="Close menu"
                  className="flex h-9 w-9 cursor-pointer items-center justify-center rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-text-2)]"
                >
                  <svg className="h-4 w-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                    <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M6 18L18 6M6 6l12 12" />
                  </svg>
                </button>
              </div>

              <nav
                aria-label="Mobile Drawer Navigation"
                className="cernia-sidebar-scroll flex-1 overflow-y-auto overflow-x-hidden p-3.5 pb-6"
              >
                {renderNavTree(false)}
              </nav>
            </div>

            <div className="border-t border-[var(--c-border)] p-3 text-xs">
              {renderFooterItems(false)}
            </div>
          </aside>
        </div>
      )}

      <div
        className={`cernia-sidebar-transition relative z-10 flex min-w-0 flex-1 flex-col ${
          isMainApp ? (sidebarCollapsed ? 'lg:pl-[72px]' : 'lg:pl-[264px]') : ''
        }`}
      >
        <header className="sticky top-0 z-30 border-b border-[var(--c-border)] bg-[var(--c-topbar)]">
          <div className="mx-auto flex h-16 w-full max-w-[1320px] items-center justify-between gap-3 px-4 sm:px-6 lg:px-10">
            <div className="flex min-w-0 items-center gap-2.5">
              {isMainApp && (
                <button
                  type="button"
                  onClick={() => setMobileMenuOpen(true)}
                  aria-label="Open menu"
                  className="inline-flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text)] transition hover:border-[var(--c-accent-border)] lg:hidden"
                >
                  <svg className="h-4 w-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                    <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M4 6h16M4 12h16M4 18h16" />
                  </svg>
                </button>
              )}

              <button
                type="button"
                onClick={() => isMainApp && navigate('/')}
                className={`flex shrink-0 items-center gap-2 lg:hidden ${isMainApp ? 'cursor-pointer' : 'cursor-default'}`}
              >
                <div className="flex aspect-square h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-[var(--c-border-strong)] bg-[var(--c-surface-2)] p-1 text-[var(--c-text)]">
                  <BrandLogo className="h-full w-full" />
                </div>
                <span className="font-display text-sm font-bold tracking-tight text-[var(--c-text)]">
                  CERNIA
                </span>
              </button>

              <div className="hidden items-center gap-2 lg:flex">
                <span className="font-mono text-[11px] font-semibold tracking-wider text-[var(--c-muted)]">
                  CERNIA
                </span>
                <span aria-hidden="true" className="text-[var(--c-border-strong)]">/</span>
                <span className="font-mono text-[11px] font-semibold tracking-wider text-[var(--c-accent-text)]">
                  {routeBadge[route]}
                </span>
              </div>

              {isMainApp && (
                <button
                  type="button"
                  onClick={() => setPaletteOpen(true)}
                  title={vi ? 'Tìm kiếm nhanh (Ctrl+K)' : 'Quick search (Ctrl+K)'}
                  className="hidden h-8 cursor-pointer items-center gap-2 rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] px-2.5 text-xs text-[var(--c-muted)] transition hover:border-[var(--c-accent-border)] hover:text-[var(--c-text)] md:inline-flex"
                >
                  <svg className="h-3.5 w-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                    <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M21 21l-4.35-4.35M17 11a6 6 0 11-12 0 6 6 0 0112 0z" />
                  </svg>
                  <span className="hidden xl:inline">{vi ? 'Tìm kiếm nhanh...' : 'Quick search...'}</span>
                  <kbd className="rounded border border-[var(--c-border-strong)] bg-[var(--c-surface-2)] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--c-accent-text)]">
                    Ctrl+K
                  </kbd>
                </button>
              )}

              {taskBadge && (
                <span className="hidden items-center gap-1.5 rounded-lg border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] px-2.5 py-1 font-mono text-[11px] font-semibold text-[var(--c-accent-text)] sm:inline-flex">
                  <span className="h-1.5 w-1.5 rounded-full bg-[var(--c-accent)]" />
                  {taskBadge}
                </span>
              )}
            </div>

            <div className="flex shrink-0 items-center gap-1 sm:gap-1.5">
              <RecentJobsMenu
                lang={lang}
                items={recentJobs}
                trackedJobs={trackedJobs}
                prefs={notifyPrefs}
                onUpdatePrefs={updateNotifyPrefs}
                onFocusJob={handleFocusTrackedJob}
                onRemove={(id) => setRecentJobs(removeRecentJob(id))}
                onClear={() => {
                  clearRecentJobs()
                  setRecentJobs([])
                }}
              />

              <button
                type="button"
                onClick={toggleLang}
                title={lang === 'en' ? 'Chuyển sang Tiếng Việt' : 'Switch to English'}
                aria-label={lang === 'en' ? 'Switch to Vietnamese' : 'Switch to English'}
                className="inline-flex h-8 cursor-pointer items-center justify-center rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] px-2 font-mono text-[11px] font-semibold text-[var(--c-text-2)] transition hover:border-[var(--c-accent-border)] hover:text-[var(--c-accent-text)] sm:px-2.5"
              >
                {lang === 'en' ? 'EN' : 'VI'}
              </button>

              <button
                type="button"
                onClick={() => {
                  setAuthNotice(null)
                  setAuthModalOpen(true)
                }}
                title={
                  authMe?.authenticated
                    ? `${authMe.name} • ${authMe.plan_label}`
                    : vi
                      ? 'Đăng nhập'
                      : 'Sign in'
                }
                aria-label={
                  authMe?.authenticated
                    ? vi
                      ? 'Tài khoản'
                      : 'Account'
                    : vi
                      ? 'Đăng nhập'
                      : 'Sign in'
                }
                className="inline-flex h-8 max-w-[140px] cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] px-2 text-xs font-semibold text-[var(--c-text-2)] transition hover:border-[var(--c-accent-border)] hover:text-[var(--c-accent-text)] sm:px-2.5"
              >
                {authMe?.authenticated ? (
                  <>
                    <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${planDotClass}`} />
                    <span className="truncate">{authMe.name || authMe.uid_short}</span>
                  </>
                ) : (
                  <span className="truncate">{vi ? 'Đăng nhập' : 'Sign in'}</span>
                )}
              </button>

              <button
                type="button"
                onClick={toggleColorMode}
                title={`Switch to ${colorMode === 'dark' ? 'Light' : 'Dark'} mode`}
                aria-label={`Switch to ${colorMode === 'dark' ? 'Light' : 'Dark'} mode`}
                className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] px-2 text-xs font-medium text-[var(--c-text-2)] transition hover:border-[var(--c-border-strong)] hover:text-[var(--c-text)] sm:px-2.5"
              >
                {colorMode === 'dark' ? (
                  <svg className="h-3.5 w-3.5 text-[var(--c-accent-text)]" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                    <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M12 3v1m0 16v1m8.66-9h-1M4.34 12h-1m15.07-6.07l-.7.7M6.34 17.66l-.7.7m12.73 0l-.7-.7M6.34 6.34l-.7-.7M12 7a5 5 0 100 10 5 5 0 000-10z" />
                  </svg>
                ) : (
                  <svg className="h-3.5 w-3.5 text-[var(--c-primary)]" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
                    <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M21 12.79A9 9 0 1111.21 3 7 7 0 0021 12.79z" />
                  </svg>
                )}
                <span className="hidden sm:inline">{colorMode === 'dark' ? t.nav.light : t.nav.dark}</span>
              </button>
            </div>
          </div>
        </header>

        <main
          className={`mx-auto flex w-full max-w-[1320px] flex-1 flex-col px-4 pt-5 pb-[calc(1.75rem+env(safe-area-inset-bottom))] sm:px-6 sm:py-8 lg:px-10 ${
            isWideWorkspace ? 'justify-start' : 'justify-center'
          }`}
        >
          <div className={`mx-auto w-full ${isWideWorkspace ? 'max-w-full' : 'max-w-2xl'}`}>
            {phase === 'loading' && (
              <div className="cryo-panel flex flex-col items-center justify-center gap-3 rounded-xl py-12 text-sm text-[var(--c-muted)]">
                <div className="h-6 w-6 animate-spin rounded-full border-2 border-[var(--c-border-strong)] border-t-[var(--c-accent)]" />
                <span>{t.nav.checkingSession}</span>
              </div>
            )}

            {phase === 'ready' && route === 'upload' && session && (
              <div className="cryo-panel rounded-xl p-4 sm:p-5">
                <DropZone
                  lang={lang}
                  maxUploadMb={session.max_upload_mb}
                  allowedExts={session.allowed_exts}
                  onSubmit={handleUpload}
                />
              </div>
            )}

            {phase === 'ready' && route === 'studio' && (
              <StudioHub
                lang={lang}
                stats={stats}
                maxUploadMb={maxUploadMb}
                maxDownloadMb={maxDownloadMb}
                features={features}
                planLabel={authMe?.plan_label ?? 'Free Plan'}
                onNavigate={navigate}
              />
            )}

            {phase === 'ready' && route === 'download' && !activePlatformSpec && (
              <DownloadHub
                lang={lang}
                maxDownloadMb={maxDownloadMb}
                features={features}
                onSelectPlatform={(id) => navigate(`/download/${id}`)}
              />
            )}

            {phase === 'ready' && route === 'download' && activePlatformSpec && (
              <PlatformDownloadPage
                key={activePlatformSpec.id}
                platform={activePlatformSpec}
                lang={lang}
                maxDownloadMb={maxDownloadMb}
                features={features}
                initialUrl={injectedUrl}
                initialUrlSeq={injectedUrlSeq}
                onBackToHub={() => navigate('/download')}
                onSwitchPlatform={handleSwitchDownloadPlatform}
                onSubmit={handleWebDownload}
                onReportBug={(ctx) =>
                  openBugReport({ category: 'download', ...ctx })
                }
              />
            )}

            {phase === 'ready' && route === 'compress' && !activeMediaKind && (
              <CompressHub
                lang={lang}
                maxUploadMb={maxUploadMb}
                onSelect={(kind) => navigate(`/compress/${kind}`)}
              />
            )}

            {phase === 'ready' && route === 'compress' && activeMediaKind && (
              <CompressToolPage
                key={activeMediaKind}
                kind={activeMediaKind}
                lang={lang}
                maxUploadMb={maxUploadMb}
                onBackToHub={() => navigate('/compress')}
                onSubmit={handleCompress}
              />
            )}

            {phase === 'ready' && route === 'convert' && !activeMediaKind && !convertSpecial && (
              <ConvertHub
                lang={lang}
                maxUploadMb={maxUploadMb}
                onSelect={(target) => navigate(`/convert/${target}`)}
              />
            )}

            {phase === 'ready' && route === 'convert' && convertSpecial === 'video-to-gif' && (
              <VideoToGifPage
                lang={lang}
                maxUploadMb={maxUploadMb}
                hasGifsicle={features.gifsicle}
                onBackToHub={() => navigate('/convert')}
                onSubmit={handleConvert}
              />
            )}

            {phase === 'ready' && route === 'convert' && activeMediaKind && (
              <ConvertToolPage
                key={activeMediaKind}
                kind={activeMediaKind}
                lang={lang}
                maxUploadMb={maxUploadMb}
                onBackToHub={() => navigate('/convert')}
                onOpenVideoToGif={() => navigate('/convert/video-to-gif')}
                onSubmit={handleConvert}
              />
            )}

            {phase === 'ready' && route === 'terms' && (
              <LegalPage
                lang={lang}
                maxUploadMb={maxUploadMb}
                maxDownloadMb={maxDownloadMb}
                onBack={() => navigate('/')}
              />
            )}

            {(phase === 'uploading' || phase === 'polling') && (
              <ProgressBar
                lang={lang}
                phase={phase}
                uploadPercent={uploadPercent}
                uploadInfo={uploadInfo}
                jobStatus={job?.status}
                jobProgress={job?.progress ?? 0}
                message={job?.message}
                preview={activePreview}
                onRunInBackground={isMainApp && phase === 'polling' ? resetToCurrentTool : undefined}
                otherRunningCount={Math.max(
                  0,
                  trackedJobs.filter(
                    (j) =>
                      (j.status === 'queued' || j.status === 'processing') &&
                      j.token !== activeToken,
                  ).length,
                )}
              />
            )}

            {phase === 'done' && job && (
              <StatusCard
                lang={lang}
                variant="done"
                title={t.doneActions.titleDone}
                message={job.message}
                job={job}
                preview={activePreview}
                actionLabel={isMainApp ? doneActionLabel : undefined}
                onAction={isMainApp ? resetToCurrentTool : undefined}
              />
            )}

            {phase === 'expired' && (
              <StatusCard
                lang={lang}
                variant="expired"
                title={t.doneActions.titleExpired}
                message={errorMsg}
                actionLabel={isMainApp ? t.doneActions.studio : undefined}
                onAction={isMainApp ? () => navigate('/') : undefined}
              />
            )}

            {phase === 'error' && (
              <StatusCard
                lang={lang}
                variant="error"
                title={t.doneActions.titleError}
                message={route === 'notfound' ? t.nav.invalidRoute : errorMsg}
                actionLabel={isMainApp ? t.doneActions.tryAgain : t.doneActions.openStudio}
                onAction={
                  isMainApp
                    ? resetToCurrentTool
                    : () => {
                        window.location.href = '/'
                      }
                }
                extraFooter={
                  isMainApp ? (
                    <button
                      type="button"
                      onClick={() =>
                        openBugReport({
                          category:
                            route === 'compress'
                              ? 'compress'
                              : route === 'convert'
                                ? 'convert'
                                : 'download',
                          page_path: pathname,
                          error_detail: errorMsg,
                        })
                      }
                      className="cursor-pointer rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-4 py-2.5 text-xs font-semibold text-[var(--c-danger-text)] transition hover:brightness-110"
                    >
                      {vi ? 'Báo lỗi này' : 'Report this issue'}
                    </button>
                  ) : undefined
                }
              />
            )}
          </div>
        </main>

        {pasteToast && (
          <div
            role="status"
            aria-live="polite"
            className="fixed top-[4.5rem] left-1/2 z-50 w-max max-w-[calc(100vw-2rem)] -translate-x-1/2 rounded-lg border border-[var(--c-accent-border)] bg-[var(--c-popover)] px-3.5 py-2 text-center font-mono text-xs font-medium text-[var(--c-accent-text)] shadow-lg"
          >
            {pasteToast}
          </div>
        )}

        <JobToastStack
          lang={lang}
          toasts={jobToasts}
          onDismiss={handleDismissToast}
          onFocusJob={handleFocusTrackedJob}
        />

        {isMainApp && (
          <TaskDock
            lang={lang}
            jobs={trackedJobs}
            focusedToken={activeToken}
            isFocusedActive={phase === 'polling' || phase === 'done' || phase === 'error'}
            onFocusJob={handleFocusTrackedJob}
            onDismissJob={handleDismissDockJob}
          />
        )}

        <footer className="relative z-20 border-t border-[var(--c-border)] bg-[var(--c-topbar)] pb-[env(safe-area-inset-bottom)]">
          <div className="mx-auto flex min-h-9 w-full max-w-[1320px] flex-wrap items-center justify-between gap-x-4 gap-y-1 px-6 py-1.5 text-[11px] lg:px-10">
            <div className="flex min-w-0 items-center gap-2">
              <span className={`h-2 w-2 shrink-0 rounded-full ${statusDotClass}`} />
              <span className="truncate text-[var(--c-text-2)]">{cirnoStatus}</span>
            </div>

            <div className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[11px] font-medium lg:hidden">
              <a
                href="/terms"
                onClick={(e) => {
                  if (isMainApp) {
                    e.preventDefault()
                    navigate('/terms')
                  }
                }}
                className="text-[var(--c-accent-text)] underline decoration-[var(--c-accent-border)] underline-offset-3"
              >
                {t.nav.termsPrivacy}
              </a>
            </div>
          </div>
        </footer>
      </div>
    </div>
  )
}
