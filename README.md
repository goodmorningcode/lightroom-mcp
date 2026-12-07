# Lightroom MCP

Edit, organize and export your Adobe Lightroom Classic catalog by talking to an AI assistant (Claude, Codex, ChatGPT). Ask for "a warm film look on these" or "pick the best ten and rate them", and the assistant does it in Lightroom, on your real photos.

Runs on your computer. No account, no upload, no open network port.

## Quick start

Full instructions for every setup are under [Install](#install).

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
- "Soften the background of this portrait with Lens Blur."
- "Denoise this high-ISO photo."
- "Darken the background a little with a background mask."

The ten built-in looks are clean soft, muted film, warm bright, cool cinematic, soft pastel, flat light contrast, matte fade, moody dark, graphic black and white, and grainy black and white.

Capabilities depend on Lightroom's plugin SDK. Color Grading wheels, B&W mix and Calibration are available as typed Develop settings; Point Color is not available. Brush, object, landscape, people and range masks are not available. Lens Blur needs Lightroom Classic 13.3 or newer, and AI Denoise needs Lightroom Classic 15 or newer.

### Features at a glance

| Work | Available tools |
| --- | --- |
| Find and inspect | Search, explicit selection, metadata, Develop settings, previews, contact sheets |
| Edit and reuse | Global tone/color controls, Color Grading, B&W mix, Calibration, lens corrections, master/RGB curves, Auto tone/white balance, built-in looks with adjustable strength, presets, scoped setting copies, snapshots (create, list, restore, delete), before/after comparisons, reference matching, Lens Blur, AI Denoise |
| Local corrections | Subject, sky, background, radial and linear masks with their geometry and adjustments, existing cleanup corrections; red-eye opens Lightroom's manual tool |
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
5. **Then edit.** Ask: "Edit everything with 3 stars or more following my editing-digital.md." For a specific look, add a reference photo from one of your own earlier edits: "Match the look of this photo from my earlier edit." (attach the photo or link to it) The assistant can measure the reference and bring the selected photos toward it.
6. **Review and correct.** Look through the photos in Lightroom. Change anything by hand, or say it in words: "a bit warmer", "less contrast on the portraits".
7. **Finish.** Ask for keywords, captions, collections or an export when you need them.

The optional skills in the `skills/` folder of this repository (also linked under [More](#more)) do a similar job for editing and photo selection.

## Comparison with similar plugins

Lightroom MCP lets your AI assistant work inside your own Lightroom Classic catalog, on the photos you select or name. You describe the look you want, and the assistant adjusts each photo with the same sliders, curves and masks you would use. Every change is a normal, non-destructive Lightroom edit that you can see, change and undo.

### Why photographers pick Lightroom MCP

- **Faster from question to result.** In our own test, an earlier version did the same tasks about twice as fast as Automaat, and the current version is faster again. You wait less between asking and seeing the change, and that saved time adds up over a whole shoot.
- **Longer sessions before the assistant runs out of room.** Answers are compact. The Develop settings of eight photos come back in about 1 KB, where Automaat, noopz, varunkumar and aslanoov send back every value in their key lists. Less text per answer leaves more room for your photos and your instructions.
- **A full toolbox, switched on from the start.** All 65 tools fit in about 45 KB. Automaat's full list is about 103 KB by its own test, and its smaller default list leaves the Develop and mask tools off until you turn them on with a setting. Version 1.1.0 adds Lens Blur and AI Denoise, and version 1.2.0 adds reference matching, alongside subject, sky, background, radial and linear masks.
- **Real color work, with each setting range-checked.** You get 125 typed Develop settings, each checked against its valid range, including Color Grading, B&W mix and Calibration. Automaat's global settings do not cover Color Grading, B&W mix or Calibration, and its global ranges are not checked.
- **Whole shoots in one call.** Edit up to 1000 photos in one call, with different values for each photo. Automaat's develop settings batch takes up to 100 photos per call.
- **Match your own look, or start from a built-in one.** Give the assistant one to five reference photos, such as your earlier edits, and it brings up to 20 photos toward their look. It compares like with like: only the tones and color groups that both photos share count, so a sky that fills more of one frame is not read as a different look. It nudges exposure, contrast, temperature, tint and vibrance or saturation within fixed limits, and it keeps only the steps that help. Everything is measured on your computer. In our own test, two photos matched in about 2 seconds, with the same result on every run. When a photo has too little in common with the reference, it leaves that photo alone. That is new in 1.2.0. You can also pick one of ten built-in looks, each with adjustable strength, as a starting point.
- **You stay in control.** Ratings and flags are applied only after you have reviewed the plan. Contact sheets and before-and-after comparisons show what changed.
- **Private by design.** There is no account and no open network port. Lightroom MCP and its plugin exchange small files in a private folder that only your user account can read. Automaat opens two localhost ports, and ToneRelay runs a local web server on port 17777. varunkumar also uses files and has no port.
- **A simple start.** Use one download for Claude Desktop, or one command for Claude Code.

### Honest notes

- **The speed test has limits.** It is our own test on one Mac, and we compared it only with Automaat. We did not time the other projects. Your results depend on your computer, your catalog and whether the Lightroom window is visible.
- **Image quality depends on your assistant and your instructions.** No tool, this one included, can guarantee the result of an edit.
- **Another project may suit you better in some cases.** Automaat has a read-only mode, an undo-last-step tool, a larger user base and a longer test history. ToneRelay batches very large shoots by scene, on virtual copies. aslanoov has crop and straighten and Point Color, and varunkumar has crop and Enhance tools. Lightroom MCP's feature list does not include these.

Setup and connection for the six projects:

| Project | Install | Runs on | Connection to Lightroom | License |
| --- | --- | --- | --- | --- |
| [Lightroom MCP](https://github.com/goodmorningcode/lightroom-mcp) | `.mcpb` file or one `npx` command | macOS, Windows; Node 18 for `npx` | Private folder of files; no port | MIT |
| [Automaat/lightroom-mcp](https://github.com/Automaat/lightroom-mcp) | `.mcpb`, `npx`, or standalone binary | macOS, Windows; Node 20 for `npx` | Localhost TCP, two ports, token | MIT |
| [ReefRuan/tonerelay-lightroom-mcp](https://github.com/ReefRuan/tonerelay-lightroom-mcp) | Prompt pasted into an agent | macOS; Windows partly; Python | Localhost HTTP, port 17777 | AGPL-3.0 |
| [noopz/lightroom_mcp](https://github.com/noopz/lightroom_mcp) | Plugin by hand, pip, JSON config | macOS, Windows; Python 3.8+ | Localhost TCP socket | Apache-2.0 |
| [varunkumar/lightroom-mcp](https://github.com/varunkumar/lightroom-mcp) | Plugin by hand, venv and pip, JSON config | macOS, Windows; Python 3.9+ | Files in /tmp; no port | None declared |
| [aslanoov/lightroom-ai-bridge](https://github.com/aslanoov/lightroom-ai-bridge) | Clone, plugin by hand, uv, JSON config | macOS only; Python 3.10+ via uv | Localhost TCP, two ports, via a daemon | MIT |

Lightroom MCP was inspired by [Automaat/lightroom-mcp](https://github.com/Automaat/lightroom-mcp). Thank you to Automaat for the idea of pairing a Lightroom plugin with a local server.

Compared versions: Lightroom MCP 1.2.0, Automaat/lightroom-mcp 01b22d3b, ReefRuan/tonerelay-lightroom-mcp 9713a989, noopz/lightroom_mcp 32ca9ca4, varunkumar/lightroom-mcp 04f872fd, aslanoov/lightroom-ai-bridge c15bf75c.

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
