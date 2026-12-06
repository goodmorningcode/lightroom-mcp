# Lightroom MCP

Edit, organize and export your Adobe Lightroom Classic catalog by talking to an AI assistant (Claude, Codex, ChatGPT). Ask for "a warm film look on these" or "pick the best ten and rate them", and the assistant does it in Lightroom, on your real photos.

Runs on your computer. No account, no upload, no open network port.

## Quick start

1. Add the server to your assistant with one command. For Claude Code, run `claude mcp add --scope user lightroom-mcp -- npx -y @arc-photo/lightroom-mcp@latest`. Other apps are listed under [Install](#install).
2. Quit and reopen Lightroom Classic once. Lightroom Classic must be open with a catalog loaded before you start your first chat.
3. Ask: **"Show my selected Lightroom photos."**

## Requirements

- Adobe Lightroom Classic 14 or newer. The cloud-based Lightroom app is not supported.
- macOS (Apple Silicon or Intel) or Windows 10/11 (64-bit).
- Linux is not supported. Lightroom Classic does not run on Linux.
- Node.js 18 or newer, for the `npx` commands.

## Install

### Claude Desktop

Easiest: download the `.mcpb` file from the [latest release](https://github.com/goodmorningcode/lightroom-mcp/releases/latest), open it, and choose **Install**.

Or go to **Settings → Developer → Edit Config**, add the JSON from [Other MCP clients](#other-mcp-clients), and restart Claude Desktop.

### Claude Code

```sh
claude mcp add --scope user lightroom-mcp -- npx -y @arc-photo/lightroom-mcp@latest
```

On Windows (not WSL), if `npx` is not found, use this instead:

```sh
claude mcp add --scope user lightroom-mcp -- cmd /c npx -y @arc-photo/lightroom-mcp@latest
```

### Codex

```sh
codex mcp add lightroom-mcp -- npx -y @arc-photo/lightroom-mcp@latest
```

Or add this to `~/.codex/config.toml`:

```toml
[mcp_servers.lightroom-mcp]
command = "npx"
args = ["-y", "@arc-photo/lightroom-mcp@latest"]
```

### ChatGPT

The ChatGPT desktop app reads the same `~/.codex/config.toml` as Codex, so the Codex setup above also works there.

Regular ChatGPT chats (web, and connectors added in Developer mode) accept only remote MCP servers over HTTPS. A local server like this one cannot be added there.

### Other MCP clients

For Cursor, VS Code and others, add this to the client's MCP configuration:

```json
{
  "mcpServers": {
    "lightroom-mcp": {
      "command": "npx",
      "args": ["-y", "@arc-photo/lightroom-mcp@latest"]
    }
  }
}
```

On Windows, if the client cannot find `npx`, use `"command": "cmd"` with `"args": ["/c", "npx", "-y", "@arc-photo/lightroom-mcp@latest"]`.

### Without Node.js

1. Download the ZIP for your system from the [releases page](https://github.com/goodmorningcode/lightroom-mcp/releases/latest) and unzip it.
2. Double-click `Install.command` (macOS) or `Install.cmd` (Windows).
3. It prints the path of the installed program. Use that path as the MCP command, with the single argument `stdio`.

The download is not code-signed yet, so macOS may block `Install.command`, and Windows SmartScreen may warn about `Install.cmd`. On macOS, right-click the file and choose **Open**, or allow it under **System Settings → Privacy & Security**. On Windows, click **More info**, then **Run anyway**. See [docs/SETUP.md](docs/SETUP.md).

## After installing

1. Quit and reopen Lightroom Classic once after the first connection. Lightroom Classic must also be open with a catalog loaded when you start the first chat.
2. If the plugin is not active, enable **Lightroom MCP** in **File → Plug-in Manager**. Keep Lightroom Classic open while you work.
3. Start a new chat and ask: **"Show my selected Lightroom photos."**

**Tip:** Lightroom answers fastest while its window is visible. When it is hidden or minimized, macOS slows it down and each request takes noticeably longer.

## Setup

Everything works after install. These three things are worth knowing on day one.

**1. Allow your photo folders.** Import and export only touch folders you list. Out of the box that is a single `exports` folder next to the settings file, so add your own. The settings file is created the first time the assistant connects, so it does not exist before that.

| | Settings file |
| --- | --- |
| macOS | `~/.config/lightroom-mcp/config.json` |
| Windows | `%APPDATA%\LightroomMCP\config.json` |

```json
{
  "allowed_roots": [
    "/Users/you/Pictures/Exports",
    "/Volumes/Photos/Incoming"
  ]
}
```

On Windows write paths as `"C:\\Users\\you\\Pictures\\Exports"`. Then apply the change:

```sh
npx -y @arc-photo/lightroom-mcp@latest restart
```

**2. Choose how careful edits should be.** In Lightroom, open **File → Plug-in Manager → Lightroom MCP**. Three options, all off by default:

- **Create recovery snapshots before edits**: a Lightroom snapshot before each change. Go back any time from Lightroom's Snapshots panel, or ask the assistant to list and restore a snapshot.
- **Automatically check for conflicting edits**: notices if you changed a photo by hand while the assistant was working on it.
- **Final visual review**: the assistant looks at the finished result before handing back. Slower, more thorough.

**3. Check the connection** if the assistant cannot reach Lightroom:

```sh
npx -y @arc-photo/lightroom-mcp@latest doctor
```

## How it works

```
AI assistant  <-- MCP -->  lightroom-mcp  <-- private folder -->  plugin inside Lightroom Classic
```

- **`lightroom-mcp`** is one small native program. Your assistant starts it and talks to it over MCP.
- **The plugin** runs inside Lightroom Classic and carries out each request through Lightroom's own plugin SDK, so every edit is a normal, non-destructive Lightroom edit that you can see, change and undo in the history.
- The two exchange small files in a private folder that only your user account can read. Nothing listens on the network.
- A background helper keeps long jobs such as exports running and records every result, so an interrupted request can be checked instead of blindly repeated.

## What is different

The other open Lightroom Classic MCP servers we looked at (December 2026) pair the Lightroom plugin with a Python or Node server and connect the two through a localhost port, and most are set up by cloning, building and running an install script.

| | Lightroom MCP | Typical alternative |
| --- | --- | --- |
| Setup | One command. It installs its own plugin and starts itself. | Clone, build, run an install script. |
| Runtime | One native program. Python and Node are not needed to run it. | A Python or Node server. |
| Connection to Lightroom | Private folder. No port. | A localhost TCP or HTTP port. |

**Light on the assistant's context.** On one Mac with Lightroom Classic 16 (December 2026), the full list of 62 tools is about 42 KB. Reading the Develop settings of eight photos returns about 1 KB, because only settings that differ from the default are sent. A write result is about 140 bytes. With Lightroom in front, a 512-pixel preview arrives in about 20 to 40 ms. These are measurements, not guarantees.

What you get on top of that:

- **62 tools**, not only sliders: curves, presets, masks, cleanup spots, snapshots, ratings, flags, keywords, GPS and IPTC, collections, import and export.
- **Real batches.** Different edits for up to 1000 photos in one call, with a result reported for every photo.
- **The assistant can see your photos.** It reads the previews Lightroom already has, puts a whole sequence on one contact sheet, and compares before and after. No export is needed to look at a picture.
- **Careful by default.** Files are read and written only inside folders you allow. Ratings and flags are applied from a plan that is reviewed first. Exports are tracked jobs that survive a closed chat.
- **Editing guidance built in.** Exposure and white balance before color, keep what already works, match a sequence. Open requests such as "make these consistent" get a considered edit.
- **macOS and Windows.**

## What you can ask

- "Edit these naturally and keep the evening atmosphere."
- "Give these a warm film look with restrained grain."
- "Keep this color grade and soften the texture slightly."
- "Make this a reusable preset and apply it to similar selected photos."
- "Brighten the subject with a radial mask."
- "Export my selected photos as JPEGs to this folder."
- "Make these graphic black and white."
- "Apply the muted film look at 60%."

The ten built-in looks are clean soft, muted film, warm bright, cool cinematic, soft pastel, flat light contrast, matte fade, moody dark, graphic black and white, and grainy black and white.

Capabilities depend on Lightroom's plugin SDK. Color Grading wheels, B&W mix and Calibration are available as typed Develop settings; Point Color is not available.

## Tools at a glance

| Work | Available tools |
| --- | --- |
| Find and inspect | Search, explicit selection, metadata, Develop settings, previews, contact sheets |
| Edit and reuse | Global tone/color controls, Color Grading, B&W mix, Calibration, lens corrections, master/RGB curves, Auto tone/white balance, built-in looks with adjustable strength, presets, scoped setting copies, snapshots (create, list, restore, delete), before/after comparisons |
| Local corrections | Supported masks, radial/linear geometry and adjustments, existing cleanup corrections; red-eye opens Lightroom's manual tool |
| Organize | Reviewed ratings/flags, color labels, keywords, IPTC/GPS, collections and empty collection-set removal |
| Deliver | Local imports, metadata export, durable export jobs and progress |

## Troubleshooting

- Lightroom Classic must be open.
- Restart Lightroom after the first install.
- Check that **File → Plug-in Manager** shows Lightroom MCP as enabled.
- Restart your MCP client, or start a new chat, after adding the server.

For more, see [docs/SETUP.md](docs/SETUP.md).

## More

- [docs/SETUP.md](docs/SETUP.md): file locations, upgrade, uninstall, fixes
- [docs/TOOLS.md](docs/TOOLS.md): all tools
- [CONTRIBUTING.md](CONTRIBUTING.md): build from source, tests
- [skills/](skills/): optional editing and photo-selection skills

## License

MIT. See [LICENSE](LICENSE).

Lightroom and Lightroom Classic are trademarks of Adobe. This project is not affiliated with or endorsed by Adobe.
