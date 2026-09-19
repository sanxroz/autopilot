# Tauri + React + Typescript

This template should help get you started developing with Tauri, React and Typescript in Vite.

## Recommended IDE Setup

- [VS Code](https://code.visualstudio.com/) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)

## Linear OAuth

Create a Linear OAuth application with this callback URL:

```text
http://localhost:45459/oauth/linear/callback
```

Autopilot bundles the application's public client ID. **Settings → Integrations → Linear OAuth app** can override it when testing another app. PKCE is used, so no client secret is stored in the desktop app. For local testing, the same screen also accepts a Linear personal API key and stores it in the operating system credential store.
