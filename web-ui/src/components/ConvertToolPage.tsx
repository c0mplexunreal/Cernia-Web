import { useMemo, useRef, useState, type ChangeEvent, type DragEvent, type FormEvent } from 'react'
import { formatBytes } from '../api'
import {
  estimateConvertSize,
  formatEstimateRange,
  probeLocalMedia,
  type LocalMediaMeta,
} from '../sizeEstimator'
import type { ConvertRequest, MediaCategory, UiLang } from '../types'

interface ConvertToolPageProps {
  kind: MediaCategory
  lang: UiLang
  maxUploadMb: number
  disabled?: boolean
  onBackToHub: () => void
  onOpenVideoToGif?: () => void
  onSubmit: (payload: ConvertRequest) => void
}

const META: Record<
  MediaCategory,
  {
    labelEn: string
    labelVi: string
    accept: string
    defaultTarget: string
    targets: { value: string; label: string }[]
    hint: string
  }
> = {
  video: {
    labelEn: 'Convert Video',
    labelVi: 'Đổi định dạng Video',
    accept: '.mp4,.mov,.mkv,.webm,.avi,.flv,.m4v,.wmv,.ts',
    defaultTarget: 'mp4',
    targets: [
      { value: 'mp4', label: 'MP4' },
      { value: 'webm', label: 'WebM' },
      { value: 'mov', label: 'MOV' },
      { value: 'mkv', label: 'MKV' },
      { value: 'avi', label: 'AVI' },
      { value: 'gif', label: 'GIF' },
      { value: 'mp3', label: 'MP3 (Audio)' },
      { value: 'm4a', label: 'M4A (Audio)' },
    ],
    hint: 'MP4 / MOV / MKV / WebM / AVI',
  },
  audio: {
    labelEn: 'Convert Audio',
    labelVi: 'Đổi định dạng Âm thanh',
    accept: '.mp3,.wav,.ogg,.m4a,.flac,.aac,.opus,.wma',
    defaultTarget: 'mp3',
    targets: [
      { value: 'mp3', label: 'MP3' },
      { value: 'm4a', label: 'M4A' },
      { value: 'wav', label: 'WAV' },
      { value: 'ogg', label: 'OGG' },
      { value: 'flac', label: 'FLAC' },
      { value: 'opus', label: 'OPUS' },
      { value: 'aac', label: 'AAC' },
    ],
    hint: 'MP3 / M4A / WAV / OGG / FLAC / OPUS',
  },
  image: {
    labelEn: 'Convert Image',
    labelVi: 'Đổi định dạng Ảnh',
    accept: '.png,.jpg,.jpeg,.webp,.bmp,.tiff,.tif,.ico',
    defaultTarget: 'webp',
    targets: [
      { value: 'png', label: 'PNG' },
      { value: 'jpg', label: 'JPG' },
      { value: 'webp', label: 'WebP' },
      { value: 'bmp', label: 'BMP' },
      { value: 'tiff', label: 'TIFF' },
      { value: 'ico', label: 'ICO' },
    ],
    hint: 'PNG / JPG / WebP / BMP / TIFF / ICO',
  },
  gif: {
    labelEn: 'Convert GIF',
    labelVi: 'Đổi định dạng GIF',
    accept: '.gif',
    defaultTarget: 'mp4',
    targets: [
      { value: 'mp4', label: 'MP4' },
      { value: 'webm', label: 'WebM' },
      { value: 'webp', label: 'WebP' },
      { value: 'png', label: 'PNG' },
    ],
    hint: 'GIF',
  },
}

