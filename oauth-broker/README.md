# OAuth Broker

Tiny OAuth broker for Autopilot desktop builds.

## Why this exists

Desktop apps should not ship provider `client_secret` values. This broker holds secrets server-side and performs exchange/refresh/revoke on behalf of the app.

## Endpoints

- `GET /v1/health`
- `POST /v1/oauth/start`
- `POST /v1/oauth/exchange`
- `POST /v1/oauth/refresh`
- `POST /v1/oauth/revoke`

All responses are JSON.

## Local run

1. Copy env template:

```bash
cp oauth-broker/.env.example oauth-broker/.env
```

2. Fill provider credentials in `oauth-broker/.env`.

3. Run broker:

```bash
set -a; source oauth-broker/.env; set +a
npm run oauth-broker
```

4. Run app against broker:

```bash
export AUTOPILOT_OAUTH_BROKER_URL="http://127.0.0.1:8787"
npm run tauri dev
```

## Deploy on Vercel

1. Create a new Vercel project using `oauth-broker` as the Root Directory.
2. Add all `AUTOPILOT_*` variables from `.env.example` in Vercel Project Settings -> Environment Variables.
3. Deploy.
4. The included `oauth-broker/vercel.json` rewrites `/v1/*` to `/api/v1/*`, so your app can keep using `/v1/oauth/...` paths.

Set in app runtime:

```bash
export AUTOPILOT_OAUTH_BROKER_URL="https://<your-project>.vercel.app"
```

## Where each env value comes from

### Google

- `AUTOPILOT_GOOGLE_CLIENT_ID`: Google Cloud Console -> APIs & Services -> Credentials -> OAuth 2.0 Client ID
- `AUTOPILOT_GOOGLE_CLIENT_SECRET`: same OAuth client details page
- `AUTOPILOT_GOOGLE_REDIRECT_URI`: one exact redirect URI configured on that OAuth client (for this app use `autopilot://oauth/callback/google`)

### Slack

- `AUTOPILOT_SLACK_CLIENT_ID`: Slack API portal -> Your App -> Basic Information -> App Credentials
- `AUTOPILOT_SLACK_CLIENT_SECRET`: same page
- `AUTOPILOT_SLACK_REDIRECT_URI`: Slack API portal -> OAuth & Permissions -> Redirect URLs (for this app use `autopilot://oauth/callback/slack`)

### Linear

- `AUTOPILOT_LINEAR_CLIENT_ID`: Linear Developer Settings -> OAuth Applications -> your app
- `AUTOPILOT_LINEAR_CLIENT_SECRET`: same app page
- `AUTOPILOT_LINEAR_REDIRECT_URI`: redirect URL configured in that Linear OAuth app (for this app use `autopilot://oauth/callback/linear`)

### GitHub

- `AUTOPILOT_GITHUB_CLIENT_ID`: GitHub -> Settings -> Developer settings -> OAuth Apps -> your app
- `AUTOPILOT_GITHUB_CLIENT_SECRET`: same app page
- `AUTOPILOT_GITHUB_REDIRECT_URI`: Authorization callback URL configured in that OAuth app (for this app use `autopilot://oauth/callback/github_ops`)

## Notes

- Redirect URI values must match exactly between provider dashboards and env vars.
- Keep secrets only in Vercel env vars; never commit them.
- End users should never set provider secrets on their machines.
