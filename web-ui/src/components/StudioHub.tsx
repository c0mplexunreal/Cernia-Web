import type { ReactNode } from 'react'
import { getWebCopy } from '../i18n'
import { PLATFORM_SPECS, isPlatformEnabled } from '../platforms'
import type { PublicConfigFeatures, PublicStats, UiLang } from '../types'
import { BrandLogo } from './BrandLogo'
import { PlatformIcon } from './PlatformIcons'

interface StudioHubProps {
  lang: UiLang
  stats: PublicStats | null
  maxUploadMb: number
  maxDownloadMb: number
  features: PublicConfigFeatures
  planLabel?: string
  onNavigate: (path: string) => void
}

export function StudioHub({
  lang,
  stats,
  maxUploadMb,
  features,
  planLabel = 'Free Plan',
  onNavigate,
}: StudioHubProps) {
  const vi = lang === 'vi'
  const t = getWebCopy(lang).studio
  const enabledPlatforms = PLATFORM_SPECS.filter((spec) => isPlatformEnabled(spec, features))
  const tools: {
    route: string
    code: string
    title: string
    desc: string
    cta: string
    icon: ReactNode
  }[] = [
    {
      route: '/download',
      code: '01',
      title: t.tools.downloadTitle,
      desc: vi
        ? `Hỗ trợ ${enabledPlatforms.length} nền tảng, Story và tách tải Thumbnail / Ảnh bìa.`
        : `${enabledPlatforms.length} platforms, Stories and separate Thumbnail / Cover art.`,
      cta: vi ? 'Mở Download' : 'Open Download',
      icon: (
        <svg className="h-5 w-5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
          <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4" />
        </svg>
      ),
    },
    {
      route: '/compress',
      code: '02',
      title: t.tools.compressTitle,
      desc: vi
        ? `Nén Video, Âm thanh, Ảnh và GIF theo dung lượng mục tiêu tối đa ${maxUploadMb} MB.`
        : `Compress Video, Audio, Image and GIF to a target size up to ${maxUploadMb} MB.`,
      cta: vi ? 'Mở Nén file' : 'Open Compress',
      icon: (
        <svg className="h-5 w-5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
          <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M13 10V3L4 14h7v7l9-11h-7z" />
        </svg>
      ),
    },
    {
      route: '/convert',
      code: '03',
      title: t.tools.convertTitle,
      desc: vi
        ? 'Đổi định dạng media và Video sang GIF tự co theo dung lượng mong muốn.'
        : 'Convert media formats and Video to GIF with target-size auto-resize.',
      cta: vi ? 'Mở Đổi định dạng' : 'Open Convert',
      icon: (
        <svg className="h-5 w-5" fill="none" viewBox="0 0 24 24" stroke="currentColor" aria-hidden="true">
          <path strokeLinecap="round" strokeLinejoin="round" strokeWidth={2} d="M8 7h12m0 0l-4-4m4 4l-4 4m0 6H4m0 0l4 4m-4-4l4-4" />
        </svg>
      ),
    },
  ]

  return (
    <div className="space-y-8">
      <section className="cryo-panel rounded-2xl p-6 lg:p-8">
        <div className="flex flex-col gap-6 lg:flex-row lg:items-end lg:justify-between">
          <div className="max-w-3xl space-y-4">
            <div className="inline-flex items-center gap-2 font-mono text-xs font-semibold uppercase tracking-[0.18em] text-[var(--c-accent-text)]">
              <span className="h-2 w-2 rounded-full bg-[var(--c-ok)]" />
              <span>{t.badge}</span>
            </div>

            <div className="flex items-start gap-4 sm:gap-5">
              <div className="flex aspect-square h-16 w-16 shrink-0 items-center justify-center rounded-2xl border border-[var(--c-border-strong)] bg-[var(--c-surface-2)] p-2.5 text-[var(--c-text)] sm:h-[72px] sm:w-[72px]">
                <BrandLogo className="h-full w-full" />
              </div>
              <div className="min-w-0 space-y-2">
                <h1 className="font-display text-3xl font-bold leading-tight tracking-tight text-[var(--c-text)] lg:text-[2.25rem]">
                  {t.heroTitle}
                </h1>
                <p className="max-w-2xl text-[15px] leading-relaxed text-[var(--c-text-2)]">
                  {t.heroDesc}
                </p>
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-3 lg:shrink-0">
            <button
              type="button"
              onClick={() => onNavigate('/download')}
              className="cryo-btn-primary inline-flex cursor-pointer items-center gap-2 rounded-xl px-5 py-3 text-sm font-semibold"
            >
              <span>{t.openDownloader}</span>
              <span className="font-mono">-&gt;</span>
            </button>

            <button
              type="button"
              onClick={() => onNavigate('/compress')}
              className="inline-flex cursor-pointer items-center gap-2 rounded-xl border border-[var(--c-border-strong)] bg-[var(--c-surface-2)] px-5 py-3 text-sm font-semibold text-[var(--c-text)] transition hover:border-[var(--c-accent-border)] hover:bg-[var(--c-surface-hover)]"
            >
              <span>{t.tools.compressTitle}</span>
            </button>
          </div>
        </div>

        <div className="mt-6 flex flex-wrap items-center justify-between gap-3 border-t border-[var(--c-border)] pt-4 font-mono text-xs text-[var(--c-muted)]">
          <div className="flex flex-wrap items-center gap-x-6 gap-y-2">
            <span className="inline-flex items-center gap-1.5 font-semibold text-[var(--c-ok-text)]">
              <span className="h-2 w-2 rounded-full bg-[var(--c-ok)]" />
              {t.online}
            </span>
            <span className="inline-flex items-center gap-1.5 rounded-md border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] px-2 py-0.5 font-semibold text-[var(--c-accent-text)]">
              {planLabel}
            </span>
            <span>
              {t.processed}:{' '}
              <strong className="text-[var(--c-accent-text)]">
                {stats ? stats.total_completed : 0}
              </strong>
              {stats && stats.active_jobs > 0 && (
                <span className="ml-1 text-[var(--c-warn-text)]">
                  (+{stats.active_jobs} {t.liveSuffix})
                </span>
              )}
            </span>
          </div>

          <div className="flex items-center gap-2 text-[var(--c-text-2)]">
            <kbd className="rounded border border-[var(--c-border-strong)] bg-[var(--c-surface-2)] px-2 py-0.5 text-[11px] font-semibold text-[var(--c-accent-text)]">
              Ctrl+V
            </kbd>
            <span>{t.ctrlVHint}</span>
          </div>
        </div>
      </section>

      <section className="space-y-4">
        <div className="flex items-center justify-between px-1 font-mono text-xs font-semibold uppercase tracking-[0.18em] text-[var(--c-muted)]">
          <span>{t.workspacesLabel}</span>
          <span>01 - 03</span>
        </div>

        <div className="grid grid-cols-1 items-stretch gap-4 sm:grid-cols-2 lg:grid-cols-3">
          {tools.map((tool) => (
            <button
              key={tool.route}
              type="button"
              onClick={() => onNavigate(tool.route)}
              className="cryo-panel group flex h-full cursor-pointer flex-col justify-start rounded-2xl p-6 text-left transition-colors hover:border-[var(--c-accent-border)] lg:p-7"
            >
              <div className="space-y-4">
                <div className="flex items-center justify-between gap-3">
                  <span className="font-mono text-3xl font-semibold leading-none tracking-tight tabular-nums text-[var(--c-accent-text)]/80 lg:text-[2.25rem]">
                    {tool.code}
                  </span>
                  <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)] text-[var(--c-accent-text)]">
                    {tool.icon}
                  </span>
                </div>

                <div className="space-y-2">
                  <h2 className="font-display text-lg font-bold tracking-tight text-[var(--c-text)]">
                    {tool.title}
                  </h2>
                  <p className="text-sm leading-relaxed text-[var(--c-muted)]">{tool.desc}</p>
                </div>
              </div>

              <div className="mt-auto flex items-center justify-between border-t border-[var(--c-border)] pt-4 text-xs font-semibold text-[var(--c-accent-text)]">
                <span>{tool.cta}</span>
                <span aria-hidden="true">→</span>
              </div>
            </button>
          ))}
        </div>
      </section>

      <section className="grid grid-cols-1 gap-4 lg:grid-cols-12">
        <div className="cryo-panel rounded-2xl p-6 lg:col-span-7 lg:p-7">
          <div className="flex items-center justify-between gap-2 pb-4">
            <div>
              <h3 className="font-display text-base font-bold tracking-tight text-[var(--c-text)]">
                {vi ? 'Truy cập nhanh nền tảng' : 'Quick Platform Access'}
              </h3>
              <p className="mt-0.5 text-xs text-[var(--c-muted)]">
                {vi
                  ? `${enabledPlatforms.length} nền tảng sẵn sàng. Chọn để dán link tải ngay.`
                  : `${enabledPlatforms.length} platforms ready. Pick one to start downloading.`}
              </p>
            </div>
            <button
              type="button"
              onClick={() => onNavigate('/download')}
              className="cursor-pointer rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] px-3 py-1.5 font-mono text-[11px] font-semibold text-[var(--c-accent-text)] transition hover:border-[var(--c-accent-border)]"
            >
              {vi ? 'Tất cả →' : 'View all →'}
            </button>
          </div>

          <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-3 md:grid-cols-5">
            {enabledPlatforms.map((spec) => (
              <button
                key={spec.id}
                type="button"
                onClick={() => onNavigate(`/download/${spec.slug}`)}
                className="flex cursor-pointer flex-col items-center justify-center gap-2 rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)] px-2.5 py-3.5 text-center transition hover:border-[var(--c-accent-border)] hover:bg-[var(--c-surface-hover)]"
              >
                <PlatformIcon id={spec.id} className={`h-5 w-5 ${spec.iconClass}`} />
                <span className="max-w-full truncate text-xs font-semibold text-[var(--c-text)]">
                  {spec.id === 'x' ? 'X' : spec.label}
                </span>
              </button>
            ))}
          </div>
        </div>

        <div className="cryo-panel flex flex-col justify-between gap-5 rounded-2xl p-6 lg:col-span-5 lg:p-7">
          <div className="space-y-4">
            <div className="flex items-center justify-between gap-2">
              <h3 className="font-display text-base font-bold tracking-tight text-[var(--c-text)]">
                {t.privacyTitle}
              </h3>
              <span className="rounded-md border border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] px-2.5 py-1 font-mono text-[10px] font-semibold text-[var(--c-ok-text)]">
                {t.localOnly}
              </span>
            </div>

            <ul className="space-y-3">
              {t.pillars.map((item) => (
                <li key={item.title} className="flex items-start gap-3">
                  <span className="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-md border border-[var(--c-ok-border)] bg-[var(--c-ok-soft)] text-[var(--c-ok-text)]">
                    <svg className="h-3 w-3" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={3} aria-hidden="true">
                      <path strokeLinecap="round" strokeLinejoin="round" d="M5 13l4 4L19 7" />
                    </svg>
                  </span>
                  <div className="min-w-0">
                    <p className="text-sm font-semibold text-[var(--c-text)]">{item.title}</p>
                    <p className="text-xs leading-snug text-[var(--c-muted)]">{item.detail}</p>
                  </div>
                </li>
              ))}
            </ul>
          </div>

          <button
            type="button"
            onClick={() => onNavigate('/terms')}
            className="inline-flex w-full cursor-pointer items-center justify-between rounded-xl border border-[var(--c-border)] bg-[var(--c-surface-2)] px-4 py-2.5 font-mono text-xs font-medium text-[var(--c-text-2)] transition hover:border-[var(--c-accent-border)] hover:text-[var(--c-accent-text)]"
          >
            <span>{t.tosPolicy}</span>
            <span>-&gt;</span>
          </button>
        </div>
      </section>
    </div>
  )
}
