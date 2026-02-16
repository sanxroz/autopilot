# Tauri + React + Typescript

This template should help get you started developing with Tauri, React and Typescript in Vite.

## Recommended IDE Setup

- [VS Code](https://code.visualstudio.com/) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)

## Operations Connector OAuth Configuration

Set these environment variables before running the app to enable real OAuth/token exchange for integrations:

- `AUTOPILOT_GOOGLE_CLIENT_ID`
- `AUTOPILOT_GOOGLE_CLIENT_SECRET` (optional for some desktop OAuth configs, but recommended)
- `AUTOPILOT_GOOGLE_REDIRECT_URI` (optional, defaults to `autopilot://oauth/callback/google`)
- `AUTOPILOT_SLACK_CLIENT_ID`
- `AUTOPILOT_SLACK_CLIENT_SECRET`
- `AUTOPILOT_SLACK_REDIRECT_URI` (optional, defaults to `autopilot://oauth/callback/slack`)
- `AUTOPILOT_LINEAR_CLIENT_ID`
- `AUTOPILOT_LINEAR_CLIENT_SECRET`
- `AUTOPILOT_LINEAR_REDIRECT_URI` (optional, defaults to `autopilot://oauth/callback/linear`)
- `AUTOPILOT_GITHUB_CLIENT_ID`
- `AUTOPILOT_GITHUB_CLIENT_SECRET`
- `AUTOPILOT_GITHUB_REDIRECT_URI` (optional, defaults to `autopilot://oauth/callback/github_ops`)

Google default scopes requested by the app:

- `https://www.googleapis.com/auth/calendar.events`
- `https://www.googleapis.com/auth/gmail.modify`
- `https://www.googleapis.com/auth/gmail.send`
- `https://www.googleapis.com/auth/meetings.space.readonly`

## Agent Backend + Claude Pro/Max (Local)

Run the local agent backend in a second terminal:

- `npm run agent-backend`

Optional environment variables:

- `AUTOPILOT_AGENT_BACKEND_URL` (defaults to `http://127.0.0.1:8788`)
- `AUTOPILOT_AGENT_MODEL` (for example `gpt-4.1-mini` or `claude-sonnet-4-5`)
- `AUTOPILOT_AGENT_AUTH_PATH` (defaults to `~/.local/share/autopilot/agent-auth.json`)
- `AUTOPILOT_LINEAR_MCP_ENABLED` (`true` by default; set `false` to disable Linear MCP tool loading)
- `AUTOPILOT_LINEAR_MCP_SSE_URL` (defaults to `https://mcp.linear.app/sse`)
- `AUTOPILOT_LINEAR_MCP_BEARER_TOKEN` (optional; if unset, backend requests Linear OAuth access token from local bridge)
- `AUTOPILOT_LINEAR_MCP_ALLOW_WRITE` (`true` by default; set `false` to restrict to read-only MCP tools)
- `AUTOPILOT_LINEAR_MCP_TOOL_PREFIX` (defaults to `linear_mcp_`)

Claude Pro/Max local auth flow:

1. Open `Agent` mode.
2. Click `Connect Claude Pro/Max`.
3. Complete login in the browser and paste the returned authorization code.
4. The local backend exchanges OAuth and stores a generated Anthropic API key in the local auth file.

If you prefer environment-based auth, set `AUTOPILOT_ANTHROPIC_API_KEY` (or `ANTHROPIC_API_KEY`) and skip the OAuth connect step.
