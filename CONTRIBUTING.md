# Contributing

This guide covers building Lightroom MCP from source, running its checks and cutting a release.

## Layout

- `src/`: the native program `lightroom-mcp` (Rust), the MCP server.
- `plugin/LightroomMCP.lrplugin/`: the Lightroom Classic plugin (Lua). Its `tools.json` and `develop.json` are generated; never edit them by hand.
- `scripts/`: checks, smoke tests, contract generator, packaging.
- `skills/`: optional guidance for assistants.
- `packaging/`: the npm launcher and the double-click installers.

## Build and test

You need Rust 1.88 or newer with a C/C++ toolchain, and Python 3.11 or newer. The plugin tests also need Lua 5.1 with LuaFileSystem. Linux can build and test but cannot run Lightroom.

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
python3 scripts/smoke_native.py --binary target/release/lightroom-mcp
python3 scripts/smoke_install.py --binary target/release/lightroom-mcp
```

The program is `target/release/lightroom-mcp` (`lightroom-mcp.exe` on Windows). Smoke tests run the real program in a temporary home folder and never touch your Lightroom or settings. `smoke_install.py` runs on macOS and Windows only.

Contract and plugin checks:

```sh
python3 -m venv .venv
.venv/bin/python -m pip install -r tests/requirements.txt
.venv/bin/python scripts/check.py --lua lua5.1
```

`--lua` names a Lua executable with LuaFileSystem. On Windows the venv Python is `.venv\Scripts\python`.

## Try it in a client

Point an MCP client at your build with the single argument `stdio`:

```sh
claude mcp add lightroom-mcp-dev -- /full/path/to/target/release/lightroom-mcp stdio
```

This installs the plugin from your build into Lightroom, replacing any plugin from a released version.

## Benchmark previews

Select a few photos in Lightroom's Library grid, then run `lightroom-mcp bench-previews` (options: `--limit 8`, `--edges 256,512,1024,2048`, `--json`).
It times `requestJpegThumbnail` on its own (no cache race, one request at a time, up to 15 s each) and then the preview-cache read for the same photos and edges.
It changes nothing in the catalog and is not an MCP tool. `sdk_ms` is the time to the first callback, `calls` counts callbacks within about a second of it, `sdk_over_2x` counts images whose long edge exceeds twice the request.
`--after-edit` instead changes the active photo's Exposure2012 by 0.01 twice and restores it each time (four history steps, net zero) to time how long fresh pixels take after a Develop write, without (10 s) and with (30 s) one 512 px request.

## Changing tools

Edit tool definitions in `scripts/generate_contracts.py`, then run:

```sh
python3 scripts/generate_contracts.py
```

This rewrites `tools.json` and `develop.json`. Lua handlers are in the plugin folder and routed in `Dispatch.lua`. Commit the regenerated files with the change.

After changing Rust dependencies or `Cargo.lock`, run `python3 scripts/third_party_notices.py` to regenerate `THIRD_PARTY_NOTICES.md` (CI checks it with `--check`).

## Ground rules

- Tests never use a real Lightroom catalog or real photos.
- No network listeners and no runtime downloads. Everything stays local.
- File access goes through `allowed_roots` only.
- Keep macOS and Windows behaviour the same.

## Releasing

Maintainers only.

1. Set the version in `Cargo.toml`, then run `cargo build` to update `Cargo.lock`. Also set it in `package.json` and the plugin's `Info.lua`. Add a `CHANGELOG.md` entry.
2. Tag and push. The tag must equal `v` plus the Cargo version:

```sh
git tag v1.0.0 && git push origin v1.0.0
```

The Release workflow builds macOS and Windows, packages them with `scripts/package.py`, and creates a GitHub release with two ZIP files and the `.mcpb` bundle (each also under a name without the version, which the README links to), the npm tarball and `SHA256SUMS`.

3. Publish npm by hand from the release's tarball:

```sh
npm publish ./arc-photo-lightroom-mcp-<version>.tgz --access public
```

Never publish from the repository checkout. The root `package.json` is intentionally `private`. Downloads are currently not code-signed.

## Reporting bugs and security issues

Send bugs and ideas to https://github.com/goodmorningcode/lightroom-mcp/issues. Include your operating system, Lightroom Classic version and the output of `lightroom-mcp doctor`.

Report security problems privately with the "Report a vulnerability" button (GitHub Security Advisories), not in a public issue.

Contributions are accepted under the MIT license (see `LICENSE`).
