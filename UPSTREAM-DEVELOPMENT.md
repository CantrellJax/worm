## Merging upstream Cap into this fork

Name, icon and logo live behind one door so upstream files stay close to upstream:

- `crates/fork-brand/brand.json` holds the name, the `zworm` command, the skill name, the kept identifiers and the macOS strings. `crates/fork-brand/templates/` holds the agent skill and CLI help. `crates/fork-brand/kept-names.json` lists every old-name identifier that must not change, with the reason.
- `apps/desktop-gpui/assets/branding/brand.svg` is the one master for the art. It paints only through named gradients, and `palette` in `brand.json` holds every colour. `assets/branding/skins/<name>/` holds a skin: its own `brand.svg` and `palette.json`. A skin has its own artwork and always shares the master's `glyph` and `wordmark`. Stored skins are validated but not shipped; the app has no skin switching yet. `node scripts/fork-brand-assets.mjs` writes the palette into the master and regenerates every size, the tray template and the Worm Mode glyph from it. It needs `rsvg-convert` and macOS `iconutil`.
- `tauri.conf.json` and `Info.plist` stay upstream's. `scripts/fork-brand.mjs` passes the identity to `tauri bundle` as a config overlay and stamps the plist of the built app in `scripts/bundle-ux-walk.mjs`.
- Upstream's window titles and catalog strings stay in place. `fork_brand::text` brands them when the app runs, and a test build keeps upstream's words so upstream's tests stay unchanged.
- The cloud Worker imports `brand.json` and fills `%app%` in its pages.
- `walk_mode_name` in `brand.json` names the walk recording mode (Worm Mode). Rust reads it as `fork_brand::WALK_MODE_NAME`; `fork_brand::mode_text`, the locale overlay and the templates spell `%walk%` with it; the walk engine reads it through `apps/desktop-gpui/ux-walk/walk-brand.mjs`, and the bundler ships `brand.json` beside it. `walk_noun` is what one walk is called in running text; `fork_brand::mode_text` spells `%noun%` with it and `%app%` with the app name. Code identifiers, settings keys and saved walks keep their `ux_walk` names.

To rename: change `brand.json`, moving the old name into `former_names` so saved window rules follow it, replace `brand.svg`, run the asset script, and update the prose docs listed in `kept-names.json`. `node --test scripts/fork-branding.test.mjs` fails on any hard-coded name elsewhere.

The dock icon is the one image still at an upstream path, because two upstream files embed it. A nested `.gitattributes` in `apps/desktop-gpui/assets/` marks it `merge=ours`, and `apps/desktop-gpui/assets/branding/` keeps its master. Logos are drawn from a fork overlay in `src/ux_walk/assets.rs` instead, and the app icons from `assets/branding/app/`. The `ours` driver is not built into Git, so define it once per clone (worktrees share it) before merging, and turn on rerere for repeated conflicts:

```bash
git config merge.ours.driver true
git config rerere.enabled true
git config rerere.autoupdate true
```

After each merge, run `node --test scripts/fork-branding.test.mjs`. It fails when an upstream path no longer matches its master, upstream stopped drawing a protected path, or a fork name appears outside the door; re-copy the master, move it to the new path and update the guard, or route the name through the door.

`cargo test` and the app's build script help too: the build fails on any English string that names a Cap service and has no replacement in `apps/desktop-gpui/locales-fork/en.toml`, and `entitlement.rs` lists every place upstream checks a plan or an account, so a new one fails its test.

### Kept apart from upstream

- `apps/desktop-gpui/src/fork_policy.rs` holds the switches for upstream features Worm leaves out. `NOTES` hides Notes (meeting notes, calendar, Ask), which runs on upstream's cloud, accounts and paid plan. `LINKS_FOLLOW_EDITS` keeps an edited screenshot from being uploaded again by itself.
- Uploads go through `fork_sharing.rs` to your own sharing server; upstream's upload code stays in place behind it.
- Workflows that need upstream's runners, secrets or release accounts are deleted. Git reports a changed one as a conflict: keep the deletion, and delete new ones of that kind. Check `gh workflow list --all` after a merge, because a workflow under a new file name starts enabled.

### The upstream job

`.github/workflows/ux-walk-upstream.yml` runs `scripts/upstream-sync.sh` every day. When upstream merges cleanly it updates the `upkeep/cap-upstream` branch and its draft pull request, with lockfiles regenerated. When it does not, it opens or updates one issue labelled `upstream-conflict` with the conflicted files, comments only when that list changes, and closes the issue once the merge lands. The run fails while that issue is open, and once the pull request has waited a week, so that whoever watches `main` hears of it. It never adds workflow files. `scripts/upstream-sync.sh` with no arguments shows what it would do.

Merging runs upstream's code, so the work is split. The `merge` job can only read this repository; it merges, runs the checks and hands over the merge commit as a git bundle, or a log when a check fails. The `publish` job holds the token that can write and runs only our `main`. It reads those two files, each up to a size limit, out of this run's artifact without unpacking it, and refuses an artifact that holds anything else. It takes the bundle as untrusted: it pushes only a single merge of the two commits chosen before either job ran, whose files are what git gives for that merge apart from lockfiles and left-out workflows. It commits those files itself, with a fixed author and message. The lockfiles still come from the job that runs upstream's code, so check their changes before merging.

