export type ProcessMode = 'compress' | 'convert'
export type JobState = 'queued' | 'processing' | 'done' | 'failed'
export type MediaCategory = 'video' | 'audio' | 'image' | 'gif'

export interface SessionInfo {
  token: string
  mode: ProcessMode
  target_mb: number | null
  target_format: string | null
  max_upload_mb: number
  allowed_exts: string[]
  expires_in_sec: number
  consumed: boolean
  job_status: JobState | null
}

export interface JobOutputFile {
  file_id: string
  download_url: string
  filename: string
  output_bytes: number
  media_type: string
}

export interface JobStatusResponse {
  token: string
  status: JobState
  progress: number
  message: string
  file_id: string | null
  download_url: string | null
  filename: string | null
  original_bytes: number | null
  output_bytes: number | null
  duration_sec: number | null
  discord_sent: boolean
  note: string | null
  files?: JobOutputFile[] | null
}

export interface DownloadRequest {
  url: string
  platform?: string
  format: string
  selected_indices?: number[]
  all_slides?: boolean
  thumbnail_only?: boolean
}

export interface CompressRequest {
  file: File
  kind: MediaCategory
  target_mb: number
}

export type GifSizeMode = 'by_width' | 'by_height' | 'original'
export type GifMethod =
  | 'diff_bayer'
  | 'full_bayer'
  | 'floyd_steinberg'
  | 'sierra2_4a'
  | 'none'
export type GifAspectRatio = 'none' | '16:9' | '4:3' | '1:1' | '9:16' | '4:5'
export type GifAspectMode = 'crop' | 'pad'

export interface GifConvertOptions {
  sizeMode: GifSizeMode
  size: number
  cropEnabled: boolean
  cropX: number
  cropY: number
  cropW: number
  cropH: number
  aspectRatio: GifAspectRatio
  aspectMode: GifAspectMode
  fps: number
  method: GifMethod
  quality: number
  loopCount: number
  targetMb?: number | null
}

export interface ConvertRequest {
  file: File
  kind: MediaCategory
  format: string
  gif?: GifConvertOptions
}

export interface PublicStats {
  uptime_sec: number
  total_completed: number
  active_jobs: number
  queued_jobs?: number
  formats_count: number
  max_upload_mb: number
  max_download_mb: number
  discord_installs?: number
}

export interface StoredFileMeta {
  file_id: string
  filename: string
  size_bytes: number
  media_type: string
  inline_url: string
}

export interface PublicConfigFeatures {
  pinterest: boolean
  reddit: boolean
  pixiv: boolean
  spotify: boolean
  soundcloud: boolean
  gifsicle: boolean
  gallery_dl?: boolean
  cookies_configured?: boolean
  bug_report?: boolean
}

export type BugReportCategory = 'download' | 'compress' | 'convert' | 'ui' | 'other'

export interface BugReportPayload {
  category: BugReportCategory
  message: string
  target_url?: string
  page_path?: string
  error_detail?: string
  contact?: string
  website?: string
  image?: File | null
}

export interface PublicConfig {
  max_upload_mb: number
  max_download_mb: number
  max_concurrent_jobs: number
  daily_free_jobs: number
  require_ad_after_limit: boolean
  allowed_exts: string[]
  discord_install_url: string | null
  features: PublicConfigFeatures
}

export interface AuthQuotaSnapshot {
  download_used: number
  download_limit: number
  process_used: number
  process_limit: number
}

export interface AuthMeResponse {
  authenticated: boolean
  uid_short: string
  name: string
  plan: string
  plan_label: string
  max_upload_mb: number
  max_download_mb: number
  quota: AuthQuotaSnapshot
  providers: {
    discord: boolean
    google: boolean
  }
  linked: {
    discord: boolean
    google: boolean
  }
}

export interface OpsAccountView {
  account_id: string
  display_name: string
  discord_id: string | null
  google_id: string | null
  tier: string
  plan_id: string
  has_explicit_plan: boolean
  expires_at: string | null
  note: string
  created_at: string
  last_login_at: string
}

export interface PlanCatalogTierView {
  price_display: string
  amount_vnd: number
  duration_days: number
  daily_downloads: number
  daily_process: number
  max_upload_mb: number
  max_download_mb: number
}

export interface PlanCatalogPayment {
  bank_name: string
  account_number: string
  account_holder: string
  qr_image_url: string
  note_prefix: string
}

export interface PlanCatalogResponse {
  enabled: boolean
  currency: string
  payment: PlanCatalogPayment
  tiers: {
    donation: PlanCatalogTierView
    premium: PlanCatalogTierView
  }
  transfer_code: string | null
}

export type PlanRequestStatus = 'pending' | 'approved' | 'rejected'

export interface PlanRequestView {
  request_id: string
  account_id: string
  display_name: string
  target_tier: string
  transfer_code: string
  amount_note: string
  transfer_note: string
  status: PlanRequestStatus
  created_at: string
  reviewed_at: string | null
  admin_note: string
}

export interface MediaPreviewItem {
  index: number
  kind: 'image' | 'video' | 'live_photo' | 'audio'
  thumbnail: string | null
  width: number | null
  height: number | null
  label: string
}

export interface MediaPreview {
  title: string
  thumbnail: string | null
  uploader: string | null
  uploader_url?: string | null
  duration: number | null
  width: number | null
  height: number | null
  fps: number | null
  page_count?: number | null
  media_kind?: 'video' | 'audio' | 'image' | 'gif' | 'album'
  items?: MediaPreviewItem[]
  platform: string | null
}

export type ColorMode = 'dark' | 'light'
export type UiLang = 'en' | 'vi'

export type TaskKind = 'download' | 'compress' | 'convert' | 'upload'

export interface TrackedJob {
  token: string
  kind: TaskKind
  label: string
  created_at: number
  expires_at: number
  status: JobState
  progress: number
  message: string
  file_id: string | null
  download_url: string | null
  filename: string | null
  original_bytes: number | null
  output_bytes: number | null
  duration_sec: number | null
  discord_sent: boolean
  note: string | null
  files?: JobOutputFile[] | null
  preview?: MediaPreview | null
  dismissed_from_dock?: boolean
}

export interface NotificationPrefs {
  soundEnabled: boolean
  browserNotify: boolean
}

export interface JobToast {
  id: string
  token: string
  kind: TaskKind
  variant: 'done' | 'failed'
  title: string
  subtitle: string
  file_id: string | null
  download_url: string | null
  filename: string | null
}

export interface RecentJobItem {
  file_id: string
  download_url: string
  filename: string
  output_bytes: number | null
  created_at: number
  expires_at: number
}

export class ApiError extends Error {
  status: number

  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}
