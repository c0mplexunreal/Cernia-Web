import { apiFetch, apiXhrUpload } from './apiClient'
import {
  ApiError,
  type AuthMeResponse,
  type BugReportPayload,
  type CompressRequest,
  type ConvertRequest,
  type DownloadRequest,
  type JobStatusResponse,
  type MediaPreview,
  type PlanCatalogResponse,
  type PlanRequestView,
  type PublicConfig,
  type PublicStats,
  type SessionInfo,
} from './types'

const DEFAULT_MAX_MB = 300
const DEFAULT_MAX_DOWNLOAD_MB = 800
const CHUNKED_UPLOAD_THRESHOLD = 12 * 1024 * 1024
const CHUNK_TIMEOUT_MS = 45_000
const CHUNK_MAX_RETRIES = 3

const DEFAULT_ALLOWED_EXTS = [
  '.mp4', '.mov', '.mkv', '.webm', '.avi', '.flv', '.m4v', '.wmv', '.ts', '.gif',
  '.mp3', '.wav', '.ogg', '.m4a', '.flac', '.aac', '.opus', '.wma',
  '.png', '.jpg', '.jpeg', '.webp', '.bmp', '.tiff', '.tif', '.ico',
]

function parseXhrDetail(text: string, fallback: string): string {
  try {
    const parsed = JSON.parse(text) as { detail?: string }
    if (parsed?.detail) return parsed.detail
  } catch {
    // ignore parse failure
  }
  return fallback
}

async function parseErrorMessage(res: Response, fallback: string): Promise<string> {
  try {
    const body = (await res.json()) as { detail?: string }
    if (body?.detail) return body.detail
  } catch {
    // ignore non-JSON body
  }
  return fallback
}

export async function fetchSession(token: string): Promise<SessionInfo> {
  const res = await apiFetch(`/api/session/${encodeURIComponent(token)}`, { cache: 'no-store' })
  if (!res.ok) {
    throw new ApiError(res.status, await parseErrorMessage(res, 'Could not load upload session.'))
  }
  return (await res.json()) as SessionInfo
}

export async function fetchJobStatus(token: string): Promise<JobStatusResponse> {
  const res = await apiFetch(`/api/status/${encodeURIComponent(token)}`, { cache: 'no-store' })
  if (!res.ok) {
    throw new ApiError(res.status, await parseErrorMessage(res, 'Could not check processing status.'))
  }
  return (await res.json()) as JobStatusResponse
}

export async function uploadFileWithProgress(
  token: string,
  file: File,
  onProgress: (percent: number) => void,
): Promise<void> {
  const formData = new FormData()
  formData.append('file', file)
  const { promise } = apiXhrUpload(`/api/upload/${encodeURIComponent(token)}`, formData, {
    onProgress: (loaded, total) => {
      onProgress(Math.min(100, Math.round((loaded / total) * 100)))
    },
  })
  const res = await promise.catch(() => {
    throw new ApiError(0, 'Network connection lost while uploading to the server.')
  })
  if (res.status >= 200 && res.status < 300) {
    onProgress(100)
    return
  }
  throw new ApiError(res.status, parseXhrDetail(res.text, 'File upload failed.'))
}

export async function fetchPublicConfig(): Promise<PublicConfig> {
  try {
    const res = await apiFetch('/api/config', { cache: 'no-store' })
    if (!res.ok) throw new Error('config fetch failed')
    const data = (await res.json()) as Partial<PublicConfig>
    return {
      max_upload_mb: data.max_upload_mb ?? DEFAULT_MAX_MB,
      max_download_mb: data.max_download_mb ?? DEFAULT_MAX_DOWNLOAD_MB,
      max_concurrent_jobs: data.max_concurrent_jobs ?? 3,
      daily_free_jobs: data.daily_free_jobs ?? 20,
      require_ad_after_limit: Boolean(data.require_ad_after_limit),
      allowed_exts:
        data.allowed_exts && data.allowed_exts.length > 0 ? data.allowed_exts : DEFAULT_ALLOWED_EXTS,
      discord_install_url:
        typeof data.discord_install_url === 'string' && data.discord_install_url
          ? data.discord_install_url
          : null,
      features: {
        pinterest: data.features?.pinterest ?? true,
        reddit: data.features?.reddit ?? true,
        pixiv: data.features?.pixiv ?? true,
        spotify: data.features?.spotify ?? true,
        soundcloud: data.features?.soundcloud ?? true,
        gifsicle: Boolean(data.features?.gifsicle),
        gallery_dl: data.features?.gallery_dl,
        cookies_configured: Boolean(data.features?.cookies_configured),
        bug_report: Boolean(data.features?.bug_report),
      },
    }
  } catch {
    return {
      max_upload_mb: DEFAULT_MAX_MB,
      max_download_mb: DEFAULT_MAX_DOWNLOAD_MB,
      max_concurrent_jobs: 3,
      daily_free_jobs: 20,
      require_ad_after_limit: false,
      allowed_exts: DEFAULT_ALLOWED_EXTS,
      discord_install_url: null,
      features: {
        pinterest: true,
        reddit: true,
        pixiv: true,
        spotify: true,
        soundcloud: true,
        gifsicle: false,
        cookies_configured: false,
        bug_report: false,
      },
    }
  }
}

