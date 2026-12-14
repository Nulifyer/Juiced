# Juiced implementation contracts

This directory holds the Juiced service source and its product contracts.

Use the [project README](../README.md) for the product introduction,
[user guides](../docs/README.md) for everyday operation, and
[CONTRIBUTING.md](../CONTRIBUTING.md) for builds and verification.

## Source

[rewrite/](rewrite/README.md) holds the Rust service, the console and the release
container. Its [plan](rewrite/PLAN.md) and [verification record](rewrite/VERIFICATION.md)
track feature coverage and open release gates.

## Contracts

- [Runtime profiles and published variants](RUNTIME-PROFILES.md)
- [Capability discovery and identity](CAPABILITIES.md)
- [Resource admission](RESOURCE-ADMISSION.md)
- [Resource accounting](RESOURCE-ACCOUNTING.md)
- [Operator console design](UI-DESIGN.md)

These contracts describe implementation behavior and limits. Source-level checks,
release-image acceptance, and hardware qualification are distinct evidence.
Portable release gates live in `../.github/workflows/juiced-release.yml`.

## Staged product work

The [platform plan](PLATFORM-PLAN.md), [feature disposition](PLATFORM-FEATURES.json),
and [approval record](PLATFORM-APPROVAL.json) own the staged direction.
The [Barista operator assistant](BARISTA.md) contract covers the optional console
assistant. Plan approval does not establish implementation or hardware qualification.

## Documentation ownership

Keep user how-to instructions under `docs/` and contracts here.
Keep build and contributor procedures in the contributor guide.
[Credits](../docs/credits.md) owns provenance links. Git retains retired upstream
material; keep the working tree focused on current Juiced behavior and tooling.
