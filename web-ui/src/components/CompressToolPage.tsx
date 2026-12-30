import { useRef, useState, type ChangeEvent, type DragEvent, type FormEvent } from 'react'
import { formatBytes } from '../api'
import type { CompressRequest, MediaCategory, UiLang } from '../types'

interface CompressToolPageProps {
  kind: MediaCategory
  lang: UiLang
  maxUploadMb: number
  disabled?: boolean
  onBackToHub: () => void
  onSubmit: (payload: CompressRequest) => void
}

const META: Record<
  MediaCategory,
  {
    labelEn: string
    labelVi: string
    accept: string
    presets: string[]
    hint: string
  }
> = {
  video: {
    labelEn: 'Compress Video',
    labelVi: 'Nén Video',
    accept: '.mp4,.mov,.mkv,.webm,.avi,.flv,.m4v,.wmv,.ts',
    presets: ['8', '10', '25', '50'],
    hint: 'MP4 / MOV / MKV / WebM / AVI',
  },
  audio: {
    labelEn: 'Compress Audio',
    labelVi: 'Nén Âm thanh',
    accept: '.mp3,.wav,.ogg,.m4a,.flac,.aac,.opus,.wma',
    presets: ['2', '5', '8', '15'],
    hint: 'MP3 / M4A / OGG / WAV / FLAC',
  },
  image: {
    labelEn: 'Compress Image',
    labelVi: 'Nén Ảnh',
    accept: '.png,.jpg,.jpeg,.webp,.bmp,.tiff,.tif',
    presets: ['0.5', '1', '2', '5'],
    hint: 'PNG / JPG / WebP / BMP / TIFF',
  },
  gif: {
    labelEn: 'Compress GIF',
    labelVi: 'Nén GIF',
    accept: '.gif',
    presets: ['2', '5', '8', '15'],
    hint: 'GIF',
  },
}

export function CompressToolPage({
  kind,
  lang,
  maxUploadMb,
  disabled = false,
  onBackToHub,
  onSubmit,
}: CompressToolPageProps) {
  const vi = lang === 'vi'
  const meta = META[kind]
  const inputRef = useRef<HTMLInputElement | null>(null)
  const [file, setFile] = useState<File | null>(null)
  const [targetMb, setTargetMb] = useState(meta.presets[0] ?? '8')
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

  const handleSubmit = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault()
    setError(null)
    if (!file) {
      setError(vi ? 'Hãy chọn một tệp trước.' : 'Please select a file first.')
      return
    }
    const parsed = Number(targetMb)
    if (!Number.isFinite(parsed) || parsed <= 0 || parsed > maxUploadMb) {
      setError(
        vi
          ? `Dung lượng mục tiêu phải từ 0.1 đến ${maxUploadMb} MB.`
          : `Target size must be between 0.1 and ${maxUploadMb} MB.`,
      )
      return
    }
    onSubmit({
      file,
      kind,
      target_mb: parsed,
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
        <span>{vi ? 'Chọn loại khác' : 'All compress tools'}</span>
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
          <label
            htmlFor={`target-mb-${kind}`}
            className="block font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-muted)]"
          >
            {vi ? 'Dung lượng mục tiêu (MB)' : 'Target Size (MB)'}
          </label>
          <div className="flex flex-wrap items-center gap-2">
            <input
              id={`target-mb-${kind}`}
              type="number"
              step="0.1"
              min="0.1"
              max={maxUploadMb}
              value={targetMb}
              onChange={(e) => {
                setError(null)
                setTargetMb(e.target.value)
              }}
              disabled={disabled}
              className="cryo-input h-11 w-32 rounded-lg px-3 font-mono text-sm"
            />
            <span className="font-mono text-xs text-[var(--c-muted)]">MB</span>
            <div className="flex flex-wrap gap-1.5">
              {meta.presets
                .filter((p) => Number(p) <= maxUploadMb)
                .map((preset) => (
                  <button
                    key={preset}
                    type="button"
                    disabled={disabled}
                    onClick={() => {
                      setError(null)
                      setTargetMb(preset)
                    }}
                    className={`h-9 cursor-pointer rounded-lg border px-3 font-mono text-xs font-semibold transition ${
                      targetMb === preset
                        ? 'border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent-text)]'
                        : 'border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-text-2)] hover:border-[var(--c-border-strong)]'
                    }`}
                  >
                    {preset} MB
                  </button>
                ))}
            </div>
          </div>
        </div>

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
          {vi ? meta.labelVi : meta.labelEn}
        </button>
      </div>
    </form>
  )
}