export async function fetchAuthMe(): Promise<AuthMeResponse> {
  const res = await apiFetch('/api/auth/me', {
    credentials: 'same-origin',
    cache: 'no-store',
  })
  if (!res.ok) {
    throw new ApiError(res.status, await parseErrorMessage(res, 'Could not load account status.'))
  }
  return (await res.json()) as AuthMeResponse
}

export async function unlinkOAuthProvider(
  provider: 'discord' | 'google',
): Promise<{ ok: boolean }> {
  const res = await apiFetch('/api/auth/unlink', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ provider }),
  })
  if (!res.ok) {
    throw new ApiError(res.status, await parseErrorMessage(res, 'Could not unlink account.'))
  }
  return (await res.json()) as { ok: boolean }
}

export async function logoutAuth(): Promise<{ ok: boolean }> {
  const res = await apiFetch('/api/auth/logout', {
    method: 'POST',
    credentials: 'same-origin',
  })
  if (!res.ok) {
    throw new ApiError(res.status, await parseErrorMessage(res, 'Could not sign out.'))
  }
  return (await res.json()) as { ok: boolean }
}

export async function fetchPlanCatalog(): Promise<PlanCatalogResponse> {
  const res = await apiFetch('/api/plans/catalog', {
    credentials: 'same-origin',
    cache: 'no-store',
  })
  if (!res.ok) {
    throw new ApiError(res.status, await parseErrorMessage(res, 'Could not load upgrade plans.'))
  }
  return (await res.json()) as PlanCatalogResponse
}

export async function createPlanRequest(payload: {
  target_tier: 'donation' | 'premium'
  amount_note: string
  transfer_note?: string
}): Promise<{ ok: boolean; request: PlanRequestView }> {
  const res = await apiFetch('/api/plans/requests', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  })
  if (!res.ok) {
    throw new ApiError(res.status, await parseErrorMessage(res, 'Could not send request.'))
  }
  return (await res.json()) as { ok: boolean; request: PlanRequestView }
}

export async function fetchMyPlanRequests(): Promise<{ requests: PlanRequestView[] }> {
  const res = await apiFetch('/api/plans/requests/me', {
    credentials: 'same-origin',
    cache: 'no-store',
  })
  if (!res.ok) {
    throw new ApiError(res.status, await parseErrorMessage(res, 'Could not load your requests.'))
  }
  return (await res.json()) as { requests: PlanRequestView[] }
}

export interface UploadProgressInfo {
  percent: number
  loadedBytes?: number
  totalBytes?: number
  speedBps?: number
  savingOnServer?: boolean
  retrying?: boolean
}

interface InflightUpload {
  promise: Promise<string>
  controller: AbortController
  fileId: string | null
  expiresAt: number
  latestInfo: UploadProgressInfo
  listeners: Set<(percent: number, info: UploadProgressInfo) => void>
  activeXhr: XMLHttpRequest | null
  uploadId: string | null
}

const inflightUploads = new WeakMap<File, InflightUpload>()

export function hasReadyPreupload(file: File | null | undefined): boolean {
  if (!file) return false
  const entry = inflightUploads.get(file)
  return Boolean(entry && entry.fileId && entry.expiresAt > Date.now())
}

export function cancelPreupload(file: File | null | undefined): void {
  if (!file) return
  const entry = inflightUploads.get(file)
  if (!entry || entry.fileId) return
  inflightUploads.delete(file)
  entry.controller.abort()
  if (entry.activeXhr) {
    try {
      entry.activeXhr.abort()
    } catch {
      // ignore
    }
  }
  if (entry.uploadId) {
    apiFetch(`/api/chunked-upload/${encodeURIComponent(entry.uploadId)}`, { method: 'DELETE' }).catch(
      () => {},
    )
  }
}

