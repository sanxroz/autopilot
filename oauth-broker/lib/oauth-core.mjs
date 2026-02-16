import { randomUUID } from "node:crypto";

const PROVIDERS = {
  google: {
    clientId: process.env.AUTOPILOT_GOOGLE_CLIENT_ID,
    clientSecret: process.env.AUTOPILOT_GOOGLE_CLIENT_SECRET,
    redirectUri: process.env.AUTOPILOT_GOOGLE_REDIRECT_URI ?? "autopilot://oauth/callback/google",
    authUrl: "https://accounts.google.com/o/oauth2/v2/auth",
    tokenUrl: "https://oauth2.googleapis.com/token",
    revokeUrl: "https://oauth2.googleapis.com/revoke",
    scopeDelimiter: " ",
    startExtra: {
      access_type: "offline",
      prompt: "consent",
      include_granted_scopes: "true",
    },
  },
  slack: {
    clientId: process.env.AUTOPILOT_SLACK_CLIENT_ID,
    clientSecret: process.env.AUTOPILOT_SLACK_CLIENT_SECRET,
    redirectUri: process.env.AUTOPILOT_SLACK_REDIRECT_URI ?? "autopilot://oauth/callback/slack",
    authUrl: "https://slack.com/oauth/v2/authorize",
    tokenUrl: "https://slack.com/api/oauth.v2.access",
    revokeUrl: "https://slack.com/api/auth.revoke",
    scopeDelimiter: ",",
    startExtra: {},
  },
  linear: {
    clientId: process.env.AUTOPILOT_LINEAR_CLIENT_ID,
    clientSecret: process.env.AUTOPILOT_LINEAR_CLIENT_SECRET,
    redirectUri: process.env.AUTOPILOT_LINEAR_REDIRECT_URI ?? "autopilot://oauth/callback/linear",
    authUrl: "https://linear.app/oauth/authorize",
    tokenUrl: "https://api.linear.app/oauth/token",
    revokeUrl: "https://api.linear.app/oauth/revoke",
    scopeDelimiter: " ",
    startExtra: {},
  },
  github_ops: {
    clientId: process.env.AUTOPILOT_GITHUB_CLIENT_ID,
    clientSecret: process.env.AUTOPILOT_GITHUB_CLIENT_SECRET,
    redirectUri: process.env.AUTOPILOT_GITHUB_REDIRECT_URI ?? "autopilot://oauth/callback/github_ops",
    authUrl: "https://github.com/login/oauth/authorize",
    tokenUrl: "https://github.com/login/oauth/access_token",
    revokeUrl: null,
    scopeDelimiter: " ",
    startExtra: {},
  },
};

function providerConfig(providerKey) {
  const config = PROVIDERS[providerKey];
  if (!config) {
    throw new Error(`Unsupported provider '${providerKey}'`);
  }
  if (!config.clientId) {
    throw new Error(`Missing client id for provider '${providerKey}'`);
  }
  if (!config.clientSecret) {
    throw new Error(`Missing client secret for provider '${providerKey}'`);
  }
  return config;
}

function expiresInSeconds(expiresIn) {
  const seconds = Number(expiresIn);
  if (!Number.isFinite(seconds) || seconds <= 0) return null;
  return seconds;
}

async function postForm(url, form, acceptJson = false) {
  const response = await fetch(url, {
    method: "POST",
    headers: {
      "content-type": "application/x-www-form-urlencoded",
      ...(acceptJson ? { accept: "application/json" } : {}),
    },
    body: new URLSearchParams(form),
  });

  const text = await response.text();
  let body;
  try {
    body = text ? JSON.parse(text) : {};
  } catch {
    body = { raw: text };
  }

  if (!response.ok) {
    const message = typeof body?.error === "string" ? body.error : response.statusText;
    const details = typeof body?.error_description === "string" ? body.error_description : undefined;
    throw new Error(details ? `${message} (${details})` : message);
  }
  return body;
}

