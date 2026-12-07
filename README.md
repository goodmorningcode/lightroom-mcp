# Lightroom MCP

Edit, organize and export your Adobe Lightroom Classic catalog by talking to an AI assistant (Claude, Codex, ChatGPT). Ask for "a warm film look on these" or "pick the best ten and rate them", and the assistant does it in Lightroom, on your real photos.

Runs on your computer. No account, no upload, no open network port.

## Quick start

1. Add Lightroom MCP to your assistant. Choose one option:

   - **Easiest (Claude Desktop):** [Download lightroom-mcp.mcpb](https://github.com/goodmorningcode/lightroom-mcp/releases/latest/download/lightroom-mcp.mcpb), open the file and choose **Install**.
   - **Claude Code, Codex and other assistants:** run this command in a terminal. It is the Claude Code command. Other apps are covered under [Install](#install).

     ```sh
     claude mcp add --scope user lightroom-mcp -- npx -y @arc-photo/lightroom-mcp@latest
     ```

2. Quit and reopen Lightroom Classic once. Lightroom Classic must be open with a catalog loaded before you start your first chat.
3. Select some photos in Lightroom. Start a new chat and ask: **"Show my selected Lightroom photos."**

That is all. Everything already in your Lightroom catalog works right away. There are no settings to edit and no folders to configure to get started. The assistant works with the photos you select or name in Lightroom.

## How it works

Here is a shoot from start to finish, first by hand and then with Lightroom MCP. The assistant takes over the repetitive part, and you keep the creative decisions.

| Step | By hand | With Lightroom MCP |
| --- | --- | --- |
| Choosing photos | You go through every frame and give stars or flags yourself. | You select the shoot and ask the assistant to rate it by your own rules. It looks at each photo, shows you a plan of the ratings, and applies it only after you have reviewed the plan. |
| Editing | You edit one photo, sync the settings to the others, then correct each photo again because light and exposure differ. | You describe the look in words or give a reference photo from one of your earlier edits. The assistant looks at each photo and adjusts it individually with the same sliders, curves and masks you would use. |
| Consistency across a series | You jump back and forth between photos and compare by eye. | You ask it to make the colors consistent. It can lay photos side by side in a contact sheet or a before/after comparison to check. |
| Corrections | You go back into each photo. | You say what you want changed in words, for example "a bit warmer" or "less contrast on the portraits". |
| Keywords, captions, collections, export | You type and click photo by photo. | It does this on request, for the photos you name. |

You stay the editor and have the final say. Everything the assistant does is a normal, non-destructive Lightroom edit that you can see in the History panel, change and undo. Lightroom stays open, and you can step in at any time.

## What it can do

### Things you can ask

A whole shoot, with your own rules:

1. "Rate these photos using my rating.md."
2. "Color grade everything with 3 stars or more, following my editing-digital.md."
3. "Use these reference photos (pasted or linked) to color grade the wedding. The photos are selected in Lightroom."
4. "Match the look of this photo from my earlier edit."

How to set this up is under [Recommended way to work](#recommended-way-to-work), and ready-to-copy example rule files are in [publishing-flow](https://github.com/goodmorningcode/publishing-flow).

Single requests:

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

### Features at a glance

| Work | Available tools |
| --- | --- |
| Find and inspect | Search, explicit selection, metadata, Develop settings, previews, contact sheets |
| Edit and reuse | Global tone/color controls, Color Grading, B&W mix, Calibration, lens corrections, master/RGB curves, Auto tone/white balance, built-in looks with adjustable strength, presets, scoped setting copies, snapshots (create, list, restore, delete), before/after comparisons |
| Local corrections | Supported masks, radial/linear geometry and adjustments, existing cleanup corrections; red-eye opens Lightroom's manual tool |
| Organize | Reviewed ratings/flags, color labels, keywords, IPTC/GPS, collections and empty collection-set removal |
| Deliver | Local imports, metadata export, durable export jobs and progress |

## Recommended way to work

The assistant works best when it knows your taste. You write your taste down once in a few short text files, and it follows them every time.

1. **Get the example files.** Download or copy the guides from [publishing-flow](https://github.com/goodmorningcode/publishing-flow) into a folder of your own. The files are:
   - `rating.md`: what each star means for you
   - `editing-digital.md` and `editing-film.md`: how you like your photos edited
   - `folder-structure.md`: how your project folders are organized
   - `lightroom-collections.md`: how your collections are organized
   - `tagging.md`: which keywords you use
   - `project-notes.md`: notes for each project
2. **Make them yours.** Change the rules to match how you work. Start with `rating.md` and one editing file; the rest can wait.
3. **Let your assistant read them.** In Claude Code or Codex, start the assistant in that folder. In Claude Desktop or ChatGPT, attach the files to the chat or add them to a project.
4. **Rate first.** Select the shoot in Lightroom and ask: "Rate these photos using my rating.md." The assistant shows a plan of the ratings. They are applied only after you have reviewed it.
5. **Then edit.** Ask: "Edit everything with 3 stars or more following my editing-digital.md." For a specific look, add a reference photo from one of your own earlier edits: "Match the look of this photo from my earlier edit." (attach the photo or link to it)
6. **Review and correct.** Look through the photos in Lightroom. Change anything by hand, or say it in words: "a bit warmer", "less contrast on the portraits".
7. **Finish.** Ask for keywords, captions, collections or an export when you need them.

The optional skills in the `skills/` folder of this repository (also linked under [More](#more)) do a similar job for editing and photo selection.

## Comparison with similar plugins

Lightroom MCP started as a fork of [Automaat/lightroom-mcp](https://github.com/Automaat/lightroom-mcp), and it keeps that project's design: a Lightroom plugin with a local server. Thank you to Automaat for the work this builds on. The facts below were checked on 7 December 2026 against the commits listed at the end of this section. The comparison is based on reading the other projects' code and documentation. The servers were not run side by side.

### What Lightroom MCP does better

- **Less text for the assistant to read.** The tool list is the list of tools the assistant has to read at the start of a chat. Lightroom MCP has 62 tools in a list of about 42 KB. Automaat's full list has 72 tools, with editing tools turned on, and is about 103 KB by its own test. Automaat's default list, without editing tools, is smaller than ours. When the assistant reads Develop settings, Lightroom MCP sends back the values that differ from the default: about 1 KB for eight photos. Automaat, noopz, varunkumar and aslanoov send back every value in their key lists.
- **125 typed Develop settings, with ranges checked.** The settings include Color Grading, B&W mix and Calibration. Automaat's global settings do not include Color Grading, B&W mix or Calibration, and its global ranges are not checked.
- **Different edits for up to 1000 photos in one call.** Automaat's develop settings batch takes up to 100 photos per call. varunkumar applies one set of values to all the selected photos.
- **No open network port.** Lightroom MCP and its plugin exchange files in a private folder. Automaat opens two localhost TCP ports, ToneRelay an HTTP port on 127.0.0.1:17777, and noopz and aslanoov localhost TCP ports. varunkumar also uses files and has no port, so this is not unique to Lightroom MCP.
- **Ratings and flags from a reviewed plan.** Ratings and flags are applied from a dry-run plan that is reviewed first. Automaat's rating tool writes directly. ToneRelay also uses a token from an earlier read before it marks photos.
- **Contact sheets and before/after comparisons built in.** The assistant can put a sequence on one contact sheet and compare a photo before and after. Automaat returns up to 20 previews per call but has no contact-sheet or comparison tool. aslanoov builds a contact sheet with helper scripts. noopz saves previews to disk and returns a path, not an image.

### Speed

On one Mac, with Lightroom in front, a 512-pixel preview arrived in 20 to 40 ms and one write took 23 to 40 ms. These are our own measurements. No speed test against the other servers has been done, so this section makes no claim that Lightroom MCP is faster.

### Image results

No claim is made here that Lightroom MCP gives better image quality, because no side-by-side test with the other servers has been done. What the assistant has to work with is this: it can look at previews, compare a photo before and after, use the guidance in its server instructions and two skills, and set Color Grading, B&W mix and Calibration.

### Where the others are ahead

- **Automaat/lightroom-mcp** has Lens Blur, AI Denoise, more mask types (People, Landscape, brush and range), a read-only mode, smart collections, duplicate and burst detection, and a much larger test suite and user base.
- **ReefRuan/tonerelay-lightroom-mcp** matches color to a reference image, reads back the color-grading result, has image measurement tools, and has Scene Batch for 100+ photos, with virtual copies by default.
- **aslanoov/lightroom-ai-bridge** has crop and straighten with measured geometry, a command-line interface, and Point Color.
- **varunkumar/lightroom-mcp** has crop, Lens Blur and Enhance tools.

| Project | Install | Runs on | Connection to Lightroom | License |
| --- | --- | --- | --- | --- |
| [Lightroom MCP](https://github.com/goodmorningcode/lightroom-mcp) | `.mcpb` file or one `npx` command | macOS, Windows; Node 18 for `npx` | Private folder of files; no port | MIT |
| [Automaat/lightroom-mcp](https://github.com/Automaat/lightroom-mcp) | `.mcpb`, `npx`, or standalone binary | macOS, Windows; Node 20 for `npx` | Localhost TCP, two ports, token | MIT |
| [ReefRuan/tonerelay-lightroom-mcp](https://github.com/ReefRuan/tonerelay-lightroom-mcp) | Prompt pasted into an agent | macOS; Windows partly; Python | Localhost HTTP, port 17777 | AGPL-3.0 |
| [noopz/lightroom_mcp](https://github.com/noopz/lightroom_mcp) | Plugin by hand, pip, JSON config | macOS, Windows; Python 3.8+ | Localhost TCP socket | Apache-2.0 |
| [varunkumar/lightroom-mcp](https://github.com/varunkumar/lightroom-mcp) | Plugin by hand, venv and pip, JSON config | macOS, Windows; Python 3.9+ | Files in /tmp; no port | None declared |
| [aslanoov/lightroom-ai-bridge](https://github.com/aslanoov/lightroom-ai-bridge) | Clone, plugin by hand, uv, JSON config | macOS only; Python 3.10+ via uv | Localhost TCP, two ports, via a daemon | MIT |

Checked at: Lightroom MCP 1.0.1, Automaat/lightroom-mcp 01b22d3b (2026-12-02), ReefRuan/tonerelay-lightroom-mcp 9713a989 (2026-12-03), noopz/lightroom_mcp 32ca9ca4 (2025-11-22), varunkumar/lightroom-mcp 04f872fd (2026-04-29), aslanoov/lightroom-ai-bridge c15bf75c (2026-11-19).

## Install

### Requirements

- Adobe Lightroom Classic 14 or newer. The cloud-based Lightroom app is not supported.
- macOS (Apple Silicon or Intel) or Windows 10/11 (64-bit).
- Linux is not supported. Lightroom Classic does not run on Linux.
- Node.js 18 or newer, for the `npx` commands.

### Claude Desktop

**Easiest:** [Download lightroom-mcp.mcpb](https://github.com/goodmorningcode/lightroom-mcp/releases/latest/download/lightroom-mcp.mcpb), open it, and choose **Install**.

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

1. Download the ZIP for your system and unzip it:
   - macOS: [lightroom-mcp-macos.zip](https://github.com/goodmorningcode/lightroom-mcp/releases/latest/download/lightroom-mcp-macos.zip)
   - Windows: [lightroom-mcp-windows-x64.zip](https://github.com/goodmorningcode/lightroom-mcp/releases/latest/download/lightroom-mcp-windows-x64.zip)
2. Double-click `Install.command` (macOS) or `Install.cmd` (Windows).
3. It prints the path of the installed program. Use that path as the MCP command, with the single argument `stdio`.

The download is not code-signed yet, so macOS may block `Install.command`, and Windows SmartScreen may warn about `Install.cmd`. On macOS, right-click the file and choose **Open**, or allow it under **System Settings → Privacy & Security**. On Windows, click **More info**, then **Run anyway**. See [docs/SETUP.md](docs/SETUP.md).

### After installing

If the plugin is not active, enable **Lightroom MCP** in **File → Plug-in Manager**. Keep Lightroom Classic open while you work.

**Tip:** Lightroom answers fastest while its window is visible. When it is hidden or minimized, macOS slows it down and each request takes noticeably longer.

## Advanced (all optional)

You can skip everything in this section. The defaults work.

### Editing preferences

In Lightroom, open **File → Plug-in Manager → Lightroom MCP**. In the plugin's screen this part is titled "Advanced (optional)." All three options are off by default, and the defaults are fine.

- **Create recovery snapshots before edits**: a Lightroom snapshot before each change. Go back any time from Lightroom's Snapshots panel, or ask the assistant to list and restore a snapshot.
- **Automatically check for conflicting edits**: notices if you changed a photo by hand while the assistant was working on it.
- **Final visual review**: the assistant looks at the finished result before handing back. Slower, more thorough.

### Importing from your hard drive, exporting to your own folders

This lets the assistant import new photos from a folder on your hard drive into Lightroom, or save exported files into a folder of your choice.

Photos already in the Lightroom catalog need nothing. This applies only to files on disk: exports saved to a folder, and new photos imported from a folder. Out of the box, one `exports` folder next to the settings file is allowed. If the assistant is asked to use a folder that is not on the list, it refuses and tells you to add that folder to `config.json`. It cannot add folders itself. This is deliberate: only the person at the computer decides which folders on disk the assistant may read and write. The settings file is created the first time the assistant connects, so it does not exist before that.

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

### Check the connection

If the assistant cannot reach Lightroom, run:

```sh
npx -y @arc-photo/lightroom-mcp@latest doctor
```

## Technical notes & security

For the curious, this is what happens under the hood.

```
AI assistant  <-- MCP -->  lightroom-mcp  <-- private folder -->  plugin inside Lightroom Classic
```

- **`lightroom-mcp`** is one small native program. Your assistant starts it and talks to it over MCP.
- **The plugin** runs inside Lightroom Classic and carries out each request through Lightroom's own plugin SDK. Every edit is a normal, non-destructive Lightroom edit that you can see, change and undo in the history.
- The two exchange small files in a private folder that only your user account can read. Nothing listens on the network.
- A background helper keeps long jobs such as exports running and records every result. An interrupted request can be checked instead of blindly repeated.

### Security and privacy

- It runs on your own computer. There is no account and nothing to sign up for.
- No network port is opened. The two parts exchange small files in a private folder that only your user account can read.
- Lightroom MCP itself uploads nothing. The previews the assistant looks at go to your AI assistant, the same way as an image you attach in a chat.
- Edits are non-destructive. The assistant cannot delete photos from your catalog or your disk.
- Ratings and flags are changed only after you have reviewed the plan.
- Exports and imports work only in [folders you have allowed](#importing-from-your-hard-drive-exporting-to-your-own-folders). The assistant cannot add folders to that list itself.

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