function reportUploadProgress(
  onProgress: (percent: number, info?: UploadProgressInfo) => void,
  startedAt: number,
  loaded: number,
  total: number,
  savingOnServer = false,
): void {
  const pct = total > 0 ? Math.min(100, Math.round((loaded / total) * 100)) : 0
  const elapsedSec = Math.max(0.15, (performance.now() - startedAt) / 1000)
  const speedBps = loaded > 0 ? loaded / elapsedSec : 0
  onProgress(pct, {
    percent: pct,
    loadedBytes: loaded,
    totalBytes: total,
    speedBps,
    savingOnServer: savingOnServer || pct >= 100,
  })
}

export function preuploadFileInBackground(
  file: File,
  onProgress?: (percent: number, info: UploadProgressInfo) => void,
): { promise: Promise<string>; unsubscribe: () => void } {
  const existing = inflightUploads.get(file)
  if (existing && (existing.fileId === null || existing.expiresAt > Date.now())) {
    if (onProgress) {
      existing.listeners.add(onProgress)
      onProgress(existing.latestInfo.percent, existing.latestInfo)
    }
    return {
      promise: existing.promise,
      unsubscribe: () => {
        if (onProgress) existing.listeners.delete(onProgress)
      },
    }
  }

  const controller = new AbortController()
  const listeners = new Set<(percent: number, info: UploadProgressInfo) => void>()
  if (onProgress) listeners.add(onProgress)

  const entry: InflightUpload = {
    promise: Promise.resolve(''),
    controller,
    fileId: null,
    expiresAt: 0,
    latestInfo: {
      percent: 0,
      loadedBytes: 0,
      totalBytes: file.size,
      speedBps: 0,
      savingOnServer: false,
    },
    listeners,
    activeXhr: null,
    uploadId: null,
  }

  const emit = (info: UploadProgressInfo) => {
    entry.latestInfo = info
    entry.listeners.forEach((cb) => cb(info.percent, info))
  }

  const run = async (): Promise<string> => {
    const initRes = await apiFetch('/api/chunked-upload/init', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ filename: file.name, total_bytes: file.size }),
      signal: controller.signal,
    })
    if (!initRes.ok) {
      throw new ApiError(initRes.status, await parseErrorMessage(initRes, 'Could not initialize large file upload.'))
    }
    const { upload_id: uploadId, chunk_size: chunkSize } = (await initRes.json()) as {
      upload_id: string
      chunk_size: number
    }
    entry.uploadId = uploadId

    const startedAt = performance.now()
    let offset = 0

    try {
      while (offset < file.size) {
        if (controller.signal.aborted) {
          throw new ApiError(0, 'Upload cancelled.')
        }
        const end = Math.min(file.size, offset + chunkSize)
        const slice = file.slice(offset, end)
        const baseOffset = offset

        let attempt = 0
        while (true) {
          try {
            const { promise: chunkPromise, xhr } = apiXhrUpload(
              `/api/chunked-upload/${encodeURIComponent(uploadId)}?offset=${baseOffset}`,
              slice,
              {
                contentType: 'application/octet-stream',
                timeoutMs: CHUNK_TIMEOUT_MS,
                onProgress: (eventLoaded) => {
                  const loaded = baseOffset + eventLoaded
                  const cappedPct = Math.min(99, Math.round((loaded / file.size) * 100))
                  const elapsedSec = Math.max(0.15, (performance.now() - startedAt) / 1000)
                  emit({
                    percent: cappedPct,
                    loadedBytes: Math.min(file.size, loaded),
                    totalBytes: file.size,
                    speedBps: loaded / elapsedSec,
                    savingOnServer: false,
                    retrying: attempt > 0,
                  })
                },
              },
            )
            entry.activeXhr = xhr
            const res = await chunkPromise.catch((err: unknown) => {
              throw new ApiError(0, err instanceof Error ? err.message : 'Network error')
            })
            entry.activeXhr = null
            if (res.status < 200 || res.status >= 300) {
              throw new ApiError(res.status, parseXhrDetail(res.text, 'Failed to upload file chunk.'))
            }
            break
          } catch (chunkErr: unknown) {
            entry.activeXhr = null
            if (controller.signal.aborted) throw chunkErr
            const status = chunkErr instanceof ApiError ? chunkErr.status : 0
            const retryable = status === 0 || status >= 500 || status === 429
            attempt += 1
            if (!retryable || attempt > CHUNK_MAX_RETRIES) {
              throw chunkErr
            }
            emit({ ...entry.latestInfo, retrying: true })
            await new Promise((r) => window.setTimeout(r, 800 * attempt))
          }
        }

        offset = end
      }

      emit({
        percent: 100,
        loadedBytes: file.size,
        totalBytes: file.size,
        speedBps: file.size / Math.max(0.15, (performance.now() - startedAt) / 1000),
        savingOnServer: true,
        retrying: false,
      })

      const completeRes = await apiFetch(
        `/api/chunked-upload/${encodeURIComponent(uploadId)}/complete`,
        {
          method: 'POST',
          signal: controller.signal,
        },
      )
      if (!completeRes.ok) {
        throw new ApiError(
          completeRes.status,
          await parseErrorMessage(completeRes, 'Could not finalize uploaded file.'),
        )
      }
      const done = (await completeRes.json()) as { file_id: string }
      entry.fileId = done.file_id
      entry.expiresAt = Date.now() + 25 * 60 * 1000
      return done.file_id
    } catch (err) {
      inflightUploads.delete(file)
      if (entry.uploadId) {
        apiFetch(`/api/chunked-upload/${encodeURIComponent(entry.uploadId)}`, {
          method: 'DELETE',
        }).catch(() => {})
      }
      throw err
    }
  }

  entry.promise = run()
  inflightUploads.set(file, entry)
  return {
    promise: entry.promise,
    unsubscribe: () => {
      if (onProgress) entry.listeners.delete(onProgress)
    },
  }
}

