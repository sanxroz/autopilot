import { createServer } from "node:http";
import { URL } from "node:url";
import { readJson } from "./lib/http-utils.mjs";
import { exchangeOAuth, refreshOAuth, revokeOAuth, startOAuth } from "./lib/oauth-core.mjs";

const PORT = Number.parseInt(process.env.PORT ?? "8787", 10);
const HOST = process.env.HOST ?? "127.0.0.1";

function json(res, status, body) {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(body));
}

const server = createServer(async (req, res) => {
  try {
    if (!req.url) {
      json(res, 400, { error: "invalid_request" });
      return;
    }

    const parsed = new URL(req.url, `http://${req.headers.host || "localhost"}`);

    if (req.method === "GET" && parsed.pathname === "/v1/health") {
      json(res, 200, { ok: true });
      return;
    }

    if (req.method !== "POST") {
      json(res, 405, { error: "method_not_allowed" });
      return;
    }

    const payload = await readJson(req);

    if (parsed.pathname === "/v1/oauth/start") {
      json(res, 200, await startOAuth(payload));
      return;
    }

    if (parsed.pathname === "/v1/oauth/exchange") {
      json(res, 200, await exchangeOAuth(payload));
      return;
    }

    if (parsed.pathname === "/v1/oauth/refresh") {
      json(res, 200, await refreshOAuth(payload));
      return;
    }

    if (parsed.pathname === "/v1/oauth/revoke") {
      json(res, 200, await revokeOAuth(payload));
      return;
    }

    json(res, 404, { error: "not_found" });
  } catch (error) {
    json(res, 400, {
      error: "oauth_broker_error",
      errorDescription: error instanceof Error ? error.message : String(error),
    });
  }
});

server.listen(PORT, HOST, () => {
  console.log(`oauth-broker listening on http://${HOST}:${PORT}`);
});
