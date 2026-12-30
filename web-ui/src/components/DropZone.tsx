import { useRef, useState, type ChangeEvent, type DragEvent } from 'react'
import { formatBytes } from '../api'
import { getWebCopy } from '../i18n'
import type { UiLang } from '../types'

interface DropZoneProps {
  lang: UiLang
  maxUploadMb: number
  allowedExts: string[]
  disabled?: boolean
  onSubmit: (file: File) => void
}

export function DropZone({
  lang,
  maxUploadMb,
  allowedExts,
  disabled = false,
  onSubmit,
}: DropZoneProps) {
  const inputRef = useRef<HTMLInputElement | null>(null)
  const [dragging, setDragging] = useState(false)
  const [selectedFile, setSelectedFile] = useState<File | null>(null)
  const [validationError, setValidationError] = useState<string | null>(null)
  const t = getWebCopy(lang).dropzone

  const maxBytes = maxUploadMb * 1024 * 1024

  const validateAndSelect = (file: File | undefined) => {
    if (!file) return
    setValidationError(null)

    const dotIndex = file.name.lastIndexOf('.')
    const ext = dotIndex >= 0 ? file.name.slice(dotIndex).toLowerCase() : ''

    if (!ext || !allowedExts.includes(ext)) {
      setSelectedFile(null)
      setValidationError(
        lang === 'vi'
          ? `Định dạng "${ext || 'không rõ'}" chưa được hỗ trợ.`
          : `Format "${ext || 'unknown'}" is not supported.`,
      )
      return
    }

    if (file.size === 0) {
      setSelectedFile(null)
      setValidationError(
        lang === 'vi'
          ? 'File đang rỗng (0 B). Chọn file khác nhé.'
          : 'File is empty (0 B). Please choose another file.',
      )
      return
    }

    if (file.size > maxBytes) {
      setSelectedFile(null)
      setValidationError(
        lang === 'vi'
          ? `File nặng ${formatBytes(file.size)}, vượt mức tối đa ${maxUploadMb} MB rồi.`
          : `File is ${formatBytes(file.size)}, which exceeds the maximum limit of ${maxUploadMb} MB.`,
      )
      return
    }

    setSelectedFile(file)
  }

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault()
    setDragging(false)
    if (disabled) return
    validateAndSelect(e.dataTransfer.files[0])
  }

  const handleChange = (e: ChangeEvent<HTMLInputElement>) => {
    validateAndSelect(e.target.files?.[0])
  }

  return (
    <div className="space-y-4">
      <div
        role="button"
        tabIndex={disabled ? -1 : 0}
        onClick={() => !disabled && inputRef.current?.click()}
        onKeyDown={(e) => {
          if (!disabled && (e.key === 'Enter' || e.key === ' ')) {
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
        className={`flex cursor-pointer flex-col items-center justify-center rounded-xl border-2 border-dashed p-6 text-center transition sm:p-9 ${
          dragging
            ? 'border-[var(--c-accent)] bg-[var(--c-accent-soft)]'
            : 'border-[var(--c-border-strong)] bg-[var(--c-surface-2)] hover:border-[var(--c-accent)] hover:bg-[var(--c-surface-hover)]'
        } ${disabled ? 'pointer-events-none opacity-60' : ''}`}
      >
        <input
          ref={inputRef}
          type="file"
          accept={allowedExts.join(',')}
          onChange={handleChange}
          className="hidden"
          disabled={disabled}
        />

        <div className="mb-3 flex h-12 w-12 items-center justify-center rounded-lg border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] text-[var(--c-accent)]">
          <svg className="h-6 w-6" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
            <path
              strokeLinecap="round"
              strokeLinejoin="round"
              strokeWidth={1.8}
              d="M7 16a4 4 0 01-.88-7.903A5 5 0 1115.9 6L16 6a5 5 0 011 9.9M15 13l-3-3m0 0l-3 3m3-3v12"
            />
          </svg>
        </div>

        <p className="text-sm font-medium text-[var(--c-text)]">
          {t.dragDrop}{' '}
          <span className="font-semibold text-[var(--c-accent-text)] underline underline-offset-4">
            {t.browse}
          </span>
        </p>
        <p className="mt-1.5 font-mono text-xs text-[var(--c-muted)]">{t.limit(maxUploadMb)}</p>
      </div>

      {validationError && (
        <div role="alert" className="rounded-lg border border-[var(--c-danger-border)] bg-[var(--c-danger-soft)] px-4 py-3 text-xs text-[var(--c-danger-text)]">
          {validationError}
        </div>
      )}

      {selectedFile && (
        <div className="cryo-recessed flex flex-col gap-3 rounded-xl p-3.5 sm:flex-row sm:items-center sm:justify-between">
          <div className="min-w-0">
            <p className="truncate text-sm font-semibold text-[var(--c-text)]">{selectedFile.name}</p>
            <p className="mt-0.5 font-mono text-xs text-[var(--c-muted)]">{formatBytes(selectedFile.size)}</p>
          </div>
          <button
            type="button"
            disabled={disabled}
            onClick={() => onSubmit(selectedFile)}
            className="cryo-btn-primary w-full shrink-0 cursor-pointer rounded-lg px-4 py-2.5 text-xs font-semibold disabled:cursor-not-allowed disabled:opacity-50 sm:w-auto"
          >
            {t.uploadProcess}
          </button>
        </div>
      )}
    </div>
  )
}
