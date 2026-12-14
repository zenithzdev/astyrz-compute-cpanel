-- `notifications` predates the automation engine and had no link and a mandatory body.
-- Both are needed for the reminder kinds, which are optional in both respects.
alter table notifications add column if not exists link text;
alter table notifications alter column body drop not null;
