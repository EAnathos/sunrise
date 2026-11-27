# sunrise-mod-registry

A small web service for `playsunrise.net/api/mods/*`, in its own Cargo workspace (the game's workspace never builds a
web server). It talks to GitHub with a bot token on the registry repository, `sunrise-org/sunrise-mods` by default.

**Mod authors don't publish through this crate.** A release is made by the shared release workflow
(`cargo sunrise-mod release`), signed there, picked up by the registry bot, checked and reviewed on a pull request to
sunrise-mods. Start at [Publishing your mod](../../docs/modding/src/how-to/publish.md). The old index and its format
are in [docs/modding/src/reference/registry-index.md](../../docs/modding/src/reference/registry-index.md).

## What the code implements

- **GitHub sign-in and sessions.** A session is a signed cookie holding the GitHub login and id. The user's OAuth
  token is used once, to read them, and dropped. The sign-in asks for no scope.
- **Ratings.** Signed-in players rate projects 1 to 5 stars: one rating per GitHub account and project, which they can
  change, never their own project's, and only for a project whose entry is on the registry's `main`. This is the only
  data the service keeps, in one SQLite file (`REGISTRY_DB`); it shows totals, never who rated.
- **Native-build requests** (`/api/native-builds`, also served at `/api/mods/native-builds`). A request names a
  target, a base commit and a set of registry native mods (id, version, file SHA-256). The service checks the mods
  against the entries on `main` and `revoked.toml`, answers `ready` with the archive and signature addresses when
  the release `native-builds-<base>` of the registry repository already has the archive, and otherwise dispatches the
  registry repository's `native-build.yml` workflow (not again for the same request within 15 minutes) and answers
  `queued`. A poll answers `ready` or `queued` for a request key. The targets are `x86_64-unknown-linux-gnu`,
  `x86_64-pc-windows-gnu`, `x86_64-pc-windows-msvc` and `aarch64-apple-darwin`. The request key, file names and
  signature layout are `sunrise_release_sign::native_build`. This README doesn't say whether the running service or
  its callers use these routes.
- **Upload submission** (`POST /api/mods/submit`). Code from the earlier upload form is still here: a multipart
  `entry` (the page's JSON) with a `file`, or with `edit` and no file ("Edit project"), plus the `icon` and up to 8
  `screenshot` images. It runs the file's checks (`sunrise_mod_package::index::inspect`, the zip's own checks in
  `src/archive.rs`, the signature), uploads the file to the registry's `staging` release as `<sha256>.<extension>`,
  and opens a pull request adding or updating `mods/<id>.toml` (and its images). It is not how a release is made
  now; use the release workflow above. A submission that names a `repo` is refused (400), and so is an update to an
  entry still listed by its repository (409).

| Route | |
| --- | --- |
| `GET /api/mods/auth/login` | Starts the GitHub sign-in; `?back=/mods`, `/mods/<id>` or `/mods/submit` comes back to that page (the default is `/mods/submit`) |
| `GET /api/mods/auth/callback` | GitHub's redirect: sets the session, then back to the page |
| `POST /api/mods/auth/logout` | Ends the session |
| `GET /api/mods/me` | `{login, csrf}`, or 401 |
| `GET /api/mods/ratings` | `{projects: {<id>: {average, count}}}` for every rated project; cached a minute |
| `GET /api/mods/<id>/rating` | The signed-in account's own `{stars}` (null when it hasn't rated), or 401 |
| `POST /api/mods/<id>/rating` | JSON `{stars}`, 1 to 5: sets or changes it; `{stars, average, count}` or `{error}` |
| `POST /api/mods/submit` | The upload submission above; `{pull_request}` or `{error}` |
| `POST /api/native-builds`, `POST /api/mods/native-builds` | JSON `{target, base, mods: [{id, version, sha256}]}` (1 to 64 mods): `{status, key, tag, archive, signature, url, sig_url}` |
| `GET /api/native-builds`, `GET /api/mods/native-builds` | `?target=&base=&key=` (a 40-digit commit, a 64-digit request key): the same answer for that request |
| `GET /healthz` | `ok` |

