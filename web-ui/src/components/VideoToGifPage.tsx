import { useMemo, useRef, useState, type ChangeEvent, type DragEvent, type FormEvent } from 'react'
import { formatBytes, formatDuration } from '../api'
import {
  estimateConvertSize,
  estimateGifTargetResize,
  formatEstimateRange,
  gifLossyForQuality,
  gifQualityToBayerScale,
  gifQualityToColors,
  probeLocalMedia,
  type LocalMediaMeta,
} from '../sizeEstimator'
import type {
  ConvertRequest,
  GifAspectMode,
  GifAspectRatio,
  GifMethod,
  GifSizeMode,
  UiLang,
} from '../types'

interface VideoToGifPageProps {
  lang: UiLang
  maxUploadMb: number
  hasGifsicle?: boolean
  disabled?: boolean
  onBackToHub: () => void
  onSubmit: (payload: ConvertRequest) => void
}

const MAX_GIF_DURATION_SEC = 60
const ASPECT_OPTIONS: { value: GifAspectRatio; labelEn: string; labelVi: string }[] = [
  { value: 'none', labelEn: 'No', labelVi: 'Không' },
  { value: '16:9', labelEn: '16:9', labelVi: '16:9' },
  { value: '4:3', labelEn: '4:3', labelVi: '4:3' },
  { value: '1:1', labelEn: '1:1', labelVi: '1:1' },
  { value: '9:16', labelEn: '9:16', labelVi: '9:16' },
  { value: '4:5', labelEn: '4:5', labelVi: '4:5' },
]

const METHOD_OPTIONS: { value: GifMethod; labelEn: string; labelVi: string }[] = [
  {
    value: 'diff_bayer',
    labelEn: 'Frame-diff optimization (Compact)',
    labelVi: 'Tối ưu khung hình (Nhẹ)',
  },
  {
    value: 'sierra2_4a',
    labelEn: 'Balanced color blending',
    labelVi: 'Cân bằng màu sắc',
  },
  {
    value: 'floyd_steinberg',
    labelEn: 'Smooth gradients',
    labelVi: 'Mịn chuyển sắc',
  },
  {
    value: 'full_bayer',
    labelEn: 'High-motion clarity',
    labelVi: 'Chuyển động nhanh',
  },
  {
    value: 'none',
    labelEn: 'Animation / Crisp UI (Lightest)',
    labelVi: 'Hoạt hình / Nét cứng (Nhẹ nhất)',
  },
]

const GIF_PRESETS: {
  id: 'light' | 'balanced' | 'sharp'
  labelVi: string
  labelEn: string
  size: number
  fps: number
  quality: number
  method: GifMethod
}[] = [
  { id: 'light', labelVi: 'Siêu nhẹ', labelEn: 'Ultra light', size: 360, fps: 10, quality: 45, method: 'diff_bayer' },
  { id: 'balanced', labelVi: 'Cân bằng', labelEn: 'Balanced', size: 480, fps: 12, quality: 65, method: 'diff_bayer' },
  { id: 'sharp', labelVi: 'Sắc nét', labelEn: 'Sharp', size: 640, fps: 15, quality: 85, method: 'sierra2_4a' },
]

const TARGET_MB_CHIPS: (number | null)[] = [null, 1, 2, 5, 8, 10]

