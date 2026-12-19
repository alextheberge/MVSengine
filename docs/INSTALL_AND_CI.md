# Pinning `mvs-manager` in repos and CI

This guide complements [USAGE.md](USAGE.md) and the install scripts under `scripts/`.

Identity is four-axis (`ARCH.FEAT.PROT.FIX-CONT`); package SemVer and release tags use **`ARCH.FEAT.FIX`**. See [CONTRACT_2X.md](CONTRACT_2X.md).

## Pinning by version (recommended)

Release assets follow this pattern (see GitHub Releases):

- `mvs-manager-<semver>-<target>.tar.gz` (or `.zip` on Windows)
- `checksums.txt` (SHA-256 for each archive)

Set `MVS_VERSION` (for example `v2.0.0`) and `MVS_REPO` when using [`scripts/install.sh`](../scripts/install.sh) so every machine and CI job installs the same build.

### GitHub Action (composite)

From a consumer workflow (path adjust if you vendor the action):

```yaml
jobs:
  mvs:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: alextheberge/MVSengine/.github/actions/setup-mvs@v2.0.0
        with:
          version: v2.0.0
          lint: "true"
          # optional bug-fix remediation:
          # remediate: "true"
          # fix: "true"
```

The action installs via checksum-verified `install.sh` and can run `mvs-manager lint` (with optional `--remediate` / `--fix` / `--auto-fix`).

### Shadow mode: try MVS with nothing at stake

`.github/actions/mvs-action` wraps `setup-mvs` and adds a `mode` input. In `shadow` mode it runs `lint --advisory` (always exits 0) and, on a `pull_request` event, posts or updates a single PR comment showing what MVS would require and — when the base branch's `mvs.json` is reachable — the axis diff from `report --format json` between the PR's base and head manifests:

```yaml
jobs:
  mvs-shadow:
    runs-on: ubuntu-latest
    permissions:
      pull-requests: write
    steps:
      - uses: actions/checkout@v7
      - uses: alextheberge/MVSengine/.github/actions/mvs-action@v2.0.0
        with:
          mode: shadow
```

Switch `mode: lint` (or `release`, identical today, intended as the final gate in a release job) once you're ready to make it blocking — same install, no PR comment, exits non-zero on drift like plain `lint`.

### npm `devDependency`

```bash
npm install --save-dev mvs-manager@2.0.0
npx mvs-manager lint --root . --manifest mvs.json
npx mvs-manager generate --root . --manifest mvs.json --context cli --fix
```

The [`packages/mvs-manager`](../packages/mvs-manager) package downloads the same release binary and verifies `checksums.txt`.

### Bug-fix release recipe

When code changes are internal fixes (no FEAT/PROT drift):

```bash
mvs-manager generate --root . --manifest mvs.json --context cli --fix
# then sync package version from arch.feat.fix (Cargo/npm dogfood scripts)
```

### mise / asdf-style `.tool-versions`

Example (adjust version and checksum URL to your release):

```text
# .tool-versions — use a custom plugin or a small wrapper; see below for curl pattern
mvs-manager 2.0.0
```

Because `mvs-manager` is not bundled as a core mise plugin, the portable pattern is a **one-line install step** in `mise.toml` `[tasks]` or in CI that runs `install.sh` with a pinned `MVS_VERSION`.

### GitHub Actions (pinned install)

Use a dedicated step with environment variables so forks can point at their own repo:

```yaml
env:
  MVS_NO_UPDATE_CHECK: "1"
  MVS_VERSION: "v2.0.0"
  # Optional: avoid anonymous GitHub API rate limits on busy org runners
  GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}

jobs:
  mvs:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - name: Install mvs-manager
        run: |
          curl -fsSL https://raw.githubusercontent.com/alextheberge/MVSengine/master/scripts/install.sh | bash
        env:
          MVS_INSTALL_DIR: ${{ github.workspace }}/.local/bin
          MVS_VERSION: ${{ env.MVS_VERSION }}
      - name: Lint manifest
        run: |
          echo "${{ github.workspace }}/.local/bin" >> "$GITHUB_PATH"
          mvs-manager lint --root . --manifest mvs.json --format json
```

The `install.sh` script verifies `checksums.txt` for the downloaded archive. The `mvs-manager self-update` command performs the same style of verification in-process (HTTPS download, SHA-256 of the archive, extract), runs the staged binary, and only then replaces the installed executable. `self-update --rollback` restores the previous binary. It does not execute the remote install script.

## CI environment variables

