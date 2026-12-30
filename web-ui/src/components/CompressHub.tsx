import type { MediaCategory, UiLang } from '../types'

interface CompressHubProps {
  lang: UiLang
  maxUploadMb: number
  onSelect: (kind: MediaCategory) => void
}

const ITEMS: {
  id: MediaCategory
  titleEn: string
  titleVi: string
  descEn: string
  descVi: string
  exts: string
}[] = [
  {
    id: 'video',
    titleEn: 'Compress Video',
    titleVi: 'Nén Video',
    descEn: 'Shrink video to your target size in MB.',
    descVi: 'Giảm dung lượng video theo mức MB bạn nhập.',
    exts: 'MP4 · MOV · MKV · WebM',
  },
  {
    id: 'audio',
    titleEn: 'Compress Audio',
    titleVi: 'Nén Âm thanh',
    descEn: 'Lower audio size to fit your target MB.',
    descVi: 'Giảm dung lượng nhạc và ghi âm theo mức MB.',
    exts: 'MP3 · M4A · OGG · WAV',
  },
  {
    id: 'image',
    titleEn: 'Compress Image',
    titleVi: 'Nén Ảnh',
    descEn: 'Optimize images down to your target MB.',
    descVi: 'Tối ưu ảnh xuống mức MB mong muốn.',
    exts: 'PNG · JPG · WebP · BMP',
  },
  {
    id: 'gif',
    titleEn: 'Compress GIF',
    titleVi: 'Nén GIF',
    descEn: 'Dedicated multi-pass GIF optimizer for smaller files.',
    descVi: 'Bộ nén GIF chuyên biệt giữ chuyển động mượt.',
    exts: 'GIF',
  },
]

export function CompressHub({ lang, maxUploadMb, onSelect }: CompressHubProps) {
  const vi = lang === 'vi'
  return (
    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
      {ITEMS.map((item) => (
        <button
          key={item.id}
          type="button"
          onClick={() => onSelect(item.id)}
          className="cryo-panel group flex cursor-pointer flex-col justify-between gap-4 rounded-xl p-5 text-left transition hover:border-[var(--c-border-strong)]"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-accent-text)]">
              {item.exts}
            </span>
            <span className="rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2 py-0.5 font-mono text-[10px] text-[var(--c-muted)]">
              Max {maxUploadMb} MB
            </span>
          </div>
          <div className="space-y-1">
            <h2 className="font-display text-lg font-semibold text-[var(--c-text)]">
              {vi ? item.titleVi : item.titleEn}
            </h2>
            <p className="text-xs text-[var(--c-muted)]">
              {vi ? item.descVi : item.descEn}
            </p>
          </div>
          <span className="font-mono text-xs font-semibold text-[var(--c-accent-text)]">
            {vi ? 'Mở công cụ →' : 'Open tool →'}
          </span>
        </button>
      ))}
    </div>
  )
}