export function ConvertToolPage({
  kind,
  lang,
  maxUploadMb,
  disabled = false,
  onBackToHub,
  onOpenVideoToGif,
  onSubmit,
}: ConvertToolPageProps) {
  const vi = lang === 'vi'
  const meta = META[kind]
  const inputRef = useRef<HTMLInputElement | null>(null)
  const [file, setFile] = useState<File | null>(null)
  const [mediaMeta, setMediaMeta] = useState<LocalMediaMeta>({})
  const [targetFormat, setTargetFormat] = useState(meta.defaultTarget)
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
    setMediaMeta({})
    probeLocalMedia(candidate, kind).then((info) => setMediaMeta(info))
  }

  const estimate = useMemo(() => {
    if (!file) return null
    const sourceExt = file.name.split('.').pop() ?? ''
    return estimateConvertSize({
      fileSize: file.size,
      sourceExt,
      kind,
      targetFormat,
      meta: mediaMeta,
    })
  }, [file, kind, targetFormat, mediaMeta])

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault()
    setDragging(false)
    if (disabled) return
    pickFile(e.dataTransfer.files?.[0] ?? null)
  }

  const handleChange = (e: ChangeEvent<HTMLInputElement>) => {
    pickFile(e.target.files?.[0] ?? null)
  }

  const handleSubmit = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    setError(null)
    if (!file) {
      setError(vi ? 'Hãy chọn một tệp trước.' : 'Please select a file first.')
      return
    }
    onSubmit({
      file,
      kind,
      format: targetFormat,
    })
  }

  return (
    <form onSubmit={handleSubmit} className="mx-auto max-w-2xl space-y-4">
      <button
        type="button"
        onClick={onBackToHub}
        className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--c-border)] bg-[var(--c-surface)] px-3 py-1.5 text-xs font-medium text-[var(--c-text-2)] transition hover:border-[var(--c-border-strong)] hover:text-[var(--c-text)]"
      >
        <span>←</span>
        <span>{vi ? 'Chọn loại khác' : 'All convert tools'}</span>
      </button>

      <div className="cryo-panel space-y-5 rounded-xl p-4 sm:p-5">
        <input
          ref={inputRef}
          type="file"
          accept={meta.accept}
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
          className={`cryo-dropzone flex min-h-[160px] cursor-pointer flex-col items-center justify-center gap-2 rounded-lg border-2 border-dashed p-5 text-center ${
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
              <p className="font-mono text-xs text-[var(--c-accent-text)]">
                {formatBytes(file.size)}
              </p>
              <span className="text-[11px] text-[var(--c-muted)]">
                {vi ? 'Bấm để đổi tệp khác' : 'Click to replace file'}
              </span>
            </>
          ) : (
            <>
              <p className="font-display text-sm font-semibold text-[var(--c-text)]">
                {vi ? `Chọn tệp để ${meta.labelVi.toLowerCase()}` : `Select a file to ${meta.labelEn.toLowerCase()}`}
              </p>
              <p className="font-mono text-xs text-[var(--c-muted)]">
                {meta.hint} - Max {maxUploadMb} MB
              </p>
            </>
          )}
        </div>

        <div className="space-y-2.5">
          <span className="block font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]">
            {vi ? 'Định dạng đích' : 'Target Format'}
          </span>
          <div className="flex flex-wrap gap-2">
            {meta.targets.map((opt) => (
              <button
                key={opt.value}
                type="button"
                disabled={disabled}
                onClick={() => setTargetFormat(opt.value)}
                className={`min-h-[40px] cursor-pointer rounded-lg border px-4 font-mono text-xs font-semibold transition ${
                  targetFormat === opt.value
                    ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                    : 'border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-text-2)] hover:border-[var(--c-border-strong)]'
                }`}
              >
                {opt.label}
              </button>
            ))}
          </div>
        </div>

        {kind === 'video' && targetFormat === 'gif' && onOpenVideoToGif && (
          <button
            type="button"
            onClick={onOpenVideoToGif}
            className="inline-flex w-full cursor-pointer items-center justify-between rounded-lg border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] px-3 py-2 text-xs font-semibold text-[var(--c-accent-text)] transition hover:brightness-110"
          >
            <span>
              {vi
                ? 'Tùy chỉnh FPS, kích thước, màu sắc ở trang Video sang GIF'
                : 'Customize FPS, width and palette in Video to GIF'}
            </span>
            <span className="font-mono">-&gt;</span>
          </button>
        )}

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

        {error && (
          <p className="rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-3 py-2 text-xs text-[var(--c-danger-text)]">
            {error}
          </p>
        )}

        <button
          type="submit"
          disabled={disabled}
          className="cryo-btn-primary h-11 w-full cursor-pointer rounded-lg text-sm font-semibold disabled:cursor-not-allowed disabled:opacity-50"
        >
          {vi ? `Đổi sang ${targetFormat.toUpperCase()}` : `Convert to ${targetFormat.toUpperCase()}`}
        </button>
      </div>
    </form>
  )
}
