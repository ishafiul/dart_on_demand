# AI assistants

An AI assistant can set up `dod`, write apps for Dart on Demand and deploy them. There are two parts, and they work alone or together:

- **The MCP server**, `dod mcp`, gives the assistant everything `dod` does as tools. ([MCP](https://modelcontextprotocol.io) is how assistants use other programs.)
- **The skill**, [`skills/dart-on-demand`](../skills/dart-on-demand/SKILL.md), teaches it how to make an app, how to convert an existing one, and how each feature works. It's plain Markdown, and people can read it too.

## Set it up

The console has the same steps, with your server's address filled in, under **AI assistants**.

**1. Install `dod`**, if you haven't: see [Your first deploy](install.md#your-first-deploy). `dod mcp --help` tells you whether your version has the MCP server; if it doesn't know the command, install the latest release.

**2. Add the MCP server** to your assistant:

| Assistant | |
|---|---|
| Claude Code | `claude mcp add --scope user dod -- dod mcp` |
| Codex | `codex mcp add dod -- dod mcp` |
| Cursor | the JSON below in `~/.cursor/mcp.json` |
| VS Code | the JSON below in `.vscode/mcp.json`, with `servers` instead of `mcpServers` |
| Others | most take the JSON below in their MCP settings |

```json
{ "mcpServers": { "dod": { "type": "stdio", "command": "dod", "args": ["mcp"] } } }
```

If the app doesn't find `dod`, give its full path (`which dod`) as the command.

**3. Add the skill** (it needs Node.js). [`skills`](https://github.com/vercel-labs/skills) asks which assistants you use and puts it where they look; `-g` is for all your projects:

```sh
npx skills add ishafiul/dart_on_demand -g
```

Or copy the folder `skills/dart-on-demand` yourself: for Claude Code, to `~/.claude/skills/`, or to `.claude/skills/` in a project. Without the skill, the server's `guide` tool has the same text.

**4. Restart the assistant**, and ask it to connect to your server:

> Set up dod for https://deploy.example.com

It checks the address, saves it and opens your browser, where you sign in and allow access as with `dod login`. Your password never goes through the assistant.

**5. Ask for what you want:**

> Make a small notes API with Dart on Demand and deploy it.

> Convert this project to run on Dart on Demand. Tell me what has to change first.

> Why does shop answer with errors since today's deploy?

## The tools

They are the commands, with `_` between the words: `dod kv set` is `kv_set`, and `--share-data` is `share_data`. Tools for a project take its folder as `dir`. Four more aren't commands:

| Tool | |
|---|---|
| `status` | the server, who is signed in, and what's missing |
| `set_server` | sets the server's address, once a server answers there |
| `login` | starts a sign-in and gives the link |
| `guide` | the skill and these docs, for this version of `dod` |

Left out: `dod logs --follow`, which never ends.

## What it may do

It acts as you, with what you allowed when you signed in:

- **Logs and stored data** need a sign-in that asked for them (`login` with `data`, or `dod login --data`).
- **Tools that change nothing are marked so**, and those that delete or take away are marked as destructive. Many assistants ask you before they run the others: leave that on.
- **Deleting an app, its data or a team** takes the name a second time.
- **Secrets:** what you type in the chat goes to the assistant's provider, and so does what the tools answer: logs, KV values, a new token. Set secrets with `dod env set NAME` in your own terminal, which asks for the value, or in the console. Nobody can read them back, the assistant included.
- **A narrower sign-in:** give it a token that can do less, for one app, in the settings of the MCP server: `"env": { "DOD_API": "https://deploy.example.com", "DOD_TOKEN": "dod_..." }`. Then `set_server` and `login` do nothing. See [tokens](accounts.md).
- **Looking only:** `dod mcp --read-only` has no tool that changes anything.
