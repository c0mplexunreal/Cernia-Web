import type { PublicConfigFeatures } from './types'

export type DownloadPlatformId =
  | 'youtube'
  | 'tiktok'
  | 'instagram'
  | 'threads'
  | 'facebook'
  | 'x'
  | 'pinterest'
  | 'reddit'
  | 'pixiv'
  | 'spotify'
  | 'soundcloud'

export type PlatformFeatureKey = keyof Pick<
  PublicConfigFeatures,
  'pinterest' | 'reddit' | 'pixiv' | 'spotify' | 'soundcloud'
>

export interface PlatformFormatOption {
  value: string
  label: string
  group: 'video' | 'audio' | 'image' | 'gif'
}

export interface PlatformSpec {
  id: DownloadPlatformId
  slug: string
  label: string
  placeholder: string
  descEn: string
  descVi: string
  defaultFormat: string
  iconClass: string
  formats: PlatformFormatOption[]
  featureFlag?: PlatformFeatureKey
  supportsThumbnail?: boolean
}

export const PLATFORM_SPECS: PlatformSpec[] = [
  {
    id: 'youtube',
    slug: 'youtube',
    label: 'YouTube',
    placeholder: 'https://youtu.be/... or https://youtube.com/watch?v=...',
    descEn: 'Video (MP4), Audio (MP3 / M4A), Community Posts and Avatars',
    descVi: 'Video (MP4), Âm thanh (MP3 / M4A), Bài đăng và Avatar',
    defaultFormat: 'mp4',
    iconClass: 'text-rose-500',
    supportsThumbnail: true,
    formats: [
      { value: 'mp4', label: 'MP4', group: 'video' },
      { value: 'mp3', label: 'MP3', group: 'audio' },
      { value: 'm4a', label: 'M4A', group: 'audio' },
    ],
  },
  {
    id: 'tiktok',
    slug: 'tiktok',
    label: 'TikTok',
    placeholder: 'https://www.tiktok.com/@user/video/... or /photo/...',
    descEn: 'Video (MP4), Audio, Photo Slides and Avatars',
    descVi: 'Video (MP4), Âm thanh, Album ảnh và Avatar',
    defaultFormat: 'mp4',
    iconClass: 'text-cyan-500',
    formats: [
      { value: 'mp4', label: 'MP4', group: 'video' },
      { value: 'mp3', label: 'MP3', group: 'audio' },
      { value: 'm4a', label: 'M4A', group: 'audio' },
      { value: 'jpg', label: 'JPG', group: 'image' },
      { value: 'png', label: 'PNG', group: 'image' },
      { value: 'webp', label: 'WebP', group: 'image' },
    ],
  },
  {
    id: 'instagram',
    slug: 'instagram',
    label: 'Instagram',
    placeholder: 'https://www.instagram.com/reel/... or /p/...',
    descEn: 'Reels (MP4), Audio and Photos',
    descVi: 'Reels (MP4), Âm thanh và Ảnh',
    defaultFormat: 'mp4',
    iconClass: 'text-pink-500',
    formats: [
      { value: 'mp4', label: 'MP4', group: 'video' },
      { value: 'mp3', label: 'MP3', group: 'audio' },
      { value: 'm4a', label: 'M4A', group: 'audio' },
      { value: 'jpg', label: 'JPG', group: 'image' },
      { value: 'png', label: 'PNG', group: 'image' },
      { value: 'webp', label: 'WebP', group: 'image' },
    ],
  },
  {
    id: 'facebook',
    slug: 'facebook',
    label: 'Facebook',
    placeholder: 'https://www.facebook.com/watch/?v=... or /share/p/...',
    descEn: 'Videos (MP4), Audio and Photos',
    descVi: 'Video (MP4), Âm thanh và Ảnh',
    defaultFormat: 'mp4',
    iconClass: 'text-blue-500',
    formats: [
      { value: 'mp4', label: 'MP4', group: 'video' },
      { value: 'mp3', label: 'MP3', group: 'audio' },
      { value: 'm4a', label: 'M4A', group: 'audio' },
      { value: 'jpg', label: 'JPG', group: 'image' },
      { value: 'png', label: 'PNG', group: 'image' },
      { value: 'webp', label: 'WebP', group: 'image' },
    ],
  },
  {
    id: 'threads',
    slug: 'threads',
    label: 'Threads',
    placeholder: 'https://www.threads.net/@user/post/...',
    descEn: 'Videos (MP4), Audio and Photos',
    descVi: 'Video (MP4), Âm thanh và Ảnh',
    defaultFormat: 'mp4',
    iconClass: 'text-[var(--c-text)]',
    formats: [
      { value: 'mp4', label: 'MP4', group: 'video' },
      { value: 'mp3', label: 'MP3', group: 'audio' },
      { value: 'm4a', label: 'M4A', group: 'audio' },
      { value: 'jpg', label: 'JPG', group: 'image' },
      { value: 'png', label: 'PNG', group: 'image' },
      { value: 'webp', label: 'WebP', group: 'image' },
    ],
  },
  {
    id: 'x',
    slug: 'x',
    label: 'X / Twitter',
    placeholder: 'https://x.com/user/status/...',
    descEn: 'Videos (MP4), Audio and Photos',
    descVi: 'Video (MP4), Âm thanh và Ảnh',
    defaultFormat: 'mp4',
    iconClass: 'text-[var(--c-text)]',
    formats: [
      { value: 'mp4', label: 'MP4', group: 'video' },
      { value: 'mp3', label: 'MP3', group: 'audio' },
      { value: 'm4a', label: 'M4A', group: 'audio' },
      { value: 'jpg', label: 'JPG', group: 'image' },
      { value: 'png', label: 'PNG', group: 'image' },
      { value: 'webp', label: 'WebP', group: 'image' },
    ],
  },
  {
    id: 'pinterest',
    slug: 'pinterest',
    label: 'Pinterest',
    placeholder: 'https://www.pinterest.com/pin/... or https://pin.it/...',
    descEn: 'Images (JPG / PNG / WebP), Videos (MP4) and original GIF',
    descVi: 'Ảnh (JPG / PNG / WebP), Video (MP4) và GIF gốc',
    defaultFormat: 'jpg',
    iconClass: 'text-red-500',
    featureFlag: 'pinterest',
    formats: [
      { value: 'mp4', label: 'MP4', group: 'video' },
      { value: 'jpg', label: 'JPG', group: 'image' },
      { value: 'png', label: 'PNG', group: 'image' },
      { value: 'webp', label: 'WebP', group: 'image' },
      { value: 'gif', label: 'GIF', group: 'gif' },
    ],
  },
  {
    id: 'reddit',
    slug: 'reddit',
    label: 'Reddit',
    placeholder: 'https://www.reddit.com/r/.../comments/...',
    descEn: 'Videos (MP4), Audio, Images and Galleries',
    descVi: 'Video (MP4), Âm thanh, Ảnh và Gallery',
    defaultFormat: 'mp4',
    iconClass: 'text-orange-500',
    featureFlag: 'reddit',
    formats: [
      { value: 'mp4', label: 'MP4', group: 'video' },
      { value: 'mp3', label: 'MP3', group: 'audio' },
      { value: 'm4a', label: 'M4A', group: 'audio' },
      { value: 'jpg', label: 'JPG', group: 'image' },
      { value: 'png', label: 'PNG', group: 'image' },
      { value: 'webp', label: 'WebP', group: 'image' },
    ],
  },
  {
    id: 'pixiv',
    slug: 'pixiv',
    label: 'Pixiv',
    placeholder: 'https://www.pixiv.net/artworks/...',
    descEn: 'Original illustrations and multi-page albums',
    descVi: 'Tranh gốc và album nhiều trang',
    defaultFormat: 'jpg',
    iconClass: 'text-sky-500',
    featureFlag: 'pixiv',
    formats: [
      { value: 'jpg', label: 'JPG', group: 'image' },
      { value: 'png', label: 'PNG', group: 'image' },
      { value: 'webp', label: 'WebP', group: 'image' },
    ],
  },
  {
    id: 'spotify',
    slug: 'spotify',
    label: 'Spotify',
    placeholder: 'https://open.spotify.com/track/...',
    descEn: 'Track audio (MP3 / M4A) and HD cover art',
    descVi: 'Nhạc (MP3 / M4A) và ảnh bìa album',
    defaultFormat: 'mp3',
    iconClass: 'text-emerald-500',
    featureFlag: 'spotify',
    supportsThumbnail: true,
    formats: [
      { value: 'mp3', label: 'MP3', group: 'audio' },
      { value: 'm4a', label: 'M4A', group: 'audio' },
    ],
  },
  {
    id: 'soundcloud',
    slug: 'soundcloud',
    label: 'SoundCloud',
    placeholder: 'https://soundcloud.com/artist/track',
    descEn: 'Track audio (MP3 / M4A) and HD artwork',
    descVi: 'Nhạc (MP3 / M4A) và ảnh bìa chất lượng cao',
    defaultFormat: 'mp3',
    iconClass: 'text-orange-400',
    featureFlag: 'soundcloud',
    supportsThumbnail: true,
    formats: [
      { value: 'mp3', label: 'MP3', group: 'audio' },
      { value: 'm4a', label: 'M4A', group: 'audio' },
    ],
  },
]

