-- Migration 0044: Organization member exclusions (JIT provisioning tombstones)
--
-- When a member is removed from an organization, an exclusion row is recorded
-- so that domain-based just-in-time (JIT) provisioning does not silently
-- re-add them on their next sign-in. Owners/admins can remove an exclusion to
-- restore auto-join, and a new explicit invitation overrides it as well.
CREATE TABLE org_member_exclusions (
  id         TEXT PRIMARY KEY,
  org_id     TEXT NOT NULL,
  user_id    TEXT NOT NULL,
  email      TEXT NOT NULL,        -- lowercase, for admin display + matching robustness
  created_by TEXT NOT NULL,        -- user_id of the remover (or the user for self-removal)
  created_at INTEGER NOT NULL,
  UNIQUE(org_id, user_id),
  FOREIGN KEY (org_id)  REFERENCES organizations(id) ON DELETE CASCADE,
  FOREIGN KEY (user_id) REFERENCES users(id)
);

CREATE INDEX idx_org_member_exclusions_org   ON org_member_exclusions(org_id);
CREATE INDEX idx_org_member_exclusions_email ON org_member_exclusions(email);