async function uploadFileChunked(
  file: File,
  onProgress: (percent: number, info?: UploadProgressInfo) => void,
): Promise<string> {
  const { promise, unsubscribe } = preuploadFileInBackground(file, (pct, info) =>
    onProgress(pct, info),
  )
  try {
    return await promise
  } finally {
    unsubscribe()
  }
}

async function sendMultipartJob(
  endpoint: string,
  formData: FormData,
  fallbackError: string,
  trackInlineProgress: boolean,
  onProgress: (percent: number, info?: UploadProgressInfo) => void,
): Promise<{ token: string }> {
  const startedAt = performance.now()
  const { promise } = apiXhrUpload(endpoint, formData, {
    onProgress: trackInlineProgress
      ? (loaded, total) => reportUploadProgress(onProgress, startedAt, loaded, total)
      : undefined,
  })
  const res = await promise.catch(() => {
    throw new ApiError(0, 'Network connection lost while uploading to the server.')
  })
  if (res.status >= 200 && res.status < 300) {
    onProgress(100, { percent: 100, savingOnServer: true })
    try {
      const parsed = JSON.parse(res.text) as { token?: string }
      if (parsed?.token) return { token: parsed.token }
    } catch {
      // fall through
    }
  }
  throw new ApiError(res.status, parseXhrDetail(res.text, fallbackError))
}

export async function startCompressWithProgress(
  payload: CompressRequest,
  onProgress: (percent: number, info?: UploadProgressInfo) => void,
): Promise<{ token: string }> {
  let sourceFileId: string | null = null
  if (payload.file.size > CHUNKED_UPLOAD_THRESHOLD) {
    sourceFileId = await uploadFileChunked(payload.file, onProgress)
  }

  const formData = new FormData()
  if (sourceFileId) {
    formData.append('source_file_id', sourceFileId)
  } else {
    formData.append('file', payload.file)
  }
  formData.append('media_type', payload.kind)
  formData.append('target_mb', String(payload.target_mb))

  return sendMultipartJob(
    '/api/compress',
    formData,
    'Failed to compress file.',
    !sourceFileId,
    onProgress,
  )
}

