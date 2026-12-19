# 3.x Public Contract

This document defines schema `https://mvs.dev/schema/v3`.

[CONTRACT_2X.md](CONTRACT_2X.md) remains the contract for schema v2 manifests and for the publication rules those manifests were generated under. v3 does not rewrite an identity that was already recorded. A v2 file loads with its counters and history intact. The next `generate` writes schema v3 and applies the rules below from that point forward.

v3 is a publication-rule change. The identity shape stays `ARCH.FEAT.PROT.FIX-CONT`. Evidence may also record `policy_hash` and `applied_policy`, the scan policy that produced the last generate. A manifest may also list `requires`, the upstream packages `check` reads.

## What this generation implements

- Loading schema v1, v2, and v3.
- On load, a v1 manifest (schema `https://mvs.dev/schema/v1`, or a three-part `ARCH.FEAT.PROT-CONT` identity) still migrates in memory to v2: `fix = prot`, four-part identity string. The file is not rewritten until a command writes it.
- Schema v2 loads as v2. Schema v3 loads as v3. Loading a v3 manifest does not downgrade it to v2.
- `generate` writes schema v3, including when no axis moved. `init` and `migrate` stamp schema v3 on a manifest they create.
- A `generate` that moves no axis leaves `identity.mvs` and `history` unchanged. The schema stamp may change from v2 to v3.
- The publication algebra in the next section.
- `check-manifest` accepts schema v2 and schema v3. Any other `$schema` is a warning.
- `mvs-manager schema` emits the v3 JSON Schema. `$id` and the `$schema` const are `https://mvs.dev/schema/v3`. Evidence accepts `policy_hash`, `applied_policy`, `data_contract_inventory`, `ai_schema_inventory`, and `surface`. The manifest accepts `requires` and `scan_policy.data_contract_roots`.
- `check` reads each `requires` entry from a local path. A directory is read as `mvs.json` inside it. A missing or unreadable upstream manifest fails closed. An `ARCH` mismatch, a `PROT` below `min_prot`, or a `PROT` above `max_prot` fails. Omitted `max_prot` means no upper bound. Empty `requires` succeeds. `check` does not fetch a registry.

Dogfood `mvs.json` is schema v3, identity `2.6.6.2-cli`. The first v3 generate found no feature, protocol, or public API drift from `2.6.6.1-cli`. `--fix` recorded that publication as package `2.6.2`.

## Publication algebra

`generate` and `lint` decide which increments to request from the classified inventory diff, not from hash inequality. The classification section below is the rule.

Given requested increments `arch_increment`, `feat_increment`, `prot_increment`, and `fix_increment`, all non-negative integers, the counters move as follows. `ARCH`, `FEAT`, and `PROT` are never reset.

| Condition | `ARCH` | `FEAT` | `PROT` | `FIX` |
|---|---|---|---|---|
| `arch_increment > 0` | `+= arch_increment` | unchanged by the arch increment | unchanged by the arch increment | set to `0` |
| `feat_increment > 0` | unchanged | `+= feat_increment` | unchanged by the feat increment | set to `0` |
| `prot_increment > 0` and neither arch nor feat incremented | unchanged | unchanged | `+= prot_increment` | `+= 1` |
| `prot_increment > 0` together with arch or feat | unchanged by this row | unchanged by this row | `+= prot_increment` | already `0` from the arch or feat row |
| only `fix_increment > 0` | unchanged | unchanged | unchanged | `+= fix_increment` |
| every increment is `0` | unchanged | unchanged | unchanged | unchanged |

`FIX` is set to `0` when `ARCH` or `FEAT` increased, because the published major or minor already moved. A `PROT` increase on its own adds 1 to `FIX` and does not zero `FIX` first. An explicit fix increment is applied only when no other increment was requested. Callers already suppress `--fix` in that case. The function keeps the same guard.

### Invariants

1. `ARCH`, `FEAT`, and `PROT` after the call are each greater than or equal to their values before the call.
2. When any requested increment is non-zero, the published triple `ARCH.FEAT.FIX` is strictly newer in SemVer precedence than the triple before the call.
3. When every requested increment is zero, `ARCH.FEAT.FIX` is unchanged.

Worked results:

| Start | Event | Identity after | Published |
|---|---|---|---|
| `2.6.6.1-cli` | `PROT + 1` only | `2.6.7.2-cli` | `2.6.1` → `2.6.2` |
| `1.10.4.7-cli` | `PROT + 1` only | `1.10.5.8-cli` | `1.10.7` → `1.10.8` |
| `1.10.4.7-cli` | `FEAT + 1` only | `1.11.4.0-cli` | `1.10.7` → `1.11.0` |
| `1.10.4.7-cli` | `ARCH + 1` only | `2.10.4.0-cli` | `1.10.7` → `2.10.0` |
| `1.10.4.7-cli` | `ARCH + 1` and `PROT + 1` | `2.10.5.0-cli` | `1.10.7` → `2.10.0` |
| `0.0.0.0-cli` | `FEAT + 1` and `PROT + 1` | `0.1.1.0-cli` | `0.0.0` → `0.1.0` |
| `2.6.6.1-cli` | schema stamp only | `2.6.6.1-cli` | `2.6.1` unchanged |

The v2 rule that a protocol bump resets `FIX` to 0 and then sets it to 1 is withdrawn. Under that rule, `2.6.6.1` published `2.6.1` again after a protocol-only bump, and `1.10.4.7` published `1.10.1`, which sorts as older. The v2 rule that an architecture bump zeros `FEAT` and `PROT` is also withdrawn. This repository’s own history entry from `0.3.7.7-cli` to `1.3.7.7-cli` already kept `FEAT` and `PROT` across an architecture bump.

