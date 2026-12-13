# FilePorter production release sign-off

**Release:** FilePorter 0.1.0 · backend contract 0.7.0
**Branches:** fileporter-backend `production` · fileporter-frontend `production`
**Prepared:** 13 December 2026

Each item needs the named role's approval before the installers are
published. Items already checked were verified by the engineering run
recorded in `e2e/report` (see "Evidence").

## Engineering (verified)
- [x] Developer-only features removed (top bar Mode/Platform switch, screen notes, fake window frame, browser prototype with mock data, unfinished Insights screens, developer Settings card, placeholder shell).
- [x] Test-only overrides (data folder, Trash folder, key file) compiled out of release builds; test hooks only with `--features e2e`.
- [x] Backend: format, lint and the full test suite pass on macOS, Windows and Linux CI.
- [x] Frontend: type check, unit tests and production build pass.
- [x] End-to-end click-through of the release build on macOS and Windows (report attached).
- [x] Installers build for macOS (.app, .dmg) and Windows (.msi, setup .exe).

## Required before publishing (open)
| # | Item | Owner | Status |
|---|---|---|---|
| 1 | macOS Developer ID certificate, signing and notarization | Release manager | ☐ |
| 2 | Windows code-signing certificate (EV recommended) | Release manager | ☐ |
| 3 | EULA approved by legal (`docs/legal/EULA.md`) and added to the installers | Legal | ☐ |
| 4 | Privacy notice approved and published (`docs/legal/PRIVACY.md`) | Legal / DPO | ☐ |
| 5 | Open-source licence notices compiled for the bundled dependencies | Legal / Engineering | ☐ |
| 6 | Release version number set (currently 0.1.0) | Product | ☐ |
| 7 | Manual check on a clean Windows 10/11 and macOS 11+ machine with the signed installers | QA | ☐ |
| 8 | Two-computer sharing check over real Wi-Fi (CI tests two instances on one machine) | QA | ☐ |
| 9 | Support contact and update policy decided | Product | ☐ |

## Approvals
| Role | Name | Decision | Date |
|---|---|---|---|
| Engineering lead | | ☐ Approve ☐ Reject | |
| QA lead | | ☐ Approve ☐ Reject | |
| Product owner | | ☐ Approve ☐ Reject | |
| Legal | | ☐ Approve ☐ Reject | |
| Security | | ☐ Approve ☐ Reject | |

## Evidence
- End-to-end report: `e2e-report-2026-12-13.html` (macOS and Windows runs, screenshots)
- CI: `.github/workflows/ci.yml` (tests) and `.github/workflows/release.yml` (installers + end-to-end)
- Production build notes: `docs/production.md`
