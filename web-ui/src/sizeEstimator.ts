import { formatBytes } from './api'
import type { GifConvertOptions, MediaCategory } from './types'

export interface LocalMediaMeta {
  durationSec?: number
  width?: number
  height?: number
  fps?: number
}

export interface SizeEstimate {
  minBytes: number
  maxBytes: number
}

const AUDIO_BITRATES_BPS: Record<string, number> = {
  mp3: 192_000,
  m4a: 192_000,
  aac: 192_000,
  ogg: 192_000,
  opus: 128_000,
  flac: 800_000,
  wav: 1_411_200,
}

export function gifQualityToColors(quality: number): number {
  const q = Math.max(1, Math.min(100, quality))
  const colors =
    q <= 30
      ? 16 + (q / 30) * 32
      : q <= 70
        ? 48 + ((q - 30) / 40) * 80
        : 128 + ((q - 70) / 30) * 128
  return Math.max(16, Math.min(256, Math.round(colors)))
}

export function gifQualityToBayerScale(quality: number): number {
  const q = Math.max(1, Math.min(100, quality))
  if (q >= 90) return 2
  if (q >= 70) return 3
  if (q >= 45) return 4
  return 5
}

export function gifLossyForQuality(quality: number): number | null {
  const q = Math.max(1, Math.min(100, quality))
  if (q >= 100) return null
  return Math.max(10, Math.min(200, Math.round((100 - q) * 2)))
}

export function probeLocalMedia(file: File, kind: MediaCategory): Promise<LocalMediaMeta> {
  return new Promise((resolve) => {
    const objectUrl = URL.createObjectURL(file)
    let settled = false
    const done = (meta: LocalMediaMeta) => {
      if (settled) return
      settled = true
      window.clearTimeout(timer)
      URL.revokeObjectURL(objectUrl)
      resolve(meta)
    }
    const timer = window.setTimeout(() => done({}), 2200)

    if (kind === 'image' || kind === 'gif') {
      const img = new Image()
      img.onload = () => done({ width: img.naturalWidth, height: img.naturalHeight })
      img.onerror = () => done({})
      img.src = objectUrl
      return
    }

    if (kind === 'audio') {
      const audio = document.createElement('audio')
      audio.preload = 'metadata'
      audio.onloadedmetadata = () => {
        const d = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : undefined
        done({ durationSec: d })
      }
      audio.onerror = () => done({})
      audio.src = objectUrl
      return
    }

    const video = document.createElement('video')
    video.preload = 'metadata'
    video.muted = true
    video.playsInline = true
    video.onloadedmetadata = () => {
      const base: LocalMediaMeta = {
        durationSec:
          Number.isFinite(video.duration) && video.duration > 0 ? video.duration : undefined,
        width: video.videoWidth > 0 ? video.videoWidth : undefined,
        height: video.videoHeight > 0 ? video.videoHeight : undefined,
      }
      const vWithCb = video as HTMLVideoElement & {
        requestVideoFrameCallback?: (cb: (now: number, meta: { mediaTime: number }) => void) => number
      }
      if (typeof vWithCb.requestVideoFrameCallback !== 'function') {
        done(base)
        return
      }
      let firstTime: number | null = null
      let count = 0
      const fpsGuard = window.setTimeout(() => {
        video.pause()
        done(base)
      }, 600)
      const step = (_now: number, frameMeta: { mediaTime: number }) => {
        if (settled) return
        if (firstTime === null) {
          firstTime = frameMeta.mediaTime
          count = 1
        } else {
          count += 1
          const delta = frameMeta.mediaTime - firstTime
          if (count >= 3 && delta > 0.01) {
            window.clearTimeout(fpsGuard)
            video.pause()
            const rawFps = (count - 1) / delta
            const rounded = Math.round(rawFps * 10) / 10
            done({ ...base, fps: rounded >= 1 && rounded <= 240 ? rounded : undefined })
            return
          }
        }
        vWithCb.requestVideoFrameCallback?.(step)
      }
      vWithCb.requestVideoFrameCallback(step)
      video.play().catch(() => {
        window.clearTimeout(fpsGuard)
        done(base)
      })
    }
    video.onerror = () => done({})
    video.src = objectUrl
  })
}

