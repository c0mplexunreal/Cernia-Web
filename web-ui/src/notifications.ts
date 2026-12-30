import type { NotificationPrefs, TaskKind, TrackedJob, UiLang } from './types'

const PREFS_KEY = 'cernia_notify_prefs_v1'
const TRACKED_JOBS_KEY = 'cernia_tracked_jobs_v1'
const JOB_TTL_MS = 3 * 60 * 1000
const MAX_TRACKED_JOBS = 12

let sharedAudioCtx: AudioContext | null = null

export function loadNotificationPrefs(): NotificationPrefs {
  const fallback: NotificationPrefs = {
    soundEnabled: true,
    browserNotify: false,
  }
  try {
    const raw = window.localStorage.getItem(PREFS_KEY)
    if (!raw) return fallback
    const parsed = JSON.parse(raw) as Partial<NotificationPrefs>
    return {
      soundEnabled: typeof parsed.soundEnabled === 'boolean' ? parsed.soundEnabled : true,
      browserNotify: typeof parsed.browserNotify === 'boolean' ? parsed.browserNotify : false,
    }
  } catch {
    return fallback
  }
}

export function saveNotificationPrefs(prefs: NotificationPrefs): void {
  try {
    window.localStorage.setItem(
      PREFS_KEY,
      JSON.stringify({
        soundEnabled: Boolean(prefs.soundEnabled),
        browserNotify: Boolean(prefs.browserNotify),
      }),
    )
  } catch {
    // ignore storage quota errors
  }
}

export function loadTrackedJobs(): TrackedJob[] {
  try {
    const raw = window.localStorage.getItem(TRACKED_JOBS_KEY)
    if (!raw) return []
    const parsed = JSON.parse(raw) as unknown
    if (!Array.isArray(parsed)) return []
    const now = Date.now()
    const valid = parsed.filter(
      (item): item is TrackedJob =>
        Boolean(item) &&
        typeof item === 'object' &&
        typeof (item as TrackedJob).token === 'string' &&
        typeof (item as TrackedJob).status === 'string' &&
        typeof (item as TrackedJob).expires_at === 'number' &&
        (item as TrackedJob).expires_at > now,
    )
    if (valid.length !== parsed.length) {
      window.localStorage.setItem(TRACKED_JOBS_KEY, JSON.stringify(valid))
    }
    return valid.slice(0, MAX_TRACKED_JOBS)
  } catch {
    return []
  }
}

export function saveTrackedJobs(jobs: TrackedJob[]): void {
  try {
    const now = Date.now()
    const trimmed = jobs
      .filter((j) => j.expires_at > now)
      .slice(0, MAX_TRACKED_JOBS)
      .map((j) => ({
        ...j,
        preview: j.preview
          ? {
              ...j.preview,
              items: undefined,
            }
          : null,
      }))
    window.localStorage.setItem(TRACKED_JOBS_KEY, JSON.stringify(trimmed))
  } catch {
    // ignore storage quota errors
  }
}

export function createInitialTrackedJob(params: {
  token: string
  kind: TaskKind
  label: string
  message: string
  preview?: TrackedJob['preview']
}): TrackedJob {
  const now = Date.now()
  return {
    token: params.token,
    kind: params.kind,
    label: params.label,
    created_at: now,
    expires_at: now + JOB_TTL_MS,
    status: 'queued',
    progress: 0,
    message: params.message,
    file_id: null,
    download_url: null,
    filename: null,
    original_bytes: null,
    output_bytes: null,
    duration_sec: null,
    discord_sent: false,
    note: null,
    files: null,
    preview: params.preview ?? null,
    dismissed_from_dock: false,
  }
}

export function getTaskKindBadge(kind: TaskKind, lang: UiLang): string {
  const vi = lang === 'vi'
  switch (kind) {
    case 'download':
      return vi ? 'Tải về' : 'Download'
    case 'compress':
      return vi ? 'Nén' : 'Compress'
    case 'convert':
      return vi ? 'Đổi định dạng' : 'Convert'
    case 'upload':
      return 'Discord Job'
  }
}

export type BrowserNotifyState = 'granted' | 'denied' | 'default' | 'unsupported'

export function getBrowserNotificationState(): BrowserNotifyState {
  if (typeof window === 'undefined' || !('Notification' in window)) return 'unsupported'
  return window.Notification.permission
}

export async function requestBrowserNotificationPermission(): Promise<BrowserNotifyState> {
  if (typeof window === 'undefined' || !('Notification' in window)) return 'unsupported'
  if (window.Notification.permission === 'granted') return 'granted'
  if (window.Notification.permission === 'denied') return 'denied'
  try {
    return await window.Notification.requestPermission()
  } catch {
    return window.Notification.permission
  }
}

export function fireBrowserNotification(
  title: string,
  body: string,
  onClick?: () => void,
): void {
  if (typeof window === 'undefined' || !('Notification' in window)) return
  if (window.Notification.permission !== 'granted') return
  try {
    const n = new window.Notification(title, {
      body,
      icon: '/logo.png',
      badge: '/logo.png',
      silent: false,
    })
    n.onclick = () => {
      try {
        window.focus()
      } catch {
        // ignore focus block
      }
      n.close()
      onClick?.()
    }
    window.setTimeout(() => n.close(), 9000)
  } catch {
    // Some mobile browsers require ServiceWorkerRegistration for notifications
  }
}

export function playNotificationSfx(kind: 'done' | 'failed'): void {
  try {
    const AudioCtx =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext
    if (!AudioCtx) return
    if (!sharedAudioCtx) {
      sharedAudioCtx = new AudioCtx()
    }
    if (sharedAudioCtx.state === 'suspended') {
      sharedAudioCtx.resume().catch(() => {})
    }

    const ctx = sharedAudioCtx
    const now = ctx.currentTime

    const playTone = (
      freq: number,
      startOffset: number,
      duration: number,
      peakGain: number,
      type: OscillatorType,
    ) => {
      const osc = ctx.createOscillator()
      const gain = ctx.createGain()
      osc.type = type
      osc.frequency.setValueAtTime(freq, now + startOffset)
      gain.gain.setValueAtTime(0.0001, now + startOffset)
      gain.gain.exponentialRampToValueAtTime(peakGain, now + startOffset + 0.015)
      gain.gain.exponentialRampToValueAtTime(0.0001, now + startOffset + duration)
      osc.connect(gain)
      gain.connect(ctx.destination)
      osc.start(now + startOffset)
      osc.stop(now + startOffset + duration + 0.02)
    }

    if (kind === 'done') {
      playTone(659.25, 0.0, 0.22, 0.11, 'sine')
      playTone(987.77, 0.09, 0.34, 0.13, 'sine')
      playTone(1975.53, 0.09, 0.24, 0.035, 'triangle')
    } else {
      playTone(260, 0.0, 0.16, 0.09, 'triangle')
      playTone(195, 0.13, 0.22, 0.09, 'triangle')
    }
  } catch {
    // Ignore autoplay restriction or missing Web Audio API
  }
}
