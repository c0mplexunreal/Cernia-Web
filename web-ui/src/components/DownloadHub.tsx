import { PLATFORM_SPECS, isPlatformEnabled, type DownloadPlatformId } from '../platforms'
import type { PublicConfigFeatures, UiLang } from '../types'
import { PlatformIcon } from './PlatformIcons'

interface DownloadHubProps {
  lang: UiLang
  features: PublicConfigFeatures
  maxDownloadMb: number
  onSelectPlatform: (id: DownloadPlatformId) => void
}

export function DownloadHub({
  lang,
  features,
  onSelectPlatform,
}: DownloadHubProps) {
  const vi = lang === 'vi'
  const specs = PLATFORM_SPECS.filter((spec) => isPlatformEnabled(spec, features))

  return (
    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
      {specs.map((spec) => (
        <button
          key={spec.id}
          type="button"
          onClick={() => onSelectPlatform(spec.id)}
          className="cryo-panel group flex cursor-pointer flex-col justify-between gap-4 rounded-xl p-4 text-left transition hover:border-[var(--c-border-strong)]"
        >
          <div className="flex items-start justify-between gap-3">
            <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)]">
              <PlatformIcon id={spec.id} className={`h-5 w-5 ${spec.iconClass}`} />
            </div>
          </div>

          <div className="space-y-1">
            <h2 className="font-display text-base font-semibold text-[var(--c-text)]">
              {spec.label}
            </h2>
            <p className="text-xs leading-relaxed text-[var(--c-muted)]">
              {vi ? spec.descVi : spec.descEn}
            </p>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--c-border)] pt-3">
            <div className="flex flex-wrap gap-1">
              {spec.formats.map((f) => (
                <span
                  key={f.value}
                  className="rounded border border-[var(--c-border)] bg-[var(--c-surface-2)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--c-text-2)]"
                >
                  {f.label}
                </span>
              ))}
            </div>
            <span className="font-mono text-xs font-semibold text-[var(--c-accent-text)] transition group-hover:translate-x-0.5">
              →
            </span>
          </div>
        </button>
      ))}
    </div>
  )
}
