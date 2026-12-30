const RAW_BASE = (import.meta.env.VITE_API_BASE_URL as string | undefined) ?? ''

export const API_BASE_URL = RAW_BASE.trim().replace(/\/+$/, '')

let authTokenGetter: (() => string | null) | null = null

export function setAuthTokenGetter(getter: (() => string | null) | null): void {
  authTokenGetter = getter
}

export function resolveApiUrl(path: string): string {
  if (!path) return API_BASE_URL || '/'
  if (/^https?:\/\//i.test(path)) return path
  const normalized = path.startsWith('/') ? path : `/${path}`
  return API_BASE_URL ? `${API_BASE_URL}${normalized}` : normalized
}

function getAuthHeader(): string | null {
  try {
    const token = authTokenGetter?.() ?? null
    return token && token.trim() ? `Bearer ${token.trim()}` : null
  } catch {
    return null
  }
}

export async function apiFetch(path: string, init: RequestInit = {}): Promise<Response> {
  const headers = new Headers(init.headers)
  const auth = getAuthHeader()
  if (auth && !headers.has('Authorization')) {
    headers.set('Authorization', auth)
  }
  return fetch(resolveApiUrl(path), {
    ...init,
    headers,
  })
}

export interface XhrUploadOptions {
  contentType?: string
  timeoutMs?: number
  headers?: Record<string, string>
  onProgress?: (loaded: number, total: number) => void
}

export function apiXhrUpload(
  path: string,
  body: FormData | Blob,
  opts: XhrUploadOptions = {},
): { promise: Promise<{ status: number; text: string }>; xhr: XMLHttpRequest } {
  const xhr = new XMLHttpRequest()
  xhr.open('POST', resolveApiUrl(path))
  if (opts.timeoutMs) xhr.timeout = opts.timeoutMs
  if (opts.contentType) xhr.setRequestHeader('Content-Type', opts.contentType)
  if (opts.headers) {
    for (const [k, v] of Object.entries(opts.headers)) {
      xhr.setRequestHeader(k, v)
    }
  }

  const auth = getAuthHeader()
  if (auth) xhr.setRequestHeader('Authorization', auth)

  const promise = new Promise<{ status: number; text: string }>((resolve, reject) => {
    if (opts.onProgress) {
      xhr.upload.onprogress = (event) => {
        if (event.lengthComputable && event.total > 0) {
          opts.onProgress?.(event.loaded, event.total)
        }
      }
    }
    xhr.onload = () => resolve({ status: xhr.status, text: xhr.responseText })
    xhr.onerror = () => reject(new Error('Network connection lost.'))
    xhr.ontimeout = () => reject(new Error('Request timed out.'))
    xhr.onabort = () => reject(new Error('Upload cancelled.'))
    xhr.send(body)
  })

  return { promise, xhr }
}
