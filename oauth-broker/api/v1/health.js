import { sendJson } from "../../../lib/http-utils.mjs";

export default async function handler(_req, res) {
  sendJson(res, 200, { ok: true });
}
