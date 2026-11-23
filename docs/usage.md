# Usage

## Interactive search

Open the TUI with every indexed session:

```bash
fr
```

Start with a free-text query or CLI filter:

```bash
fr "authentication bug"
fr -a claude
fr -a codex -d backend "api error"
```

Free text searches titles, conversation content, and bounded single-token directory/path matches. Exact matches are boosted, while fuzzy matching keeps common typos useful.

## Search filters

Filters work in the initial query and directly in the TUI search box.

### Agents

```text
agent:claude             # Include one agent
agent:claude,codex       # Include multiple agents
agent:omp                # Search OMP's separate session store
-agent:vibe              # Exclude an agent
agent:claude,!codex      # Include Claude and exclude Codex
```

### Directories

Directory filters use case-insensitive substring matching:

```text
dir:myproject
dir:backend,!test
```

### Dates

```text
date:today
date:yesterday
date:<1h
date:<2d
date:>1w
date:week
date:month
```

Relative units are `m`, `h`, `d`, `w`, `mo`, and `y`. `date:today` and `date:yesterday` use local civil-day boundaries, including daylight-saving transitions.

### Combining filters

```bash
fr "agent:claude date:<1d api bug"
fr "dir:backend -agent:vibe auth"
```

Type a partial filter such as `agent:cl` and press `Tab` to accept the suggestion.

## TUI color themes

The TUI detects whether the terminal has a dark or light background. Override the detected theme when needed:

```bash
fr --theme light
fr --theme dark
FAST_RESUME_THEME=light fr
```

The command-line option takes precedence over `FAST_RESUME_THEME`. Automatic detection falls back to the dark theme when the terminal does not report its background color.

## Non-interactive commands

```bash
# List matching sessions without opening the TUI (--no-tui is an alias)
fr --list "agent:codex"

# Return stable machine-readable results
fr --json --limit 10 "agent:codex api error"

# Serve the existing index without scanning for changes
fr --json --no-refresh "agent:codex api error"

# Rebuild the index from every source
fr --rebuild

# Show index and activity statistics
fr --stats
```

### JSON output

`--json` prints exactly one JSON object to stdout and implies non-interactive listing. Diagnostics and errors stay on stderr.

```json
{
  "schema_version": 1,
  "sessions": [
    {
      "id": "abc123",
      "agent": "codex",
      "title": "Review API authentication",
      "name": null,
      "directory": "/work/backend",
      "timestamp": "2026-07-15T12:00:00+02:00",
      "message_count": 8,
      "resume_command": ["codex", "resume", "abc123"]
    }
  ],
  "meta": {
    "state": "more",
    "total": 24,
    "offset": 0,
    "limit": 10,
    "returned": 10,
    "next_offset": 10
  },
  "agents": {
    "codex": {"badge": "codex", "color": [0, 166, 126], "light_color": [0, 115, 85]}
  }
}
```

Continue with the same query and filters plus `--offset <next_offset>` only while `meta.state` is `more`. Stop on `complete` or `past_end`. `--all` returns every match from the requested offset; it conflicts with an explicit `--limit`.

`agents` has an entry for every agent a session's `agent` can name (the example shows one), with the badge and colors the TUI draws it in: `color` for dark themes, `light_color` for light ones, each `[r, g, b]`, or `null` for a color the terminal defines. A program that lists sessions itself can match the TUI without copying its palette.

The JSON session objects omit indexed conversation content and internal refresh fields. `name` is a stored session name, such as a Claude custom title or fork name, a Codex thread name, or a Pi/OMP user-set name. It is `null` when none was recorded. `title` falls back to generated titles and the opening prompt, so only `name` is safe to treat as identity. Pi and OMP are distinct agents even when their native session IDs match. `--yolo` changes supported `resume_command` values but never starts a session in JSON mode.

Non-interactive calls refresh the index first. If another `fr` process holds the refresh lock, the call prints a notice on stderr and waits. Pass `--no-refresh` to skip the scan and serve the last indexed state immediately.

Run `fr --agent-context` to print the bundled Agent Skill for coding-agent use.

### Previewing one conversation

Print an exact indexed conversation without opening the TUI or resuming an agent:

```bash
fr --preview 11111111-1111-4111-8111-111111111111 --agent omp
```

The agent and full session ID select the conversation; names and partial IDs are not selectors.
The output includes identity, directory, activity time, and the indexed user/assistant text.
It is not truncated to the TUI's opening snippet, so a terminal preview pane can scroll through later differences.
System payloads and large tool results stay excluded, as in the index.

Preview reads only the existing index and never refreshes source stores.
Run `fr --json --all` first when a picker needs a current snapshot.
`--no-refresh` is accepted explicitly, but is already how preview behaves.
Missing IDs fail without substituting another conversation.

### Picking a session for another program

`fr --pick <FILE>` opens the TUI, but choosing a session writes it to `FILE` instead of resuming it, so a launcher can resume the session its own way:

```json
{"schema_version": 1, "session": {"id": "abc123", "agent": "codex", "title": "Review API authentication", "name": null, "directory": "/work/backend", "timestamp": "2026-07-15T12:00:00+02:00", "message_count": 8, "resume_command": ["codex", "resume", "abc123"]}}
```

The session object matches `--json`, except that `resume_command` is exactly the command the TUI would have run, including a yolo choice made in its prompt. Quitting without a choice writes `"session": null`. The TUI draws on the terminal, so the result goes to a file rather than stdout.