| Variable | Purpose |
|----------|---------|
| `MVS_NO_UPDATE_CHECK` | Set to any non-empty value to disable interactive stderr “update available” hints (recommended in CI). |
| `GITHUB_TOKEN` or `MVS_GITHUB_TOKEN` | Authenticated GitHub API access for update checks or `self-update --check` if you hit rate limits. |
| `MVS_REPO` / `MVS_UPDATE_REPO` | `owner/name` for releases and raw install scripts (forks and private mirrors). Same semantics as `install.sh`. |
| `MVS_ALLOW_UNSAFE_SELF_UPDATE` | Set to `1`/`true`/`yes`/`on` only if you intentionally run `self-update` from a Cargo build directory or other non-standard location. |
| `MVS_LEGACY_SHELL_INSTALL` | Set to `1`/`true`/`yes`/`on` to force `self-update` to use the legacy `curl \| bash` / `irm \| iex` install script path. Default is in-process verified install; this escape hatch is for troubleshooting only. |
| `MVS_MINISIGN_PUBLIC_KEY` | Optional override of the embedded minisign public key (two-line `minisign.pub` contents) used when verifying `checksums.txt.minisig` during `self-update`. |

## First-party CI (this repository)

Pull requests run the same Rust gate on **ubuntu-latest**, **macos-latest**, and **windows-latest** via [`scripts/ci/run_full_ci.sh`](../scripts/ci/run_full_ci.sh) (bash + `cargo`, no GNU `make` required on Windows). A separate job runs **`cargo deny check`** against [`deny.toml`](../deny.toml).

- **`make ci`** — full gate when GNU make is available (local Linux/macOS habit).
- **`make ci-bash`** or **`bash scripts/ci/run_full_ci.sh`** — same steps as CI on any host with bash + Rust.

## Optional fuzz workflow

The **Fuzz** GitHub Actions workflow (manual `workflow_dispatch`) performs a short `cargo fuzz` run against the checksum parser harness under `fuzz/`.

## CI snippets for other platforms

Each of these installs via `scripts/install.sh` (pin `MVS_VERSION`/`MVS_REPO` as above) and runs shadow mode — swap `--advisory` for a blocking gate once you're ready.

### GitLab CI

```yaml
mvs-shadow:
  stage: test
  script:
    - MVS_VERSION=v2.0.0 MVS_NO_UPDATE_CHECK=1 bash -c "curl -fsSL https://raw.githubusercontent.com/alextheberge/MVSengine/master/scripts/install.sh | bash"
    - export PATH="$HOME/.local/bin:$PATH"
    - mvs-manager lint --advisory --format json
```

### CircleCI

```yaml
jobs:
  mvs-shadow:
    docker:
      - image: cimg/base:current
    steps:
      - checkout
      - run:
          name: Install mvs-manager
          command: MVS_VERSION=v2.0.0 MVS_NO_UPDATE_CHECK=1 curl -fsSL https://raw.githubusercontent.com/alextheberge/MVSengine/master/scripts/install.sh | bash
      - run:
          name: MVS shadow report
          command: $HOME/.local/bin/mvs-manager lint --advisory --format json
```

### Azure Pipelines

```yaml
steps:
  - script: |
      MVS_VERSION=v2.0.0 MVS_NO_UPDATE_CHECK=1 curl -fsSL https://raw.githubusercontent.com/alextheberge/MVSengine/master/scripts/install.sh | bash
      "$HOME/.local/bin/mvs-manager" lint --advisory --format json
    displayName: 'MVS shadow report'
```

### Buildkite

```yaml
steps:
  - label: ":mvs: shadow report"
    command: |
      MVS_VERSION=v2.0.0 MVS_NO_UPDATE_CHECK=1 curl -fsSL https://raw.githubusercontent.com/alextheberge/MVSengine/master/scripts/install.sh | bash
      "$HOME/.local/bin/mvs-manager" lint --advisory --format json
```

## pre-commit framework hook

[`.pre-commit-hooks.yaml`](../.pre-commit-hooks.yaml) at this repository's root defines two hooks for the [pre-commit](https://pre-commit.com) framework. Both use `language: system`, so `mvs-manager` must already be on `PATH` (install it as a separate step, e.g. via `make install` or `scripts/install.sh`, in whatever sets up the rest of your pre-commit environment):

```yaml
# .pre-commit-config.yaml
repos:
  - repo: https://github.com/alextheberge/MVSengine
    rev: v2.0.0
    hooks:
      - id: mvs-lint-advisory   # shadow mode: reports drift, never blocks the commit
      # - id: mvs-lint          # blocking: fails the commit on drift
```

## Diagnostics

Run `mvs-manager doctor --format json` in CI to dump resolved paths, tool availability, update-related configuration, and the active `self_update_install` mode (`verified_in_process` vs `legacy_shell`) when debugging install issues.
