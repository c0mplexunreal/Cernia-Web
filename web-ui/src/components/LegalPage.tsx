import { getWebCopy } from '../i18n'
import type { UiLang } from '../types'

interface LegalPageProps {
  lang: UiLang
  maxUploadMb: number
  maxDownloadMb: number
  onBack: () => void
}

const SUPPORT_SERVER_URL = 'https://discord.gg/WJtaFq7NV6'

export function LegalPage({ lang, maxUploadMb, maxDownloadMb, onBack }: LegalPageProps) {
  const t = getWebCopy(lang).legal

  return (
    <div className="mx-auto max-w-4xl space-y-4">
      <section className="cryo-panel rounded-2xl p-5 sm:p-7">
        <div className="flex flex-wrap items-start justify-between gap-4 border-b border-[var(--c-border)] pb-5">
          <div className="space-y-1.5">
            <span className="font-mono text-[10px] font-semibold uppercase tracking-[0.18em] text-[var(--c-accent-text)]">
              {t.badge}
            </span>
            <h1 className="font-display text-xl font-bold tracking-tight text-[var(--c-text)] sm:text-2xl">
              {t.title}
            </h1>
            <p className="text-xs text-[var(--c-muted)]">{t.updated}</p>
          </div>

          <button
            type="button"
            onClick={onBack}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--c-border)] bg-[var(--c-surface-2)] px-3 py-2 font-mono text-xs font-medium text-[var(--c-text-2)] transition hover:border-[var(--c-accent-border)] hover:text-[var(--c-text)]"
          >
            <span>&lt;-</span>
            <span>{t.back}</span>
          </button>
        </div>

        <p className="mt-4 text-xs leading-relaxed text-[var(--c-text-2)] sm:text-sm">
          {t.intro}
        </p>
      </section>

      <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
        <section id="terms" className="cryo-panel scroll-mt-20 space-y-4 rounded-xl p-5 sm:p-6">
          <div className="flex items-center justify-between gap-2 border-b border-[var(--c-border)] pb-2.5">
            <h2 className="font-display text-sm font-bold uppercase tracking-wider text-[var(--c-text)]">
              {t.termsTitle}
            </h2>
            <span className="font-mono text-[10px] font-semibold text-[var(--c-accent-text)]">01</span>
          </div>

          <div className="space-y-3.5">
            {t.termsItems(maxUploadMb, maxDownloadMb).map((item) => (
              <div key={item.heading} className="space-y-1">
                <h3 className="text-xs font-semibold text-[var(--c-text)]">{item.heading}</h3>
                <p className="text-xs leading-relaxed text-[var(--c-muted)]">{item.body}</p>
              </div>
            ))}
          </div>
        </section>

        <section id="privacy" className="cryo-panel scroll-mt-20 space-y-4 rounded-xl p-5 sm:p-6">
          <div className="flex items-center justify-between gap-2 border-b border-[var(--c-border)] pb-2.5">
            <h2 className="font-display text-sm font-bold uppercase tracking-wider text-[var(--c-text)]">
              {t.privacyTitle}
            </h2>
            <span className="font-mono text-[10px] font-semibold text-[var(--c-ok-text)]">02</span>
          </div>

          <div className="space-y-3.5">
            {t.privacyItems.map((item) => (
              <div key={item.heading} className="space-y-1">
                <h3 className="text-xs font-semibold text-[var(--c-text)]">{item.heading}</h3>
                <p className="text-xs leading-relaxed text-[var(--c-muted)]">{item.body}</p>
              </div>
            ))}
          </div>
        </section>
      </div>

      <section className="cryo-panel flex flex-wrap items-center justify-between gap-3 rounded-xl px-5 py-4">
        <div className="space-y-0.5">
          <p className="text-xs font-semibold text-[var(--c-text)]">{t.contactTitle}</p>
          <p className="text-xs text-[var(--c-muted)]">{t.contactDesc}</p>
        </div>
        <a
          href={SUPPORT_SERVER_URL}
          target="_blank"
          rel="noopener noreferrer"
          className="inline-flex items-center gap-1.5 rounded-lg border border-[var(--c-accent-border)] bg-[var(--c-accent-soft)] px-3.5 py-2 font-mono text-xs font-semibold text-[var(--c-accent-text)] transition hover:brightness-110"
        >
          <span>{t.contactCta}</span>
          <span>-&gt;</span>
        </a>
      </section>
    </div>
  )
}