function parseAspect(ratio: GifConvertOptions['aspectRatio']): [number, number] | null {
  switch (ratio) {
    case '16:9': return [16, 9]
    case '4:3': return [4, 3]
    case '1:1': return [1, 1]
    case '9:16': return [9, 16]
    case '4:5': return [4, 5]
    default: return null
  }
}

export function estimateConvertSize(params: {
  fileSize: number
  sourceExt: string
  kind: MediaCategory
  targetFormat: string
  meta: LocalMediaMeta
  gif?: GifConvertOptions
  hasGifsicle?: boolean
}): SizeEstimate {
  const { fileSize, sourceExt, kind, targetFormat, meta, gif, hasGifsicle = false } = params
  const src = sourceExt.toLowerCase().replace(/^\./, '').replace(/^jpeg$/, 'jpg')
  const tgt = targetFormat.toLowerCase().replace(/^\./, '').replace(/^jpeg$/, 'jpg')

  if (kind === 'image' && src === tgt) {
    return { minBytes: fileSize, maxBytes: fileSize }
  }

  if (kind === 'video' && tgt === 'gif') {
    const duration = Math.min(60, meta.durationSec ?? Math.max(2, Math.min(12, fileSize / (1024 * 1024))))
    let curW = meta.width ?? 640
    let curH = meta.height ?? 360
    const opts: GifConvertOptions = gif ?? {
      sizeMode: 'by_width',
      size: 480,
      cropEnabled: false,
      cropX: 0,
      cropY: 0,
      cropW: curW,
      cropH: curH,
      aspectRatio: 'none',
      aspectMode: 'crop',
      fps: 12,
      method: 'diff_bayer',
      quality: 65,
      loopCount: 0,
    }
    if (opts.cropEnabled && opts.cropW >= 16 && opts.cropH >= 16) {
      curW = Math.min(curW, opts.cropW)
      curH = Math.min(curH, opts.cropH)
    }
    const aspect = parseAspect(opts.aspectRatio)
    if (aspect) {
      const [aw, ah] = aspect
      const targetRatio = aw / ah
      const curRatio = curW / curH
      if (opts.aspectMode === 'pad') {
        if (curRatio > targetRatio) curH = Math.round(curW / targetRatio)
        else curW = Math.round(curH * targetRatio)
      } else {
        if (curRatio > targetRatio) curW = Math.round(curH * targetRatio)
        else curH = Math.round(curW / targetRatio)
      }
    }
    let outW = curW
    let outH = curH
    if (opts.sizeMode === 'by_width') {
      outW = Math.min(opts.size, curW)
      outH = Math.max(2, Math.round(curH * (outW / curW)))
    } else if (opts.sizeMode === 'by_height') {
      outH = Math.min(opts.size, curH)
      outW = Math.max(2, Math.round(curW * (outH / curH)))
    } else if (curW > 1920) {
      outW = 1920
      outH = Math.max(2, Math.round(curH * (1920 / curW)))
    }
    const frames = Math.max(1, duration * opts.fps)
    const colors = gifQualityToColors(opts.quality)
    const colorFactor = 0.38 + 0.62 * (colors / 256)
    const methodFactor =
      opts.method === 'none'
        ? 0.72
        : opts.method === 'diff_bayer'
          ? 0.85
          : opts.method === 'sierra2_4a'
            ? 0.98
            : opts.method === 'full_bayer'
              ? 1.08
              : 1.12
    const lossyFactor =
      hasGifsicle && opts.quality < 100
        ? 0.48 + 0.3 * (opts.quality / 100)
        : 1.0
    const base = frames * outW * outH * 0.115 * colorFactor * methodFactor * lossyFactor
    return {
      minBytes: Math.max(16_000, Math.round(base * 0.7)),
      maxBytes: Math.max(32_000, Math.round(base * 1.25)),
    }
  }

  if ((kind === 'audio' || kind === 'video') && AUDIO_BITRATES_BPS[tgt]) {
    const bps = AUDIO_BITRATES_BPS[tgt]
    if (meta.durationSec && meta.durationSec > 0) {
      const base = (meta.durationSec * bps) / 8
      return {
        minBytes: Math.max(1024, Math.round(base * 0.88)),
        maxBytes: Math.max(2048, Math.round(base * 1.15)),
      }
    }
    const ratio = kind === 'video' ? 0.08 : tgt === 'wav' ? 5.5 : tgt === 'flac' ? 3.2 : 1.0
    const base = fileSize * ratio
    return {
      minBytes: Math.max(1024, Math.round(base * 0.75)),
      maxBytes: Math.max(2048, Math.round(base * 1.25)),
    }
  }

  if (kind === 'video') {
    const [lo, hi] =
      tgt === 'webm' ? [0.6, 0.85] : tgt === 'avi' ? [1.05, 1.35] : [0.92, 1.08]
    return { minBytes: Math.round(fileSize * lo), maxBytes: Math.round(fileSize * hi) }
  }

  if (kind === 'gif') {
    if (tgt === 'mp4') return { minBytes: Math.round(fileSize * 0.15), maxBytes: Math.round(fileSize * 0.32) }
    if (tgt === 'webm') return { minBytes: Math.round(fileSize * 0.12), maxBytes: Math.round(fileSize * 0.28) }
    if (tgt === 'webp') return { minBytes: Math.round(fileSize * 0.45), maxBytes: Math.round(fileSize * 0.72) }
    const pixels = (meta.width ?? 480) * (meta.height ?? 360)
    const pngBase = Math.max(15_000, pixels * 0.7)
    return { minBytes: Math.round(pngBase * 0.7), maxBytes: Math.round(pngBase * 1.3) }
  }

  const pixels = (meta.width ?? 0) * (meta.height ?? 0)
  if (pixels > 0) {
    const bpp =
      tgt === 'bmp' ? 3.0 : tgt === 'tiff' ? 2.6 : tgt === 'png' ? 0.85 : tgt === 'jpg' ? 0.32 : tgt === 'webp' ? 0.26 : 0.08
    const base = tgt === 'ico' ? Math.min(pixels, 256 * 256) * 0.35 : pixels * bpp
    return {
      minBytes: Math.max(2048, Math.round(base * 0.65)),
      maxBytes: Math.max(4096, Math.round(base * 1.3)),
    }
  }
  const ratio = tgt === 'bmp' ? 4.0 : tgt === 'tiff' ? 3.0 : tgt === 'png' ? 1.4 : tgt === 'webp' ? 0.75 : 0.85
  const base = fileSize * ratio
  return { minBytes: Math.max(1024, Math.round(base * 0.7)), maxBytes: Math.max(2048, Math.round(base * 1.3)) }
}

export function formatEstimateRange(est: SizeEstimate): string {
  if (est.minBytes === est.maxBytes) return `~${formatBytes(est.minBytes)}`
  return `~${formatBytes(est.minBytes)} - ${formatBytes(est.maxBytes)}`
}

export interface GifResizeHint {
  willShrink: boolean
  estimatedWidth: number
}

export function estimateGifTargetResize(
  est: SizeEstimate,
  currentWidth: number,
  targetMb: number | null,
): GifResizeHint | null {
  if (!targetMb || targetMb <= 0) return null
  const targetBytes = targetMb * 1024 * 1024
  if (est.maxBytes <= targetBytes) {
    return { willShrink: false, estimatedWidth: currentWidth }
  }
  const ratio = Math.sqrt(targetBytes / est.maxBytes) * 0.9
  const clamped = Math.max(0.35, Math.min(0.9, ratio))
  const w = Math.max(120, Math.floor((currentWidth * clamped) / 2) * 2)
  return { willShrink: w < currentWidth, estimatedWidth: w }
}
