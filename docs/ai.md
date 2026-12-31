# AI assistants

An AI assistant can set up `dod`, write apps for Dart on Demand and deploy them. There are two parts, and they work alone or together:

- **The MCP server**, `dod mcp`, gives the assistant everything `dod` does as tools. ([MCP](https://modelcontextprotocol.io) is how assistants use other programs.)
- **The skill**, [`skills/dart-on-demand`](../skills/dart-on-demand/SKILL.md), teaches it how to make an app, how to convert an existing one, and how each feature works. It's plain Markdown, and people can read it too.

## The MCP server

[Install `dod`](install.md#your-first-deploy), then add it to your assistant. Claude Code:

```sh
claude mcp add dod -- dod mcp
```

Most others have a settings file for it:

```json
{ "mcpServers": { "dod": { "command": "dod", "args": ["mcp"] } } }
```

If the app doesn't find `dod`, give its full path (`which dod`). For an assistant that may look but not change anything, use `dod mcp --read-only`.

Then ask it to connect to your server: *"Set up dod for https://deploy.example.com"*. It checks the address, saves it and opens your browser, where you sign in and allow access as with `dod login`. Your password never goes through the assistant.

**The tools** are the commands, with `_` between the words: `dod kv set` is `kv_set`, and `--share-data` is `share_data`. Tools for a project take its folder as `dir`. Four more aren't commands:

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

## The skill

With [`skills`](https://github.com/vercel-labs/skills), which knows where each assistant keeps them:

```sh
npx skills add ishafiul/dart_on_demand --skill dart-on-demand
```

Or copy the folder `skills/dart-on-demand` yourself: for Claude Code, to `~/.claude/skills/`, or to `.claude/skills/` in a project.

Without the skill, the `guide` tool has the same text.
