import type { ColorMode, RecentJobItem, UiLang } from './types'

const RECENT_KEY = 'cernia_recent_jobs_v1'
const COLOR_MODE_KEY = 'cernia_color_mode_v1'
const LANG_KEY = 'cernia_lang_v1'
const FILE_TTL_MS = 3 * 60 * 1000
const MAX_RECENT = 6

export function loadRecentJobs(): RecentJobItem[] {
  try {
    const raw = window.localStorage.getItem(RECENT_KEY)
    if (!raw) return []
    const parsed = JSON.parse(raw) as unknown
    if (!Array.isArray(parsed)) return []
    const now = Date.now()
    const active = parsed.filter(
      (item): item is RecentJobItem =>
        Boolean(item) &&
        typeof item === 'object' &&
        typeof (item as RecentJobItem).file_id === 'string' &&
        typeof (item as RecentJobItem).download_url === 'string' &&
        typeof (item as RecentJobItem).expires_at === 'number' &&
        (item as RecentJobItem).expires_at > now,
    )
    if (active.length !== parsed.length) {
      window.localStorage.setItem(RECENT_KEY, JSON.stringify(active))
    }
    return active.slice(0, MAX_RECENT)
  } catch {
    return []
  }
}

export function addRecentJob(item: {
  file_id: string
  download_url: string
  filename: string
  output_bytes: number | null
}): RecentJobItem[] {
  const now = Date.now()
  const entry: RecentJobItem = {
    file_id: item.file_id,
    download_url: item.download_url,
    filename: item.filename,
    output_bytes: item.output_bytes,
    created_at: now,
    expires_at: now + FILE_TTL_MS,
  }
  const existing = loadRecentJobs().filter((x) => x.file_id !== item.file_id)
  const next = [entry, ...existing].slice(0, MAX_RECENT)
  try {
    window.localStorage.setItem(RECENT_KEY, JSON.stringify(next))
  } catch {
    // ignore storage quota errors
  }
  return next
}

export function removeRecentJob(fileId: string): RecentJobItem[] {
  const next = loadRecentJobs().filter((x) => x.file_id !== fileId)
  try {
    window.localStorage.setItem(RECENT_KEY, JSON.stringify(next))
  } catch {
    // ignore
  }
  return next
}

export function clearRecentJobs(): void {
  try {
    window.localStorage.removeItem(RECENT_KEY)
  } catch {
    // ignore
  }
}

export function loadColorMode(): ColorMode {
  try {
    const val = window.localStorage.getItem(COLOR_MODE_KEY)
    if (val === 'light' || val === 'dark') return val
  } catch {
    // ignore
  }
  return 'dark'
}

export function saveColorMode(mode: ColorMode): void {
  try {
    window.localStorage.setItem(COLOR_MODE_KEY, mode)
  } catch {
    // ignore
  }
}

export function detectDefaultLang(): UiLang {
  try {
    const langs =
      Array.isArray(navigator.languages) && navigator.languages.length > 0
        ? navigator.languages
        : [navigator.language || '']
    if (langs.some((code) => typeof code === 'string' && code.toLowerCase().startsWith('vi'))) {
      return 'vi'
    }
    const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || ''
    if (tz === 'Asia/Ho_Chi_Minh' || tz === 'Asia/Saigon') {
      return 'vi'
    }
  } catch {
    // ignore locale detection errors
  }
  return 'en'
}

export function loadLang(): UiLang {
  try {
    const val = window.localStorage.getItem(LANG_KEY)
    if (val === 'en' || val === 'vi') return val
  } catch {
    // ignore
  }
  return detectDefaultLang()
}

export function saveLang(lang: UiLang): void {
  try {
    window.localStorage.setItem(LANG_KEY, lang)
  } catch {
    // ignore
  }
}
