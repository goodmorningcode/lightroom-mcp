# Setup reference

This page covers file locations, settings, updates, uninstalling and fixes. To install, start with the [README](../README.md).

## Where things are

| | macOS | Windows |
| --- | --- | --- |
| Settings and state folder | `~/.config/lightroom-mcp/` | `%APPDATA%\LightroomMCP\` |
| Settings file | `config.json` in that folder | same |
| Log | `daemon.log` in that folder | same |
| Lightroom status file | `lightroom.json` in that folder, rewritten every 5 seconds while Lightroom runs. Safe to delete. | same |
| Default export folder | `exports` in that folder | same |
| Lightroom plugin | `~/Library/Application Support/Adobe/Lightroom/Modules/LightroomMCP.lrplugin` | `%APPDATA%\Adobe\Lightroom\Modules\LightroomMCP.lrplugin` |
| Program, when installed from the ZIP | `~/Library/Application Support/LightroomMCP/bin/lightroom-mcp` | `%LOCALAPPDATA%\LightroomMCP\bin\lightroom-mcp.exe` |

With `npx`, the program lives in npm's cache. Nothing is copied to the last row.

## Commands

Run a command like this:

```sh
npx -y @arc-photo/lightroom-mcp@latest <command>
```

If you installed from the ZIP, use the program's full path instead of the `npx` part.

| Command | What it does |
| --- | --- |
| `doctor` | Shows whether the background helper and Lightroom are connected, the version, and the allowed folders. Its output includes `lightroom` (`connected` or `not connected`) and `lightroom_seen_seconds_ago` (seconds since Lightroom was last seen, or null if never). |
| `restart` | Restarts the background helper. Needed after editing `config.json`. |
| `stop` | Stops the background helper. It starts again the next time your assistant connects. |
| `jobs` | Lists recent exports and their state. |
| `job <id>` | Shows one export. |
| `retry <id>` | Resumes a paused export. |
| `cancel <id>` | Cancels an export. Files already written are kept. |

## Settings

- **`allowed_roots`**: the folders that import and export may use. Absolute paths only. Run `restart` after changing it. Example: `["/Users/you/Pictures/Exports"]` on macOS, or `["C:\\Users\\you\\Pictures\\Exports"]` on Windows (backslashes doubled in JSON).
- **`poll_ms`**: how often the plugin checks for new requests while idle, in milliseconds. Allowed range 50 to 1000, default 50. After any request it checks every 5 ms for one second. The wait before a request fails with `LIGHTROOM_NOT_CONNECTED` is 5 seconds, or 10 times `poll_ms` if that is longer. Read when the plugin starts, so restart Lightroom after changing it.

The three editing options (recovery snapshots, conflict checks, final visual review) are not in this file. Set them in Lightroom under **File → Plug-in Manager → Lightroom MCP**. They take effect immediately.

## Updating

- **`npx … @latest`** (the commands in the README) updates by itself. The next time your assistant starts the server, it runs the newest version and replaces the older background helper. If an export is still running, the update waits until it finishes. `restart` forces it.
- After an update, the assistant may say: "Lightroom MCP was updated. Quit and reopen Lightroom Classic to finish the update." Do that once. Lightroom loads the new plugin.
- **Claude Desktop extension (`.mcpb`)**: download the newer `.mcpb` from the [releases page](https://github.com/goodmorningcode/lightroom-mcp/releases/latest) and open it.
- **ZIP install**: download the newer ZIP, double-click `Install.command` (macOS) or `Install.cmd` (Windows) again, then restart your client.

## Uninstalling

1. Remove the server from your client:

   ```sh
   claude mcp remove lightroom-mcp
   codex mcp remove lightroom-mcp
   ```

   For other clients, delete the `lightroom-mcp` entry from the MCP configuration. In Claude Desktop, remove the extension under **Settings → Extensions**.

2. Stop the helper:

   ```sh
   npx -y @arc-photo/lightroom-mcp@latest stop
   ```

3. In Lightroom, go to **File → Plug-in Manager**, select **Lightroom MCP**, and click **Remove**. Then delete the plugin folder (see the table above).

4. Delete the settings and state folder. If you used the ZIP, also delete the program folder (`~/Library/Application Support/LightroomMCP` or `%LOCALAPPDATA%\LightroomMCP`).

> **Warning:** the default `exports` folder is inside the settings folder. Move your exported photos out first.

Nothing else is installed. There is no system service, no login item, and no change to your Lightroom catalog beyond the edits you asked for.

## Fixing problems

| Symptom | What to do |
| --- | --- |
| The assistant cannot reach Lightroom. | Lightroom Classic must be open with a catalog loaded. The request fails with `LIGHTROOM_NOT_CONNECTED` and one of two messages: "Lightroom Classic is not connected. Open Lightroom Classic with a catalog. After installing or updating, quit and reopen it once so the plugin loads." or "Lightroom Classic is not answering. Make sure it is open, bring its window to the front and close any dialog, then try again." The request did not run, so you can repeat it once Lightroom is open. After installing or updating, quit and reopen Lightroom Classic once. Check that **File → Plug-in Manager** shows Lightroom MCP as enabled and running. Run `doctor`. |
| Lightroom MCP is not listed in Plug-in Manager. | Start a chat that uses the server once. That installs the plugin. Then quit and reopen Lightroom. Still missing: in Plug-in Manager, choose **Add** and select the plugin folder from the table above. |
| "Lightroom MCP was updated. Quit and reopen Lightroom Classic…" | Quit and reopen Lightroom once. |
| "Path is outside allowed_roots" | Add the folder to `allowed_roots` in `config.json`, then run `restart`. |
| The server does not start in the client. | Run `npx -y @arc-photo/lightroom-mcp@latest doctor` in a terminal and read the message. Check `daemon.log`. |
| macOS says the download cannot be opened (ZIP or `.mcpb`). | Downloads are not code-signed yet. Right-click the file and choose **Open**, or allow it under **System Settings → Privacy & Security**. |
| Windows SmartScreen warns about the download. | Click **More info**, then **Run anyway**. |
| Windows: the client cannot find `npx`. | Use command `cmd` with arguments `/c npx -y @arc-photo/lightroom-mcp@latest`. |
| An export stopped half-way. | Run `jobs` to find it, then `retry <id>`. |

## Privacy

Everything runs on your computer. There is no account, and Lightroom MCP uploads nothing. It opens no network port; the program and the plugin exchange files in a private folder that only your user account can read. Your AI assistant does receive what the tools return (photo previews, metadata, settings), under that assistant's own privacy terms.