`PROT` stays out of the registry triple. The patch step exists so a new artifact can be published. It does not tell a SemVer solver that callers broke.

## Classification

`generate` and `lint` call the same `mvs-core` decision. Hash inequality is no longer a bump. A pure addition requests `FEAT + 1` and leaves `PROT` alone. A removal requests `PROT + 1`, and the default range strategy becomes lock-step so `min_prot` rises to the new `PROT`. `--backwards-compatible N` and `--lock-step` still override that default. History stores the added and removed sets on the entry.

`--prot-break` attests a protocol break the crawler cannot see, the same kind of attestation as `--arch-break`. `--rebaseline` records the diff and the reason `Scan policy rebaseline. No axis increment.` without an inferred bump. Explicit `--arch-break` and `--prot-break` still apply during a rebaseline.

| Diff | Axes | Ranges |
|---|---|---|
| Public symbols added, none removed or changed | `FEAT + 1`. `PROT` unchanged | Widen `max_prot` up to the current `PROT`. Floor stays |
| Symbol removed, or the same symbol with a different signature | `PROT + 1`, and `FIX + 1` when `FEAT` did not move | Floor becomes the new `PROT` unless `--backwards-compatible N` |
| Same symbol and signature, file path changed | No axis | Unchanged |
| `@mvs-feature` name added | `FEAT + 1` | Unchanged |
| `@mvs-feature` or `@mvs-protocol` name removed | `PROT + 1` | Floor raises |
| New `@mvs-protocol` name, signatures compatible | `FEAT + 1` | Unchanged. An unseen break is `--prot-break` |
| AI schema entry added | `FEAT + 1` | Unchanged |
| AI schema entry removed, or the same entry with a different fingerprint | `PROT + 1` | Floor raises |
| AI schema file hash changed, named entries unchanged | No axis. Generate refreshes the hash | Unchanged |
| Hash-only AI schema, hash changed before entries were recorded | `PROT + 1`. The previous operations cannot be named | Floor raises |
| `--rebaseline`, or a policy delta that explains the whole public API diff | No inferred axis. History reason: rebaseline. The diff is still stored | Unchanged |
| Data-contract inventory changed | Lint fails and names the documents. `ARCH` moves only with `--arch-break` | Unchanged until that flag |

`symbol_id` is derived from the signature. The file path is metadata, so a move does not change `PROT`. A legacy row with an empty `symbol_id` is paired by deriving the id from its stored signature; when every old signature still pairs, generate does not bump. The public API hash stays `file|signature`.

`evidence.policy_hash` is the hash of the scan policy that produced the evidence. `evidence.applied_policy` is that policy. When the hash changes and every public API addition or removal is a symbol the new excludes, roots, or includes dropped or restored, `generate` records a rebaseline and leaves the counters alone. A feature-tag or protocol-tag change, a signature change, or a removal the new policy would still include is not attributed to the policy. `--rebaseline` remains the manual override. A legacy manifest with no `policy_hash` does not auto-rebaseline.

`requires` is a list of `{ name, path, arch, min_prot, max_prot? }`. `path` is a local file or directory. Relative paths resolve from the check root. A URL is rejected. `range` remains the bridge for a consumer that only has a SemVer solver.

`scan_policy.data_contract_roots` names SQL migrations, JSON Schema, protobuf, and OpenAPI files or directories. `generate` hashes those documents into `evidence.data_contract_inventory`. A later content change, addition, or removal fails `lint` and names the documents. `ARCH` moves only with `--arch-break`. `generate` without that flag leaves the recorded inventory and `ARCH` unchanged. `watch --remediate` does not pass `--arch-break` and does not write a new data-contract hash.

`generate --ai-schema` parses JSON Schema properties and required names, OpenAI-style `tools` or `functions`, and OpenAPI `paths` into `evidence.ai_schema_inventory`. History stores the added, removed, and changed entries. The file hash stays on `ai_contract.tool_schema_hash` and is not the bump reason once entries are recorded. `evidence.surface` is one list projected from public symbols, feature and protocol tags, data contracts, and those AI schema entries. `@mvs-feature` and `@mvs-protocol` stay names. `capabilities` is filled from the feature tags on generate. History classification is written when a generate records a diff. An empty classification is omitted.

## Golden fixtures

A fresh generate that adds features and also records AI schema entries ends at `0.1.0.0-cli`. Those first entries are additions, so `PROT` stays 0 and the floor stays 0. A fresh generate with additions and no AI schema also ends at `0.1.0.0-cli`. Adding one more public symbol after that projects `0.2.0.0-cli` and does not request `PROT`. Removing a recorded AI schema entry requests `PROT + 1` and names the entry that disappeared.

- `tests/fixtures/contracts/generate_cli.json` — classified reasons, including AI schema additions
- `tests/fixtures/contracts/generate_boundary_debug.json` — `0.1.0.0-cli`, `prot_increment` 0
- `tests/fixtures/contracts/generator_manifest_cli.json` — floor at 0, history classification, `policy_hash`, AI schema inventory, surface
- `tests/fixtures/contracts/lint_public_api_drift.json` and `lint_advisory_drift.json` — an addition is a feature increment

These stay put:

- `tests/fixtures/contracts/report_manifest_diff.json` — the v1 load migration still sets `fix = prot`, so a three-part `0.1.1-cli` still becomes `0.1.1.1-cli`
- `tests/fixtures/contracts/semver_all_targets.json` — uses a synthetic manifest (`2.3.1.4-cli`), not the dogfood file
- `tests/fixtures/contracts/migrate_plan.json` — an empty classification is omitted
- Dogfood `mvs.json` — schema v3, identity `2.6.6.2-cli` after the first real `generate`
