interface AdSlotProps {
  placement: 'job-wait' | 'queue-wait'
  enabled?: boolean
  slotId?: string
  className?: string
}

const ENV_ADS_ENABLED =
  String((import.meta.env.VITE_ADS_ENABLED as string | undefined) ?? '').toLowerCase() === 'true'

export function AdSlot({ placement, enabled = ENV_ADS_ENABLED, slotId, className = '' }: AdSlotProps) {
  if (!enabled) return null
  return (
    <div
      data-ad-placement={placement}
      data-ad-slot={slotId ?? ''}
      className={`cryo-panel min-h-[90px] w-full rounded-xl p-3 text-center font-mono text-[11px] text-[var(--c-muted)] ${className}`}
    />
  )
}