function normalizeTokenResponse(provider, tokenBody) {
  if (provider === "slack") {
    if (!tokenBody.ok) {
      throw new Error(tokenBody.error || "slack_exchange_failed");
    }
    return {
      accessToken: tokenBody.access_token || tokenBody.authed_user?.access_token || null,
      refreshToken: tokenBody.refresh_token || null,
      scope: tokenBody.authed_user?.scope || tokenBody.scope || null,
      expiresIn: expiresInSeconds(tokenBody.expires_in),
    };
  }

  return {
    accessToken: tokenBody.access_token || null,
    refreshToken: tokenBody.refresh_token || null,
    scope: tokenBody.scope || null,
    expiresIn: expiresInSeconds(tokenBody.expires_in),
  };
}

export async function startOAuth(payload) {
  const provider = String(payload.provider || "").trim();
  const config = providerConfig(provider);
  const state = String(payload.state || randomUUID());
  const scopes = Array.isArray(payload.scopes) ? payload.scopes : [];
  const redirectUri = payload.redirectUri || payload.redirect_uri || config.redirectUri;
  const challenge = payload.codeChallenge || payload.code_challenge;
  const challengeMethod = payload.codeChallengeMethod || payload.code_challenge_method || "S256";

  const url = new URL(config.authUrl);
  url.searchParams.set("response_type", "code");
  url.searchParams.set("client_id", config.clientId);
  url.searchParams.set("redirect_uri", redirectUri);
  url.searchParams.set("state", state);
  if (scopes.length > 0) {
    url.searchParams.set("scope", scopes.join(config.scopeDelimiter));
  }
  for (const [key, value] of Object.entries(config.startExtra)) {
    url.searchParams.set(key, value);
  }
  if (challenge) {
    url.searchParams.set("code_challenge", challenge);
    url.searchParams.set("code_challenge_method", challengeMethod);
  }

  return {
    authorizationUrl: url.toString(),
    callbackScheme: redirectUri,
    state,
  };
}

export async function exchangeOAuth(payload) {
  const provider = String(payload.provider || "").trim();
  const config = providerConfig(provider);
  const code = String(payload.code || "").trim();
  const redirectUri = String(payload.redirectUri || payload.redirect_uri || config.redirectUri).trim();
  const codeVerifier = payload.codeVerifier || payload.code_verifier;

  if (!code) {
    throw new Error("Missing authorization code");
  }

  const form = {
    grant_type: "authorization_code",
    code,
    client_id: config.clientId,
    client_secret: config.clientSecret,
    redirect_uri: redirectUri,
  };

  if (codeVerifier) {
    form.code_verifier = codeVerifier;
  }

  const tokenBody = await postForm(config.tokenUrl, form, provider === "github_ops");
  const normalized = normalizeTokenResponse(provider, tokenBody);

  if (!normalized.accessToken) {
    throw new Error("Token exchange response missing access token");
  }

  return normalized;
}

export async function refreshOAuth(payload) {
  const provider = String(payload.provider || "").trim();
  const config = providerConfig(provider);
  const refreshToken = String(payload.refreshToken || payload.refresh_token || "").trim();

  if (!refreshToken) {
    throw new Error("Missing refresh token");
  }

  const form = {
    grant_type: "refresh_token",
    refresh_token: refreshToken,
    client_id: config.clientId,
    client_secret: config.clientSecret,
  };

  const tokenBody = await postForm(config.tokenUrl, form, provider === "github_ops");
  const normalized = normalizeTokenResponse(provider, tokenBody);

  if (!normalized.accessToken) {
    throw new Error("Refresh response missing access token");
  }

  return normalized;
}

export async function revokeOAuth(payload) {
  const provider = String(payload.provider || "").trim();
  const config = providerConfig(provider);
  const token = String(payload.token || "").trim();

  if (!token) {
    throw new Error("Missing token");
  }
  if (!config.revokeUrl) {
    return { revoked: false, reason: "provider_revoke_not_supported" };
  }

  if (provider === "slack") {
    await fetch(config.revokeUrl, {
      method: "POST",
      headers: { Authorization: `Bearer ${token}` },
    });
    return { revoked: true };
  }

  await postForm(config.revokeUrl, { token });
  return { revoked: true };
}
