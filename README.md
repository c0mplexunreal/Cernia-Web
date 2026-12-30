<div align="center">

<img src="web-ui/public/logo.svg" alt="Cernia Web Logo" width="84" height="84" />

# Cernia Web

**Fast, self-hostable media studio to download, compress and convert media in the browser.**

![Status](https://img.shields.io/badge/status-archived%20%2F%20open--source-slate?style=flat-square)
![Rust](https://img.shields.io/badge/backend-Rust%20%2B%20Axum-000000?style=flat-square&logo=rust)
![React](https://img.shields.io/badge/frontend-React%2019%20%2B%20Vite-20232a?style=flat-square&logo=react&logoColor=61dafb)
![TypeScript](https://img.shields.io/badge/TypeScript-5.7-3178c6?style=flat-square&logo=typescript&logoColor=white)
![Tailwind CSS](https://img.shields.io/badge/Tailwind-4.x-0f172a?style=flat-square&logo=tailwindcss&logoColor=38bdf8)

</div>

> [!NOTE]
> **Archived Project:** Cernia Web is no longer actively maintained and is open-sourced as-is for learning, self-hosting and reference.

---

## Highlights

| Tool | What it does |
| --- | --- |
| **01 · Download** | Extract video (`MP4`), audio (`MP3` / `M4A`), images (`JPG` / `PNG` / `WebP`), stories, albums and thumbnails from **11 platforms**. |
| **02 · Compress** | Target-size compression for Video, Audio, Image and GIF powered by `ffmpeg` and `gifsicle`. |
| **03 · Convert** | Fast format conversion across video/audio/image formats plus Video-to-GIF with automatic resizing. |

### Supported Platforms

`YouTube` · `TikTok` · `Instagram` · `Threads` · `Facebook` · `X / Twitter` · `Pinterest` · `Reddit` · `Pixiv` · `Spotify` · `SoundCloud`

### Additional Capabilities

- **Works without an account:** Immediate usage with per-device cookie and IP-based quota tracking.
- **SSRF-safe URL resolver:** Manual HTTP and HTML soft-redirect resolution with domain allowlists, hop limits and private/loopback IP blocking.
- **Optional OAuth2 & Plans:** Discord and Google OAuth2 sign-in with manual account linking and atomic JSON storage (`plans.json`, `accounts.json`, `requests.json`).
- **Admin Dashboard (`/ops`):** Optional `OPS_TOKEN`-gated view for jobs, `TMP_DIR` disk usage, plans and upgrade requests.
- **Integrations:** Optional Discord bug-report webhook (with image magic-byte validation) and SePay auto-approval payment webhook (`/api/webhooks/payment`).
- **Responsive UI:** Dark and light themes designed for both desktop and mobile.

---

## Tech Stack

| Layer | Technologies |
| --- | --- |
| **Backend** | Rust (2021), Axum 0.7, Tokio, Reqwest (`rustls-tls`), Serde, Tower HTTP |
| **Frontend** | React 19, TypeScript 5.7, Vite 6, Tailwind CSS 4 |
| **CLI Engines** | `ffmpeg` / `ffprobe`, `yt-dlp`, `gallery-dl`, `gifsicle` |

## Project Structure

```text
Cernia-Web/
├── backend-rs/            # Rust API server & media processing engine
│   ├── src/
│   ├── Cargo.toml
│   └── .env.example
├── web-ui/                # React + Vite + Tailwind frontend
│   ├── public/
│   ├── src/
│   └── package.json
└── README.md
```

---

## Quick Start

### Prerequisites

- **Rust** toolchain (`cargo`)
- **Node.js** 18+ and `npm`
- **External binaries** on `PATH` (or set via `.env`):
  - `ffmpeg` and `ffprobe` *(required for compression, conversion and merging)*
  - `yt-dlp` *(required for media downloads)*
  - `gallery-dl` *(optional, for image galleries/albums)*
  - `gifsicle` *(optional, for GIF optimization)*

### 1. Build the frontend

```bash
cd web-ui
npm install
npm run build
```

### 2. Configure the backend

```bash
cd backend-rs
cp .env.example .env
```

Edit `backend-rs/.env` to fit your environment.

<details>
<summary><strong>View key environment variables</strong></summary>

| Variable | Description | Default |
| --- | --- | --- |
| `PORT` | Backend HTTP port | `8080` |
| `ALLOWED_ORIGINS` | Comma-separated allowed CORS origins | `http://localhost:5173,...` |
| `PUBLIC_BASE_URL` | Base URL used for OAuth2 callbacks | `http://127.0.0.1:8080` |
| `STATIC_DIR` | Path to built frontend assets | `../web-ui/dist` |
| `TMP_DIR` | Temporary directory for uploads and jobs | `tmp` |
| `MAX_UPLOAD_MB` | Upload size limit for compress/convert | `300` |
| `MAX_DOWNLOAD_MB` | Download size limit (Free / Guest) | `800` |
| `MAX_PRO_DOWNLOAD_MB` | Download size limit (Pro / Developer) | `1500` |
| `MAX_CONCURRENT_JOBS` | Global concurrent job limit | `3` |
| `JOB_TIMEOUT_SEC` | Per-job timeout in seconds | `300` |
| `OPS_TOKEN` | Enables `/ops` dashboard (empty = `404`) | *(empty)* |
| `SESSION_SECRET` | HMAC secret for OAuth2 session cookies | *(ephemeral)* |
| `TRUST_PROXY_HEADERS` | Read `CF-Connecting-IP` / `X-Forwarded-For` | `false` |

See [`backend-rs/.env.example`](backend-rs/.env.example) for the complete list (OAuth2, Discord webhooks, SePay webhook and external tool paths).

</details>

### 3. Run the server

```bash
cd backend-rs
cargo run --release
```

For frontend development with hot reload:

```bash
cd web-ui
npm run dev
```

---

## Security Notes

> [!WARNING]
> - Never commit `.env`, `cookies.txt`, OAuth secrets, webhook URLs or runtime `data/*.json` files.
> - Keep `TRUST_PROXY_HEADERS=false` unless running behind a trusted reverse proxy (Cloudflare / Nginx).
> - Generate strong random values for `OPS_TOKEN` and `SESSION_SECRET` before exposing an instance publicly.

---

<div align="center">

Open-sourced as-is · Feel free to fork, study and adapt.

</div>
