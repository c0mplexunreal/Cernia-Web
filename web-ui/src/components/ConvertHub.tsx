import type { MediaCategory, UiLang } from '../types'

export type ConvertHubTarget = MediaCategory | 'video-to-gif'

interface ConvertHubProps {
  lang: UiLang
  maxUploadMb: number
  onSelect: (target: ConvertHubTarget) => void
}

const ITEMS: {
  id: ConvertHubTarget
  titleEn: string
  titleVi: string
  descEn: string
  descVi: string
  targets: string
}[] = [
  {
    id: 'video',
    titleEn: 'Convert Video',
    titleVi: 'Đổi định dạng Video',
    descEn: 'Switch video container or extract audio.',
    descVi: 'Chuyển đổi định dạng video phổ biến.',
    targets: 'MP4 · WebM · MOV · MKV · AVI · GIF',
  },
  {
    id: 'audio',
    titleEn: 'Convert Audio',
    titleVi: 'Đổi định dạng Âm thanh',
    descEn: 'Convert audio files cleanly across formats.',
    descVi: 'Đổi định dạng file nhạc và ghi âm.',
    targets: 'MP3 · M4A · WAV · OGG · FLAC · OPUS',
  },
  {
    id: 'image',
    titleEn: 'Convert Image',
    titleVi: 'Đổi định dạng Ảnh',
    descEn: 'Change image format with high quality.',
    descVi: 'Chuyển đổi ảnh giữ nguyên độ nét.',
    targets: 'PNG · JPG · WebP · BMP · TIFF · ICO',
  },
  {
    id: 'gif',
    titleEn: 'Convert GIF',
    titleVi: 'Đổi định dạng GIF',
    descEn: 'Turn animated GIF into MP4, WebM, WebP or PNG.',
    descVi: 'Chuyển GIF sang MP4, WebM, WebP hoặc PNG.',
    targets: 'MP4 · WebM · WebP · PNG',
  },
  {
    id: 'video-to-gif',
    titleEn: 'Video to GIF',
    titleVi: 'Video sang GIF',
    descEn: 'Custom FPS, size, colors and GIF optimization.',
    descVi: 'Tùy chỉnh FPS, kích thước, màu sắc và mức tối ưu GIF.',
    targets: '5-30 FPS · 160px-Gốc · 16-256 màu',
  },
]

export function ConvertHub({ lang, maxUploadMb, onSelect }: ConvertHubProps) {
  const vi = lang === 'vi'
  return (
    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
      {ITEMS.map((item) => (
        <button
          key={item.id}
          type="button"
          onClick={() => onSelect(item.id)}
          className={`cryo-panel group flex cursor-pointer flex-col justify-between gap-4 rounded-xl p-5 text-left transition hover:border-[var(--c-border-strong)] ${
            item.id === 'video-to-gif' ? 'sm:col-span-2 border-[var(--c-accent-border)]' : ''
          }`}
        >
          <div className="flex items-center justify-between gap-2">
            <span className="font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--c-accent-text)]">
              {item.targets}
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
