export const TRUST_LEVELS = {
  READ: "read",
  WRITE: "write",
};

export function needsApproval({ trustLevel }) {
  return trustLevel === TRUST_LEVELS.WRITE;
}
