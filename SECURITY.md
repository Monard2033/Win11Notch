# Security Policy — Win11Notch

## Supported Versions

Only the latest release on `main` receives fixes and signed builds.

| Version | Supported |
|---|---|
| `0.3.x` | Yes |
| `< 0.3.0` | No |

## Threat Model & Local Listeners

Win11Notch runs offline-first on your local Windows user session with minimal privileges:

- **AI Agents Hook Server (`127.0.0.1:47824`)** binds strictly to loopback (`127.0.0.1`) so external network hosts cannot reach it.
- **Send-to-Phone File Shelf** listens on your LAN only while explicitly active and uses random ephemeral paths/codes for user-selected files.
- **Signed Builds (`C:\Program Files\Win11Notch\`)** are produced reproducibly from tagged source commits via `.github/workflows/release.yml` using GitHub Actions.

## Reporting a Vulnerability

If you discover a security issue, please report it responsibly without posting public exploit steps first:

- Open a private security advisory on GitHub Security (`https://github.com/Monard2033/Win11Notch/security/advisories/new`), or
- Open an issue marked `[Security]` at `https://github.com/Monard2033/Win11Notch/issues` with reproduction details without sensitive personal data.