To merge by hand, merge a pinned upstream commit with `git merge --no-ff <sha>`. Never squash or rebase it: the next merge would start over. Take upstream's `Cargo.lock`, `apps/desktop-gpui/Cargo.lock` and `bun.lock`, then let `cargo metadata` in each workspace and `bun install` add ours.

## Upstream Cap development and self-hosting

The remaining documentation describes the underlying Cap platform. Its cloud features require the appropriate service or a self-hosted deployment.

## Self-Hosting

The fastest way to self-host Cap Web is Docker Compose:

```bash
git clone https://github.com/CapSoftware/Cap.git
cd Cap
docker compose up -d
```

Cap will be available at `http://localhost:3000`.

Login links appear in the service logs when email is not configured:

```bash
docker compose logs cap-web
```

### Deployment Options

| Method | Best for |
| --- | --- |
| Docker Compose | VPS, home servers, and any Docker-capable host |
| [Railway](https://railway.com/new/template/PwpGcf) | One-click managed hosting |
| Coolify | Self-hosted PaaS deployments with `docker-compose.coolify.yml` |

[![Deploy on Railway](https://railway.com/button.svg)](https://railway.com/new/template/PwpGcf)

For production, configure public URLs and replace the default secrets before exposing the deployment to the internet:

```bash
CAP_URL=https://cap.yourdomain.com
S3_PUBLIC_URL=https://s3.yourdomain.com
```

See the [self-hosting guide](https://cap.so/docs/self-hosting) for email setup, AI providers, SSL, storage, production hardening, and troubleshooting.

## Local Development

Cap is a Turborepo monorepo with Rust, GPUI, TypeScript, Next.js, Drizzle, MySQL, Tailwind CSS, and shared media crates.

Requirements:

- Node.js 24 or newer
- Bun 1.4.4
- Rust 1.88 or newer, and 1.95.0 for `apps/desktop-gpui`
- Docker for MySQL, MinIO, and local services

Install and set up the repo:

```bash
bun install
bun run env-setup
bun run cap-setup
```

Common commands:

| Command | Purpose |
| --- | --- |
| `bun run dev` | Start the full local development stack |
| `bun run dev:web` | Start the web app without the desktop app |
| `bun run dev:desktop` | Start the desktop app |
| `bun run build` | Build the workspace |
| `bun run gpui:build` | Build the desktop release |
| `bun run lint` | Run Biome linting |
| `bun run format` | Format with Biome |
| `bun run typecheck` | Run TypeScript project references |
| `cargo test -p <crate>` | Run Rust tests for a crate |

Database commands:

| Command | Purpose |
| --- | --- |
| `bun run db:generate` | Generate database artifacts |
| `bun run db:push` | Push schema changes |
| `bun run db:studio` | Open Drizzle Studio |

## Repository Map

| Path | What lives there |
| --- | --- |
| `apps/desktop-gpui` | GPUI desktop app |
| `apps/web` | Next.js web app for marketing, docs, dashboard, sharing, API routes, and auth |
| `apps/cli` | Rust CLI |
| `apps/media-server` | Media processing service used by the web app |
| `apps/discord-bot` | Discord integration |
| `packages/database` | Drizzle schema and database access |
| `packages/ui` | Shared React UI |
| `packages/web-backend` | Backend service layer |
| `packages/web-domain` | Web domain models and types |
| `packages/env` | Environment validation |
| `packages/sdk-embed` | Embed SDK |
| `packages/sdk-recorder` | Recorder SDK |
| `crates/*` | Recording, capture, camera, audio, encoding, rendering, muxing, export, and test crates |
| `scripts/*` | Setup, analytics, build, and maintenance tooling |
| `infra/*` | Infrastructure configuration |

The web API uses Effect and `@effect/platform` HTTP APIs. Desktop capture and export paths are backed by Rust crates for fast recording, rendering, and platform-specific media access.

## Analytics

Cap uses [Tinybird](https://www.tinybird.co) for viewer telemetry dashboards. Set `TINYBIRD_ADMIN_TOKEN` or `TINYBIRD_TOKEN` before running analytics commands.

| Command | Purpose |
| --- | --- |
| `bun run analytics:setup` | Deploy Tinybird datasources and pipes from `scripts/analytics/tinybird` |
| `bun run analytics:check` | Validate that the Tinybird workspace matches the app expectations |

`analytics:setup` can remove Tinybird resources outside the checked-in analytics configuration. Use it only against the workspace you intend to manage from this repo.

## Contributing

Cap is built in public. Issues, pull requests, design feedback, bug reports, docs fixes, and bounties are welcome.

- Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.
- Join the community on [Discord](https://cap.link/discord).
- Check open bounties on [Algora](https://console.algora.io/org/CapSoftware/bounties?status=open).

## License

Portions of this software are licensed as follows:

- Code in the `cap-camera*` and `scap-*` crate families is licensed under the MIT License. See [licenses/LICENSE-MIT](https://github.com/CapSoftware/Cap/blob/main/licenses/LICENSE-MIT).
- Third-party components are licensed under the original license provided by their owner.
- All other content not mentioned above is available under the AGPLv3 license as defined in [LICENSE](https://github.com/CapSoftware/Cap/blob/main/LICENSE).

