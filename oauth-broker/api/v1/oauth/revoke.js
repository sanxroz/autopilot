import { readJson, sendJson } from "../../../../lib/http-utils.mjs";
import { revokeOAuth } from "../../../../lib/oauth-core.mjs";

export default async function handler(req, res) {
  if (req.method !== "POST") {
    sendJson(res, 405, { error: "method_not_allowed" });
    return;
  }

  try {
    const payload = await readJson(req);
    const result = await revokeOAuth(payload);
    sendJson(res, 200, result);
  } catch (error) {
    sendJson(res, 400, {
      error: "oauth_broker_error",
      errorDescription: error instanceof Error ? error.message : String(error),
    });
  }
}