A rating or a submission must come from `REGISTRY_PUBLIC_URL`'s origin with the session's `X-CSRF-Token`. Limits per
hour: six submissions per account and sixty in all; thirty ratings per account and 600 in all; twelve native-build
requests per client address and 120 in all; 120 polls per address and 1200 in all (the address is `X-Real-IP`, else
the last `X-Forwarded-For` hop).

## Owner updates

Applies to the upload submission only. A submission is an *owner update* when the submitter's GitHub id is in the
entry's `owner_ids` on the registry's `main` and the only change to the entry is one new version (key, owners, icon,
kind, id, name, summary, description, authors, licence, source, categories, tags and screenshots as they were; a
signature when the entry has a key). Then, and only when `REGISTRY_UPDATE_KEY` is set, the pull request's body ends
with a trailer and it gets the label `owner-update`. An owner matched by login alone (an entry with no `owner_ids`)
never gets the trailer. An "Edit project" pull request is labelled `owner-edit` and carries no trailer.

```
<!-- owner-update
format: v2
id: coords_hud
version: 0.1.0
sha256: <hex>
file: coords_hud-0.1.0.smod
submitter: alice
submitter_id: 7
hmac: <hex HMAC-SHA256 with REGISTRY_UPDATE_KEY of "owner-update-v2\n<id>\n<version>\n<sha256>\n<file>\n<submitter>\n<submitter_id>">
-->
```

What the registry repository's workflow must check, and the order of deployment, is in
[docs/api/owner-update-v2.md](../../docs/api/owner-update-v2.md). That page says every registry pull request is
reviewed before it merges; the trailer only says who submitted it. Everything else (a new project, a changed page or
key, no secret) opens the pull request without a trailer.

A refused request is always `{error}` JSON, and a refused submission is answered once the upload is over (a browser
still sending when the answer comes reports a network error instead): 413 for a file over 64 MiB, 504 when GitHub
doesn't answer in time (30 s a call, 5 minutes for the file's upload), 502 for GitHub's other failures.

## Running it

```sh
cargo test                     # against a mock GitHub (tests/submit.rs)
REGISTRY_PUBLIC_URL=http://localhost:4173 REGISTRY_SESSION_KEY=... GITHUB_CLIENT_ID=... GITHUB_CLIENT_SECRET=... \
  GITHUB_BOT_TOKEN=... REGISTRY_REPO=you/sunrise-mods-test REGISTRY_DB=/tmp/registry.sqlite3 cargo run
```

| Variable | |
| --- | --- |
| `REGISTRY_PUBLIC_URL` | The site, `https://playsunrise.net`: the OAuth callback is `<it>/api/mods/auth/callback` |
| `REGISTRY_SESSION_KEY` | 32 characters or more, random: signs sessions |
| `GITHUB_CLIENT_ID`, `GITHUB_CLIENT_SECRET` | The OAuth app |
| `GITHUB_BOT_TOKEN` | Fine-grained, the registry repository only: Contents and Pull requests read and write; the native-build dispatch also needs Actions write there |
| `REGISTRY_UPDATE_KEY` | Optional, random, 32 characters or more: signs owner updates' trailers. Unset: no trailer and no label. The same value is the secret `REGISTRY_UPDATE_KEY` of sunrise-mods |
| `REGISTRY_REPO` | Default `sunrise-org/sunrise-mods` (`sunrise_mod_package::index::REGISTRY_REPO`): the repository its entries, `staging` and native-build releases, branches and pull requests are in. Set explicitly for a test repository |
| `REGISTRY_DB` | The ratings' SQLite file: default `/data/registry.sqlite3`, the volume |
| `PORT` | Default 8080 |

On Railway it is the service `sunrise-mod-registry` of the project `sunrise-site`, next to the website: built from
`main` with this `Dockerfile` from the repository root (it copies all of `crates/`, `tools/layering/mod_vocab_state.json` and
`tools/mixins/narrow-reference-rule.patch`: `sunrise-mod-vocab`'s build script reads the game's hook sources and that
inventory, and `sunrise-mod-package` includes that patch; the `mod-registry` workflow builds the image), health check `/healthz`, no public
domain, and the volume `registry-data` at `/data` for the ratings. The
website's Caddy sends `/api/mods/*` to it over Railway's private network (`REGISTRY_UPSTREAM` on the website service:
`http://sunrise-mod-registry.railway.internal:8080`). `railway.json` lists the same settings; Railway reads them from
the service, not from the file.
