# How to run and use the MCP server

The catalog must be encrypted. A plain SQLite catalog is refused by `--mcp`: open it in the GUI once,
set a password, and it is re-saved encrypted.

## 1. stdio, no window (Claude Code / Claude Desktop)

Claude starts `fvc.exe` itself, nothing to launch by hand. Register it once:

```
claude mcp add fvc --env FVC_PASSWORD=<password> -- C:\Work\Projects\Apps\FastVieoCataloger\target\release\fvc.exe --mcp C:\path\MyVideos.fvc
```

Changes are saved to the catalog automatically. While Claude holds the catalog, the GUI cannot open it
(lock file `<catalog>.fvc.lock`).

Claude Desktop (`claude_desktop_config.json`):

```json
{"mcpServers": {"fvc": {"command": "C:\\...\\fvc.exe", "args": ["--mcp", "C:\\path\\MyVideos.fvc"], "env": {"FVC_PASSWORD": "<password>"}}}}
```

## 2. HTTP, with the GUI running

Use it to watch changes live in the window; the window-only tools `select_video`, `play_video` and
`stop_player` work only here.

```
fvc.exe C:\path\MyVideos.fvc --mcp-port 7801
claude mcp add --transport http fvc http://127.0.0.1:7801/mcp
```

- The password is entered in the GUI.
- The server accepts connections from this machine only (127.0.0.1).
- Optional token: set `FVC_MCP_TOKEN=<token>` before starting the app, then add
  `--header "Authorization: Bearer <token>"` to the `claude mcp add` command.

## Using it

In Claude Code run `/mcp` to check that `fvc` is connected. Then ask in plain language, for example:

- "Show catalog stats" (`catalog_info`)
- "Find videos with keyword X, rating 4+" (`list_videos`)
- "Add keyword 'beach' to video 12" (`add_video_keyword`)
- "Index the folder D:\Videos" (`index_files`, then `index_status`)
- "Find missing files and duplicates" (`check_catalog`)

Full tool list, security notes and the Act <-> tool map: [`docs/mcp.md`](docs/mcp.md).
