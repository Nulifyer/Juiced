# Testing

## Evidence standard
Unit and fixture tests prove service behavior, not engine or model quality. A real engine run proves only that engine build, model file and device. A speed or quality claim names all three. A release needs green CI on its tag; a deployment also needs a live check on the host.

## Fast checks
From `juiced/rewrite/`:
```text
bun scripts/quick-check.ts
```
Build the binaries before running `juiced-rust-tests` alone; those tests run the prebuilt service.

## Full checks
```text
bun scripts/quick-check.ts --full
python3 docs/tools/check_docs.py
```
After editing a file listed in `juiced/rewrite/MAIN-SNAPSHOT.json`, such as `docs/guide/maintenance.md`, update its hash there; `bun test scripts/` fails until it matches.

`--real`, `--speech`, `--power` and `--resources` add the opt-in lanes in [the rewrite README](../juiced/rewrite/README.md#quick-verification-and-profiling). [CONTRIBUTING.md](../CONTRIBUTING.md) owns the setup.

## Environment
- AMD host: `mage`, the production host, Radeon 890M (gfx1150) with a 72 GiB GTT cap. Benchmarks there compete with live models.
- NVIDIA host: `kdesk`, the user's desktop, RTX 5080 16 GB and 31 GB RAM. Run at low priority.
- Playwright's `click` sends mouse events even in the phone project; use `tap` to test touch.
- Browser tests need a short `TMPDIR`, such as `~/.cache/jx`, or Chromium's socket path is too long.
- On a busy host, `llama_routes` needs 6 GB free in `TMPDIR`, and `checksums` fails when `/proc/net/tcp` is several MB long, because each load reads that table. Run it under `unshare -Urn` with loopback up.

## Known gaps
- Fixture tests do not qualify unseen models or hardware.
- No automated check compares quants or transcription quality.