export async function startConvertWithProgress(
  payload: ConvertRequest,
  onProgress: (percent: number, info?: UploadProgressInfo) => void,
): Promise<{ token: string }> {
  let sourceFileId: string | null = null
  if (payload.file.size > CHUNKED_UPLOAD_THRESHOLD) {
    sourceFileId = await uploadFileChunked(payload.file, onProgress)
  }

  const formData = new FormData()
  if (sourceFileId) {
    formData.append('source_file_id', sourceFileId)
  } else {
    formData.append('file', payload.file)
  }
  formData.append('media_type', payload.kind)
  formData.append('target_format', payload.format)
  if (payload.gif) {
    formData.append('gif_size_mode', payload.gif.sizeMode)
    formData.append('gif_size', String(payload.gif.size))
    if (payload.gif.cropEnabled && payload.gif.cropW >= 16 && payload.gif.cropH >= 16) {
      formData.append('gif_crop_x', String(payload.gif.cropX))
      formData.append('gif_crop_y', String(payload.gif.cropY))
      formData.append('gif_crop_w', String(payload.gif.cropW))
      formData.append('gif_crop_h', String(payload.gif.cropH))
    }
    if (payload.gif.aspectRatio !== 'none') {
      formData.append('gif_aspect', payload.gif.aspectRatio)
      formData.append('gif_aspect_mode', payload.gif.aspectMode)
    }
    formData.append('gif_fps', String(payload.gif.fps))
    formData.append('gif_method', payload.gif.method)
    formData.append('gif_quality', String(payload.gif.quality))
    formData.append('gif_loop', String(payload.gif.loopCount))
    if (typeof payload.gif.targetMb === 'number' && payload.gif.targetMb > 0) {
      formData.append('gif_target_mb', String(payload.gif.targetMb))
    }
  }

  return sendMultipartJob(
    '/api/convert',
    formData,
    'Failed to convert file.',
    !sourceFileId,
    onProgress,
  )
}

export async function fetchPublicStats(): Promise<PublicStats | null> {
  try {
    const res = await apiFetch('/api/stats', { cache: 'no-store' })
    if (!res.ok) return null
    return (await res.json()) as PublicStats
  } catch {
    return null
  }
}

export async function startWebDownload(payload: DownloadRequest): Promise<{ token: string }> {
  const res = await apiFetch('/api/download', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  })
  if (!res.ok) {
    throw new ApiError(res.status, await parseErrorMessage(res, 'Could not start media download.'))
  }
  return (await res.json()) as { token: string }
}

export async function submitBugReport(payload: BugReportPayload): Promise<{ ok: boolean; message: string }> {
  const { image, ...rest } = payload
  const res = image
    ? await (() => {
        const fd = new FormData()
        fd.append('category', payload.category)
        fd.append('message', payload.message)
        if (payload.target_url) fd.append('target_url', payload.target_url)
        if (payload.page_path) fd.append('page_path', payload.page_path)
        if (payload.error_detail) fd.append('error_detail', payload.error_detail)
        if (payload.contact) fd.append('contact', payload.contact)
        if (payload.website) fd.append('website', payload.website)
        fd.append('image', image, image.name || 'screenshot.png')
        return apiFetch('/api/report', { method: 'POST', body: fd })
      })()
    : await apiFetch('/api/report', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(rest),
      })
  if (!res.ok) {
    throw new ApiError(res.status, await parseErrorMessage(res, 'Could not send bug report.'))
  }
  return (await res.json()) as { ok: boolean; message: string }
}

export async function fetchMediaPreview(
  url: string,
  signal?: AbortSignal,
  timeoutMs = 25_000,
): Promise<MediaPreview> {
  const localController = new AbortController()
  let timedOut = false
  const onExternalAbort = () => localController.abort()
  if (signal) {
    if (signal.aborted) localController.abort()
    else signal.addEventListener('abort', onExternalAbort, { once: true })
  }
  const timer = window.setTimeout(() => {
    timedOut = true
    localController.abort('timeout')
  }, timeoutMs)
  try {
    const res = await apiFetch(`/api/preview?url=${encodeURIComponent(url)}`, {
      cache: 'no-store',
      signal: localController.signal,
    })
    if (!res.ok) {
      throw new ApiError(res.status, await parseErrorMessage(res, 'Could not load preview for this link.'))
    }
    return (await res.json()) as MediaPreview
  } catch (err) {
    if (timedOut && !signal?.aborted) {
      throw new ApiError(408, 'Request timed out while checking this link. Please try again.')
    }
    throw err
  } finally {
    window.clearTimeout(timer)
    signal?.removeEventListener('abort', onExternalAbort)
  }
}

export function formatDuration(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds))
  const h = Math.floor(total / 3600)
  const m = Math.floor((total % 3600) / 60)
  const s = total % 60
  if (h > 0) {
    return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`
  }
  return `${m}:${String(s).padStart(2, '0')}`
}

export function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${bytes} B`
}
