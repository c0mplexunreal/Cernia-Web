import { useEffect, useMemo, useRef, useState } from 'react'
import type { UiLang } from '../types'

export interface CommandItem {
  id: string
  group: 'workspace' | 'action'
  code: string
  title: string
  subtitle: string
  keywords: string
  onSelect: () => void
}

interface CommandPaletteProps {
  open: boolean
  lang: UiLang
  items: CommandItem[]
  onClose: () => void
}

export function CommandPalette({ open, lang, items, onClose }: CommandPaletteProps) {
  const vi = lang === 'vi'
  const [query, setQuery] = useState('')
  const [activeIdx, setActiveIdx] = useState(0)
  const inputRef = useRef<HTMLInputElement | null>(null)

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase()
    if (!q) return items
    return items.filter((item) => {
      const hay = `${item.title} ${item.subtitle} ${item.code} ${item.keywords}`.toLowerCase()
      return hay.includes(q)
    })
  }, [items, query])

  useEffect(() => {
    if (!open) return
    setQuery('')
    setActiveIdx(0)
    const id = window.setTimeout(() => inputRef.current?.focus(), 10)
    return () => window.clearTimeout(id)
  }, [open])

  useEffect(() => {
    setActiveIdx(0)
  }, [query])

  useEffect(() => {
    if (!open) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        onClose()
      } else if (e.key === 'ArrowDown') {
        e.preventDefault()
        setActiveIdx((i) => (filtered.length > 0 ? (i + 1) % filtered.length : 0))
      } else if (e.key === 'ArrowUp') {
        e.preventDefault()
        setActiveIdx((i) => (filtered.length > 0 ? (i - 1 + filtered.length) % filtered.length : 0))
      } else if (e.key === 'Enter' && filtered[activeIdx]) {
        e.preventDefault()
        const target = filtered[activeIdx]
        onClose()
        target.onSelect()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open, filtered, activeIdx, onClose])

  if (!open) return null

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={vi ? 'Chuyển nhanh công cụ' : 'Quick Command Palette'}
      onClick={onClose}
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/70 px-4 pt-[12vh]"
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="cryo-panel cernia-pop-in w-full max-w-lg overflow-hidden rounded-2xl border-[var(--c-border-strong)]"
      >
        <div className="flex items-center gap-3 border-b border-[var(--c-border)] px-4 py-3">
          <svg
            className="h-4 w-4 shrink-0 text-[var(--c-accent-text)]"
            fill="none"
            viewBox="0 0 24 24"
            stroke="currentColor"
            aria-hidden="true"
          >
            <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M21 21l-4.35-4.35M17 11a6 6 0 11-12 0 6 6 0 0112 0z" />
          </svg>
          <input
            ref={inputRef}
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={vi ? 'Tìm kiếm nhanh công cụ hoặc thao tác...' : 'Quick search tools or actions...'}
            className="w-full bg-transparent text-sm text-[var(--c-text)] placeholder:text-[var(--c-muted)] focus:outline-none"
          />
          <kbd className="rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--c-muted)]">
            ESC
          </kbd>
        </div>

        <div className="max-h-80 overflow-y-auto p-2">
          {filtered.length === 0 ? (
            <p className="py-8 text-center font-mono text-xs text-[var(--c-muted)]">
              {vi ? 'Không tìm thấy lệnh phù hợp.' : 'No matching workspace or action.'}
            </p>
          ) : (
            <ul className="space-y-1">
              {filtered.map((item, idx) => {
                const active = idx === activeIdx
                return (
                  <li key={item.id}>
                    <button
                      type="button"
                      onMouseEnter={() => setActiveIdx(idx)}
                      onClick={() => {
                        onClose()
                        item.onSelect()
                      }}
                      className={`flex w-full cursor-pointer items-center justify-between gap-3 rounded-xl px-3 py-2.5 text-left transition ${
                        active
                          ? 'border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)]'
                          : 'border border-transparent hover:bg-[var(--c-surface-hover)]/60'
                      }`}
                    >
                      <div className="min-w-0">
                        <p className="truncate font-display text-xs font-semibold text-[var(--c-text)]">
                          {item.title}
                        </p>
                        <p className="truncate text-[11px] text-[var(--c-muted)]">{item.subtitle}</p>
                      </div>
                      <span className="shrink-0 rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-0.5 font-mono text-[10px] text-[var(--c-accent-text)]">
                        {item.code}
                      </span>
                    </button>
                  </li>
                )
              })}
            </ul>
          )}
        </div>

        <div className="flex items-center justify-between border-t border-[var(--c-border)] bg-[var(--c-surface-2)]/60 px-4 py-2 font-mono text-[10px] text-[var(--c-muted)]">
          <span>↑↓ {vi ? 'chọn' : 'navigate'} · Enter {vi ? 'mở' : 'open'}</span>
          <span>CERNIA // CTRL+K</span>
        </div>
      </div>
    </div>
  )
}