export function VideoToGifPage({
  lang,
  maxUploadMb,
  hasGifsicle = false,
  disabled = false,
  onBackToHub,
  onSubmit,
}: VideoToGifPageProps) {
  const vi = lang === 'vi'
  const inputRef = useRef<HTMLInputElement | null>(null)
  const [file, setFile] = useState<File | null>(null)
  const [meta, setMeta] = useState<LocalMediaMeta>({})
  const [sizeMode, setSizeMode] = useState<GifSizeMode>('by_width')
  const [size, setSize] = useState(480)
  const [cropEnabled, setCropEnabled] = useState(false)
  const [cropX, setCropX] = useState(0)
  const [cropY, setCropY] = useState(0)
  const [cropW, setCropW] = useState(480)
  const [cropH, setCropH] = useState(360)
  const [aspectRatio, setAspectRatio] = useState<GifAspectRatio>('none')
  const [aspectMode, setAspectMode] = useState<GifAspectMode>('crop')
  const [fps, setFps] = useState(12)
  const [method, setMethod] = useState<GifMethod>('diff_bayer')
  const [quality, setQuality] = useState(65)
  const [loopCount, setLoopCount] = useState(0)
  const [targetMb, setTargetMb] = useState<number | null>(null)
  const [customTargetMb, setCustomTargetMb] = useState('')
  const [dragging, setDragging] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const pickFile = (candidate: File | null) => {
    setError(null)
    if (!candidate) return
    if (candidate.size <= 0) {
      setError(vi ? 'Tệp đang trống.' : 'Selected file is empty.')
      return
    }
    if (candidate.size > maxUploadMb * 1024 * 1024) {
      setError(
        vi
          ? `Tệp vượt giới hạn tối đa ${maxUploadMb} MB.`
          : `File exceeds the maximum limit of ${maxUploadMb} MB.`,
      )
      return
    }
    setFile(candidate)
    setMeta({})
    probeLocalMedia(candidate, 'video').then((info) => {
      setMeta(info)
      if (info.width && info.height) {
        setCropX(0)
        setCropY(0)
        setCropW(info.width)
        setCropH(info.height)
      }
    })
  }

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault()
    setDragging(false)
    if (disabled) return
    pickFile(e.dataTransfer.files?.[0] ?? null)
  }

  const handleChange = (e: ChangeEvent<HTMLInputElement>) => {
    pickFile(e.target.files?.[0] ?? null)
  }

  const tooLong = Boolean(meta.durationSec && meta.durationSec > MAX_GIF_DURATION_SEC)
  const gifOptions = useMemo(
    () => ({
      sizeMode,
      size: Math.max(160, Math.min(1280, Math.round(size || 480))),
      cropEnabled,
      cropX: Math.max(0, Math.round(cropX || 0)),
      cropY: Math.max(0, Math.round(cropY || 0)),
      cropW: Math.max(16, Math.round(cropW || 16)),
      cropH: Math.max(16, Math.round(cropH || 16)),
      aspectRatio,
      aspectMode,
      fps: Math.max(5, Math.min(30, Math.round(fps || 12))),
      method,
      quality: Math.max(1, Math.min(100, Math.round(quality || 65))),
      loopCount: Math.max(0, Math.min(100, Math.round(loopCount || 0))),
      targetMb,
    }),
    [sizeMode, size, cropEnabled, cropX, cropY, cropW, cropH, aspectRatio, aspectMode, fps, method, quality, loopCount, targetMb],
  )

  const estimate = useMemo(() => {
    if (!file) return null
    const ext = file.name.split('.').pop() ?? 'mp4'
    return estimateConvertSize({
      fileSize: file.size,
      sourceExt: ext,
      kind: 'video',
      targetFormat: 'gif',
      meta,
      gif: gifOptions,
      hasGifsicle,
    })
  }, [file, meta, gifOptions, hasGifsicle])

  const handleSubmit = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    setError(null)
    if (!file) {
      setError(vi ? 'Hãy chọn một file video trước.' : 'Please select a video file first.')
      return
    }
    if (tooLong) {
      setError(
        vi
          ? `Video dài hơn ${MAX_GIF_DURATION_SEC} giây. Hãy chọn clip ngắn hơn để xuất GIF.`
          : `GIF conversion supports videos up to ${MAX_GIF_DURATION_SEC} seconds.`,
      )
      return
    }
    if (targetMb !== null && (!Number.isFinite(targetMb) || targetMb < 0.1 || targetMb > maxUploadMb)) {
      setError(
        vi
          ? `Dung lượng mong muốn phải nằm trong khoảng 0.1 - ${maxUploadMb} MB.`
          : `Target size must be between 0.1 and ${maxUploadMb} MB.`,
      )
      return
    }
    onSubmit({
      file,
      kind: 'video',
      format: 'gif',
      gif: gifOptions,
    })
  }

  const approxColors = gifQualityToColors(gifOptions.quality)
  const bayerScale = gifQualityToBayerScale(gifOptions.quality)
  const lossyVal = gifLossyForQuality(gifOptions.quality)
  const currentEstWidth =
    gifOptions.sizeMode === 'by_width'
      ? Math.min(gifOptions.size, meta.width ?? gifOptions.size)
      : meta.width ?? 480
  const resizeHint = estimate
    ? estimateGifTargetResize(estimate, currentEstWidth, targetMb)
    : null

  const selectTargetChip = (val: number | null) => {
    setError(null)
    setTargetMb(val)
    setCustomTargetMb(val === null ? '' : String(val))
  }

  const handleCustomTargetChange = (raw: string) => {
    setError(null)
    setCustomTargetMb(raw)
    if (!raw.trim()) {
      setTargetMb(null)
      return
    }
    const num = Number(raw)
    if (Number.isFinite(num) && num >= 0.1 && num <= maxUploadMb) {
      setTargetMb(num)
    } else if (Number.isFinite(num) && num > maxUploadMb) {
      setTargetMb(maxUploadMb)
    }
  }

  const applyPreset = (p: (typeof GIF_PRESETS)[number]) => {
    setSizeMode('by_width')
    setSize(p.size)
    setFps(p.fps)
    setQuality(p.quality)
    setMethod(p.method)
  }

  return (
    <form onSubmit={handleSubmit} className="mx-auto max-w-3xl space-y-4">
      <button
        type="button"
        onClick={onBackToHub}
        className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] px-3 py-1.5 text-xs font-medium text-[var(--c-text-2)] transition hover:border-[var(--c-border-strong)] hover:text-[var(--c-text)]"
      >
        <span>←</span>
        <span>{vi ? 'Tất cả công cụ đổi định dạng' : 'All convert tools'}</span>
      </button>

      <div className="cryo-panel space-y-5 rounded-xl p-4 sm:p-5">
        <div className="space-y-1">
          <h2 className="font-display text-lg font-bold text-[var(--c-text)]">
            {vi ? 'Video sang GIF' : 'Video to GIF'}
          </h2>
          <p className="text-xs text-[var(--c-muted)]">
            {vi
              ? `Tùy chỉnh kích thước, cắt vùng, tỷ lệ khung hình, FPS, mức tối ưu màu và chất lượng. Tối đa ${MAX_GIF_DURATION_SEC} giây và ${maxUploadMb} MB.`
              : `Customize size, crop, aspect ratio, FPS, color optimization and quality. Max ${MAX_GIF_DURATION_SEC}s and ${maxUploadMb} MB.`}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <span className="font-mono text-[10px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
            {vi ? 'Preset nhanh:' : 'Quick presets:'}
          </span>
          {GIF_PRESETS.map((p) => {
            const active =
              sizeMode === 'by_width' &&
              size === p.size &&
              fps === p.fps &&
              quality === p.quality &&
              method === p.method
            return (
              <button
                key={p.id}
                type="button"
                disabled={disabled}
                onClick={() => applyPreset(p)}
                className={`cursor-pointer rounded-md border px-2.5 py-1 font-mono text-[11px] font-semibold transition ${
                  active
                    ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                    : 'border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-text-2)] hover:border-[var(--c-border-strong)]'
                }`}
              >
                {vi ? p.labelVi : p.labelEn}
              </button>
            )
          })}
        </div>

        <input
          ref={inputRef}
          type="file"
          accept=".mp4,.mov,.mkv,.webm,.avi,.flv,.m4v,.wmv,.ts"
          disabled={disabled}
          onChange={handleChange}
          className="hidden"
        />

        <div
          role="button"
          tabIndex={0}
          onClick={() => !disabled && inputRef.current?.click()}
          onKeyDown={(e) => {
            if ((e.key === 'Enter' || e.key === ' ') && !disabled) {
              e.preventDefault()
              inputRef.current?.click()
            }
          }}
          onDragOver={(e) => {
            e.preventDefault()
            if (!disabled) setDragging(true)
          }}
          onDragLeave={() => setDragging(false)}
          onDrop={handleDrop}
          className={`cryo-dropzone flex min-h-[128px] cursor-pointer flex-col items-center justify-center gap-2 rounded-lg border-2 border-dashed p-4 text-center ${
            dragging
              ? 'border-[var(--c-accent)] bg-[var(--c-accent-soft)]'
              : 'border-[var(--c-border-strong)] bg-[var(--c-surface-2)]'
          }`}
        >
          {file ? (
            <>
              <p className="max-w-full truncate font-display text-sm font-semibold text-[var(--c-text)]">
                {file.name}
              </p>
              <div className="flex flex-wrap items-center justify-center gap-2 font-mono text-xs text-[var(--c-accent-text)]">
                <span>{formatBytes(file.size)}</span>
                {meta.width && meta.height ? <span>· {meta.width}x{meta.height}</span> : null}
                {meta.durationSec ? <span>· {formatDuration(meta.durationSec)}</span> : null}
                {meta.fps ? <span>· {meta.fps} fps</span> : null}
              </div>
              <span className="text-[11px] text-[var(--c-muted)]">
                {vi ? 'Bấm để đổi video khác' : 'Click to replace video'}
              </span>
            </>
          ) : (
            <>
              <p className="font-display text-sm font-semibold text-[var(--c-text)]">
                {vi ? 'Chọn video để xuất GIF' : 'Select a video to convert to GIF'}
              </p>
              <p className="font-mono text-xs text-[var(--c-muted)]">
                MP4 / MOV / MKV / WebM / AVI - Max {MAX_GIF_DURATION_SEC}s
              </p>
            </>
          )}
        </div>

        <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
          <div className="cryo-recessed space-y-2.5 rounded-lg p-3.5 md:col-span-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                {vi ? 'Kích thước (Size)' : 'Size'}
              </span>
              <div className="flex flex-wrap gap-1.5">
                {([
                  ['by_width', vi ? 'Theo chiều rộng' : 'By width'],
                  ['by_height', vi ? 'Theo chiều cao' : 'By height'],
                  ['original', vi ? 'Gốc' : 'Original'],
                ] as const).map(([mode, lbl]) => (
                  <button
                    key={mode}
                    type="button"
                    disabled={disabled}
                    onClick={() => setSizeMode(mode)}
                    className={`h-8 cursor-pointer rounded-md border px-2.5 font-mono text-[11px] font-semibold transition ${
                      sizeMode === mode
                        ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                        : 'border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text-2)]'
                    }`}
                  >
                    {lbl}
                  </button>
                ))}
              </div>
            </div>
            {sizeMode !== 'original' && (
              <div className="flex items-center gap-3">
                <input
                  type="range"
                  min={160}
                  max={1280}
                  step={10}
                  value={size}
                  onChange={(e) => setSize(Number(e.target.value))}
                  disabled={disabled}
                  className="h-2 flex-1 cursor-pointer accent-[var(--c-accent)]"
                />
                <input
                  type="number"
                  min={160}
                  max={1280}
                  value={size}
                  onChange={(e) => setSize(Number(e.target.value))}
                  disabled={disabled}
                  className="cryo-input h-9 w-20 rounded-md px-2 text-center font-mono text-xs"
                />
                <span className="font-mono text-[11px] text-[var(--c-muted)]">px</span>
              </div>
            )}
          </div>

          <div className="cryo-recessed space-y-2.5 rounded-lg p-3.5">
            <div className="flex items-center justify-between gap-2">
              <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                {vi ? 'Cắt vùng (Crop)' : 'Crop video'}
              </span>
              <div className="flex gap-1.5">
                <button
                  type="button"
                  disabled={disabled}
                  onClick={() => setCropEnabled(false)}
                  className={`h-8 cursor-pointer rounded-md border px-2.5 font-mono text-[11px] font-semibold ${
                    !cropEnabled
                      ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                      : 'border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text-2)]'
                  }`}
                >
                  {vi ? 'Không' : 'No'}
                </button>
                <button
                  type="button"
                  disabled={disabled}
                  onClick={() => setCropEnabled(true)}
                  className={`h-8 cursor-pointer rounded-md border px-2.5 font-mono text-[11px] font-semibold ${
                    cropEnabled
                      ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                      : 'border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text-2)]'
                  }`}
                >
                  {vi ? 'Có' : 'Yes'}
                </button>
              </div>
            </div>
            {cropEnabled && (
              <div className="grid grid-cols-4 gap-2">
                {([
                  ['X', cropX, setCropX],
                  ['Y', cropY, setCropY],
                  ['W', cropW, setCropW],
                  ['H', cropH, setCropH],
                ] as const).map(([label, val, setter]) => (
                  <label key={label} className="space-y-1">
                    <span className="block font-mono text-[10px] text-[var(--c-muted)]">{label}</span>
                    <input
                      type="number"
                      min={label === 'W' || label === 'H' ? 16 : 0}
                      value={val}
                      onChange={(e) => setter(Number(e.target.value))}
                      disabled={disabled}
                      className="cryo-input h-9 w-full rounded-md px-2 font-mono text-xs"
                    />
                  </label>
                ))}
              </div>
            )}
          </div>

          <div className="cryo-recessed space-y-2.5 rounded-lg p-3.5">
            <span className="block font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
              {vi ? 'Tỷ lệ khung hình (Aspect ratio)' : 'Change aspect ratio'}
            </span>
            <div className="flex flex-wrap gap-1.5">
              {ASPECT_OPTIONS.map((opt) => (
                <button
                  key={opt.value}
                  type="button"
                  disabled={disabled}
                  onClick={() => setAspectRatio(opt.value)}
                  className={`h-8 cursor-pointer rounded-md border px-2.5 font-mono text-[11px] font-semibold transition ${
                    aspectRatio === opt.value
                      ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                      : 'border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text-2)]'
                  }`}
                >
                  {vi ? opt.labelVi : opt.labelEn}
                </button>
              ))}
            </div>
            {aspectRatio !== 'none' && (
              <div className="flex gap-1.5 pt-1">
                <button
                  type="button"
                  onClick={() => setAspectMode('crop')}
                  className={`h-8 cursor-pointer rounded-md border px-2.5 text-[11px] font-medium ${
                    aspectMode === 'crop'
                      ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                      : 'border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text-2)]'
                  }`}
                >
                  {vi ? 'Cắt giữa (Crop)' : 'Center crop'}
                </button>
                <button
                  type="button"
                  onClick={() => setAspectMode('pad')}
                  className={`h-8 cursor-pointer rounded-md border px-2.5 text-[11px] font-medium ${
                    aspectMode === 'pad'
                      ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                      : 'border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text-2)]'
                  }`}
                >
                  {vi ? 'Thêm viền đen (Pad)' : 'Letterbox pad'}
                </button>
              </div>
            )}
          </div>

          <div className="cryo-recessed space-y-2 rounded-lg p-3.5 md:col-span-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                Frame rate (FPS)
              </span>
              <span className="font-mono text-[11px] text-[var(--c-muted)]">
                {vi
                  ? `(Giới hạn tối đa: ${MAX_GIF_DURATION_SEC} giây) (FPS gốc: ${meta.fps ?? '--'})`
                  : `(Max length: ${MAX_GIF_DURATION_SEC}s) (Source FPS: ${meta.fps ?? '--'})`}
              </span>
            </div>
            <div className="flex items-center gap-3">
              <input
                type="range"
                min={5}
                max={30}
                step={1}
                value={fps}
                onChange={(e) => setFps(Number(e.target.value))}
                disabled={disabled}
                className="h-2 flex-1 cursor-pointer accent-[var(--c-accent)]"
              />
              <input
                type="number"
                min={5}
                max={30}
                value={fps}
                onChange={(e) => setFps(Number(e.target.value))}
                disabled={disabled}
                className="cryo-input h-9 w-20 rounded-md px-2 text-center font-mono text-xs"
              />
              <span className="font-mono text-[11px] text-[var(--c-muted)]">fps</span>
            </div>
          </div>

          <div className="cryo-recessed space-y-2 rounded-lg p-3.5 md:col-span-2">
            <label
              htmlFor="gif-method"
              className="block font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]"
            >
              {vi ? 'Method (Encoder thực tế)' : 'Method (Encoder)'}
            </label>
            <select
              id="gif-method"
              value={method}
              onChange={(e) => setMethod(e.target.value as GifMethod)}
              disabled={disabled}
              className="cryo-input h-10 w-full rounded-md px-3 text-xs font-medium"
            >
              {METHOD_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {vi ? opt.labelVi : opt.labelEn}
                </option>
              ))}
            </select>
          </div>

          <div className="cryo-recessed space-y-2 rounded-lg p-3.5">
            <div className="flex items-center justify-between gap-2">
              <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
                {vi ? 'Chất lượng (Quality)' : 'Quality'}
              </span>
              <span className="font-mono text-[11px] text-[var(--c-accent-text)]">
                {gifOptions.quality}/100
              </span>
            </div>
            <div className="flex items-center gap-3">
              <input
                type="range"
                min={1}
                max={100}
                value={quality}
                onChange={(e) => setQuality(Number(e.target.value))}
                disabled={disabled}
                className="h-2 flex-1 cursor-pointer accent-[var(--c-accent)]"
              />
              <input
                type="number"
                min={1}
                max={100}
                value={quality}
                onChange={(e) => setQuality(Number(e.target.value))}
                disabled={disabled}
                className="cryo-input h-9 w-16 rounded-md px-2 text-center font-mono text-xs"
              />
            </div>
            <p className="font-mono text-[10px] text-[var(--c-muted)]">
              {hasGifsicle
                ? lossyVal === null
                  ? vi
                    ? `~${approxColors} màu · Tối ưu lossless (-O3)`
                    : `~${approxColors} colors · Lossless optimization (-O3)`
                  : vi
                    ? `~${approxColors} màu · Tối ưu nén sâu (lossy ${lossyVal})`
                    : `~${approxColors} colors · Deep optimization (lossy ${lossyVal})`
                : vi
                  ? `~${approxColors} màu · Mức dither ${bayerScale} (cài thêm gifsicle trên server để nén sâu hơn)`
                  : `~${approxColors} colors · Dither level ${bayerScale} (install gifsicle on server for smaller GIFs)`}
            </p>
          </div>

          <div className="cryo-recessed space-y-2 rounded-lg p-3.5">
            <label
              htmlFor="gif-loop"
              className="block font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]"
            >
              {vi ? 'Số lần lặp (Loop count)' : 'Loop count'}
            </label>
            <input
              id="gif-loop"
              type="number"
              min={0}
              max={100}
              value={loopCount}
              onChange={(e) => setLoopCount(Number(e.target.value))}
              disabled={disabled}
              className="cryo-input h-9 w-28 rounded-md px-2.5 font-mono text-xs"
            />
            <p className="font-mono text-[10px] text-[var(--c-muted)]">
              {vi ? '0 = lặp vô hạn' : '0 = infinite loop'}
            </p>
          </div>
        </div>

        <div className="cryo-recessed space-y-2.5 rounded-lg p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <label
              htmlFor="gif-target-mb"
              className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]"
            >
              {vi ? 'Dung lượng mong muốn (MB)' : 'Target size (MB)'}
            </label>
            <span className="font-mono text-[10px] text-[var(--c-muted)]">
              {vi ? 'Tự thu nhỏ độ phân giải nếu vượt mức' : 'Auto-resizes width if exceeded'}
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {TARGET_MB_CHIPS.map((chip) => {
              const active = targetMb === chip
              return (
                <button
                  key={chip === null ? 'unlimited' : chip}
                  type="button"
                  disabled={disabled}
                  onClick={() => selectTargetChip(chip)}
                  className={`cursor-pointer rounded-md border px-2.5 py-1 font-mono text-[11px] font-semibold transition ${
                    active
                      ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                      : 'border-[var(--c-border)] bg-[var(--c-surface)] text-[var(--c-text-2)] hover:border-[var(--c-border-strong)]'
                  }`}
                >
                  {chip === null ? (vi ? 'Không giới hạn' : 'Unlimited') : `${chip} MB`}
                </button>
              )
            })}
            <input
              id="gif-target-mb"
              type="number"
              step="0.5"
              min={0.1}
              max={maxUploadMb}
              value={customTargetMb}
              onChange={(e) => handleCustomTargetChange(e.target.value)}
              placeholder={vi ? 'Tùy chỉnh' : 'Custom'}
              disabled={disabled}
              className="cryo-input h-8 w-24 rounded-md px-2 font-mono text-xs"
            />
          </div>
        </div>

        {estimate && (
          <div className="cryo-recessed flex flex-wrap items-center justify-between gap-2 rounded-lg px-3.5 py-2.5">
            <span className="font-mono text-[11px] uppercase tracking-wider text-[var(--c-muted)]">
              {vi ? 'Dung lượng dự kiến' : 'Estimated size'}
            </span>
            <span className="font-mono text-xs font-bold text-[var(--c-accent-text)]">
              {formatEstimateRange(estimate)}
            </span>
          </div>
        )}

        {resizeHint?.willShrink && targetMb !== null && (
          <p className="rounded-lg border border-[var(--c-warn-border)] bg-[var(--c-warn-soft)] px-3 py-2 text-xs text-[var(--c-warn-text)]">
            {vi
              ? `Dự kiến vượt ${targetMb} MB - hệ thống sẽ tự thu nhỏ chiều rộng xuống khoảng ~${resizeHint.estimatedWidth}px khi xuất.`
              : `Estimated size exceeds ${targetMb} MB - width will auto-resize to roughly ~${resizeHint.estimatedWidth}px on export.`}
          </p>
        )}

        {estimate && estimate.maxBytes > 15 * 1024 * 1024 && (
          <p className="rounded-lg border border-[var(--c-warn-border)] bg-[var(--c-warn-soft)] px-3 py-2 text-xs text-[var(--c-warn-text)]">
            {vi
              ? 'GIF dự kiến khá nặng (> 15 MB). Giảm kích thước, FPS hoặc Quality để gọn hơn.'
              : 'Estimated GIF is fairly large (> 15 MB). Lower size, FPS or quality for a smaller file.'}
          </p>
        )}

        {(error || tooLong) && (
          <p className="rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-3 py-2 text-xs text-[var(--c-danger-text)]">
            {error ||
              (vi
                ? `Video dài hơn ${MAX_GIF_DURATION_SEC} giây. Hãy chọn clip ngắn hơn.`
                : `GIF conversion supports videos up to ${MAX_GIF_DURATION_SEC} seconds.`)}
          </p>
        )}

        <button
          type="submit"
          disabled={disabled || !file || tooLong}
          className="cryo-btn-primary h-11 w-full cursor-pointer rounded-lg text-sm font-semibold disabled:cursor-not-allowed disabled:opacity-50"
        >
          {vi ? 'Xuất GIF' : 'Export GIF'}
        </button>
      </div>
    </form>
  )
}