## Command reference

```text
Usage: fr [OPTIONS] [QUERY]

Arguments:
  [QUERY]                 Search query

Options:
  -a, --agent <AGENT>     Filter by agent
  -d, --directory <DIR>   Filter by directory substring
      --list              List sessions to stdout instead of opening the TUI
                          [alias: --no-tui]
      --json              Output a stable JSON session list
      --preview <ID>      Print one exact indexed conversation (requires --agent)
      --limit <N>         Maximum sessions to return (default: 50)
      --offset <N>        Skip matching sessions
      --all               Return all matches from the requested offset
      --no-refresh        Serve the existing index without scanning for changes
      --rebuild           Rebuild the Tantivy index from a fresh scan
      --stats             Show index and session statistics
                          (honors -a and -d filters)
      --agent-context     Print concise instructions for coding agents
      --yolo              Force auto-approve flags where supported
      --no-yolo           Never add auto-approve flags, not even for a
                          session recorded in yolo mode
      --pick <FILE>       Write the session chosen in the TUI as JSON to FILE
                          instead of resuming it
      --theme <THEME>      Select auto, dark, or light TUI colors
                          [env: FAST_RESUME_THEME=] [default: auto]
      --images            Enable agent artwork when supported
      --no-images         Disable agent artwork
      --image-protocol <PROTOCOL>
                          auto, kitty, sixel, or iterm2
  -h, --help              Print help
  -V, --version           Print version
```

## Keybindings

Press `F1` in the TUI to show all keyboard shortcuts.

### Search input

| Key | Action |
| --- | --- |
| `←` / `→` or `Ctrl+B` / `Ctrl+F` | Move the cursor |
| `Home` / `End` or `Ctrl+A` / `Ctrl+E` | Move to the start or end |
| `Backspace` | Delete the previous character |
| `Delete` / `Ctrl+D` | Delete the next character |
| `Ctrl+W` | Delete the previous word |
| `Ctrl+U` | Delete to the start |
| `Tab` / `Shift+Tab` | Accept a suggestion or cycle the agent filter |

### Results navigation

| Key | Action |
| --- | --- |
| `↑` / `↓` | Move selection |
| `Ctrl+J` / `Ctrl+K` | Move selection |
| `Page Up` / `Page Down` | Move by 10 rows |
| `Enter` | Resume the selected session |

### Preview and actions

| Key | Action |
| --- | --- |
| `Ctrl+P` | Toggle the preview pane |
| `Alt`+`+` / `Alt`+`-` | Scroll the preview pane |
| Mouse wheel | Scroll the list or preview under the pointer |
| `Ctrl+Y` | Copy the complete resume command |
| `F1` | Show or close keyboard help |
| `Esc` / `Ctrl+C` | Quit |

### Yolo confirmation

| Key | Action |
| --- | --- |
| `Tab` | Toggle the selected answer |
| `←` / `→` | Select No or Yolo |
| `Enter` | Confirm |
| `y` / `n` | Select Yolo or No directly |
| `Esc` | Cancel |

## Yolo mode

Yolo mode resumes an agent with its auto-approve or skip-permissions option when available.

| Agent | Added option | Detected from session |
| --- | --- | --- |
| Antigravity CLI | `--dangerously-skip-permissions` | No |
| Claude | `--dangerously-skip-permissions` | No |
| Codex | `--dangerously-bypass-approvals-and-sandbox` | Yes |
| Copilot CLI | `--yolo` | No |
| Crush | `--yolo` | No |
| Cursor CLI | `--yolo` | No |
| Grok Build | `--always-approve` | No |
| Kimi Code | `--yolo` | No |
| Vibe | `--agent auto-approve` | Yes |
| OpenCode | Configuration-based | — |
| Pi | Not applicable | — |
| Copilot in VS Code | Not applicable | — |

Codex and Vibe record their permission mode in session data, so fast-resume can preserve it automatically. Antigravity CLI, Claude, Copilot CLI, Crush, Cursor CLI, Grok Build, and Kimi Code do not; the TUI asks before resuming them. Pi has no fast-resume yolo variant. Pass `fr --yolo` to skip prompts and force supported options for agents that have one, or `fr --no-yolo` to skip prompts and never add them, not even for a session recorded in yolo mode; `--json` and `--pick` output follow the same choice.

## Statistics

`fr --stats` reports:

- Total indexed sessions and messages
- Index size and date range
- Raw data size and indexed content by agent
- Activity by weekday and hour
- Most active directories

Example:

```text
Index Statistics

  Total sessions          751
  Total messages          13,799
  Avg messages/session    18.4
  Index size              15.5 MB
  Index location          ~/.cache/fast-resume/tantivy_index

Data by Agent

Agent              Files       Disk   Sessions   Messages    Content
------------------------------------------------------------------------
claude               477   312.9 MB        377      10415     3.1 MB
codex                107    23.6 MB         89        321   890.6 KB
opencode            9275    46.3 MB         72       1912   597.7 KB
```

The shown index location is the default. When `XDG_CACHE_HOME` is an absolute path, fast-resume uses `$XDG_CACHE_HOME/fast-resume/tantivy_index` instead.

## Terminal images

Artwork is enabled automatically when the terminal exposes a supported image protocol. Use:

```bash
fr --no-images
fr --image-protocol kitty
fr --image-protocol sixel
fr --image-protocol iterm2
```

See [installation](installation.md) for terminal guidance and [how it works](how-it-works.md) for adapter and index details.
