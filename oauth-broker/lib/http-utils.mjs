export async function readJson(req) {
  if (req.body && typeof req.body === "object") {
    return req.body;
  }

  const chunks = [];
  for await (const chunk of req) {
    chunks.push(chunk);
  }

  const raw = Buffer.concat(chunks).toString("utf8").trim();
  if (!raw) {
    return {};
  }
  return JSON.parse(raw);
}

export function sendJson(res, status, payload) {
  res.status(status).json(payload);
}

export function serializeTokenPayload(result) {
  return {
    accessToken: result.accessToken,
    refreshToken: result.refreshToken,
    scope: result.scope,
    expiresIn: result.expiresIn,
  };
}