export function getPlatformSpec(id: DownloadPlatformId): PlatformSpec {
  return PLATFORM_SPECS.find((p) => p.id === id) ?? PLATFORM_SPECS[0]
}

export function isPlatformEnabled(spec: PlatformSpec, features: PublicConfigFeatures): boolean {
  return spec.featureFlag ? features[spec.featureFlag] : true
}

export function extractFirstUrl(raw: string): string {
  const trimmed = raw.trim()
  if (!trimmed) return ''
  const httpMatch = trimmed.match(/https?:\/\/[^\s<>"'`]+/i)
  if (httpMatch) {
    return httpMatch[0].replace(/[),.;!?]+$/, '')
  }
  const bareMatch = trimmed.match(/(?:^|\s)((?:www\.|m\.|vt\.|vm\.|pin\.it|youtu\.be|fb\.watch|fb\.me|instagr\.am|t\.co|redd\.it|v\.redd\.it|spoti\.fi|spotify\.link|on\.soundcloud\.com)[a-z0-9.-]*\/\S+)/i)
  if (bareMatch) {
    return `https://${bareMatch[1].replace(/[),.;!?]+$/, '')}`
  }
  return trimmed
}

export function detectDownloadPlatform(rawUrl: string): DownloadPlatformId | null {
  const value = extractFirstUrl(rawUrl)
  if (!value) return null
  const normalized = /^https?:\/\//i.test(value)
    ? value
    : /^[a-z0-9-]+(?:\.[a-z0-9-]+)+\/\S*/i.test(value)
      ? `https://${value}`
      : ''
  if (!normalized) return null
  try {
    const host = new URL(normalized).hostname.toLowerCase().replace(/^(?:www|m|mobile|mbasic|web|old|np)\./, '')
    if (host.includes('youtube.com') || host === 'youtu.be') return 'youtube'
    if (host.includes('tiktok.com')) return 'tiktok'
    if (host.includes('instagram.com') || host === 'instagr.am') return 'instagram'
    if (
      host === 'threads.net' ||
      host.endsWith('.threads.net') ||
      host === 'threads.com' ||
      host.endsWith('.threads.com')
    ) return 'threads'
    if (
      host.includes('facebook.com') ||
      host === 'fb.watch' ||
      host === 'fb.com' ||
      host === 'fb.me'
    ) return 'facebook'
    if (
      host === 'x.com' ||
      host.includes('twitter.com') ||
      host === 't.co' ||
      host === 'fxtwitter.com' ||
      host === 'vxtwitter.com'
    ) return 'x'
    if (host === 'pin.it' || host.includes('pinterest.')) return 'pinterest'
    if (host.includes('reddit.com') || host === 'redd.it' || host === 'v.redd.it') return 'reddit'
    if (host.includes('pixiv.net') || host.includes('pximg.net')) return 'pixiv'
    if (host.includes('spotify.com') || host === 'spotify.link' || host === 'spoti.fi') return 'spotify'
    if (host.includes('soundcloud.com')) return 'soundcloud'
    return null
  } catch {
    return null
  }
}
