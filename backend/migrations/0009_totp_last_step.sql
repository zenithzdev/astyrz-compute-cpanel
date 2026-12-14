-- 0009: remember the newest TOTP step a login has consumed, so a captured code cannot be
-- replayed within its validity window (RFC 6238 section 5.2: verifiers SHOULD reject reuse).
alter table users add column if not exists totp_last_used_step bigint;
