# Changelog

## 1.0.0

First public release.

- [54 tools](docs/TOOLS.md) for an AI assistant to work in Lightroom Classic: find and inspect photos, edit Develop settings and curves, presets, masks and cleanup spots, ratings, labels, keywords, metadata, collections, import and export.
- Runs on macOS (Apple Silicon and Intel) and Windows (64-bit) with Lightroom Classic 14 or newer.
- One-command setup: `npx -y @arc-photo/lightroom-mcp@latest` installs the Lightroom plugin and starts itself; also available as a Claude Desktop extension (`.mcpb`) and as a ZIP with a double-click installer.
- Updates itself: a newer version replaces an older idle background helper automatically.
- Batch edits for up to 1000 photos per call, contact sheets and before/after comparisons from Lightroom's existing previews.
- Exports run as tracked jobs that can be listed, retried and cancelled.
- Local only: no account, no upload, no network port; file access limited to folders you allow.
- `stop`, `restart` and `doctor` commands for the background helper.
