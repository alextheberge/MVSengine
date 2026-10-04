# Release Playbook

## Local packaging (single target)

```bash
make release-host
```

Or explicit target:

```bash
make release-target TARGET=x86_64-unknown-linux-gnu
```

Artifacts are written to `dist/<version_tag>/`.

## What gets produced
- `mvs-manager-<version>-<target>.<tar.gz|zip>`
- `*.sha256` per archive
- `checksums.txt` aggregate checksum file

## GitHub release pipeline

Workflow: `.github/workflows/release.yml`

Trigger options:
- Push a tag: `vX.Y.Z`
- Push changes to `mvs.json` or `Cargo.toml` on `main`/`master` (auto-tags canonical version and dispatches release)
- Manually run `Auto Tag Version` from Actions UI (`Run workflow`) to force tag/release dispatch
- Manual dispatch from Actions UI

Before release:

```bash
make dogfood-sync-version
make ci
```

Automated equivalent (sync + CI + commit version files + push branch):

```bash
make release-github
```

`release-github` pushes your current branch (default `origin`) so `Auto Tag Version` can create the canonical `vX.Y.Z` tag and dispatch `Release`.

## Release candidate flow

Prereleases use an explicit tag suffix instead of the canonical auto-tag path.

```bash
make release-rc RELEASE_TAG_SUFFIX=rc1 RELEASE_ALLOW_NON_DEFAULT=true
```

That flow:

1. Syncs `Cargo.toml` to `<ARCH>.<FEAT>.<PROT>-rcN`.
2. Keeps `mvs.json.identity.mvs` on the stable numeric base plus context suffix.
3. Runs the full local `ci` gate against that prerelease Cargo version.
4. Commits version files when needed.
5. Creates and pushes an explicit annotated tag such as `v1.0.0-rc1`.
6. Lets the `Release` workflow publish a GitHub prerelease automatically when the tag contains `-`.

Notes:

- Canonical auto-tagging on `main` or `master` remains for final `vX.Y.Z` releases only.
- `latest` installer resolution intentionally skips prerelease tags.
- To install an RC explicitly, pass the prerelease tag:

  ```bash
  MVS_VERSION=v1.0.0-rc1 scripts/install.sh
  ```

  ```powershell
  $env:MVS_VERSION = "v1.0.0-rc1"
  .\scripts\install.ps1
  ```

This enforces:
- `Cargo.toml` version = SemVer projection `ARCH.FEAT.FIX` (protocol axis stays in `mvs.json` only)
- canonical release tag = `vARCH.FEAT.FIX` (for example `mvs.json: 1.10.4.4-cli` => tag `v1.10.4`)

For prereleases, `Cargo.toml` may carry a suffix such as `1.0.0-rc1`, but its numeric base must still match the SemVer projection `arch.feat.fix` from `mvs.json`.

To print the tag or any other ecosystem's form of the projection (including prereleases), use `mvs-manager semver --for git-tag` etc.; see [USAGE.md](USAGE.md) section 10. `scripts/release/semver_from_mvs.sh` remains for use before the binary is built.

Identity format is four-axis: `ARCH.FEAT.PROT.FIX-CONT`. See [CONTRACT_2X.md](CONTRACT_2X.md).

Build matrix currently publishes:
- `x86_64-unknown-linux-gnu`
- `x86_64-apple-darwin`
- `aarch64-apple-darwin`
- `x86_64-pc-windows-msvc`

The workflow:
1. Builds each target in a dedicated job.
2. Packages archive + checksum per target.
3. Merges `checksums.txt`.
4. Optionally signs checksums with GPG when `MVS_GPG_PRIVATE_KEY` secret is configured.
5. Publishes or updates release assets for tag/dispatch events.

## Signature verification (optional)

If release includes `checksums.txt.asc` and you have the public key:

```bash
scripts/verify-release.sh <archive> checksums.txt checksums.txt.asc <public-key.asc>
```

Without signature files, checksum verification still works.
