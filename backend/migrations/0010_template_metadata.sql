-- 0010: OS image metadata for the multi-OS reinstall engine.
-- os_type drives executor behaviour (cloud-init vs agent-only vs sysprep images),
-- version/arch are shown in the customer picker and admin catalogue.
alter table os_templates add column if not exists os_type text not null default 'linux';
alter table os_templates add column if not exists arch text not null default 'amd64';
alter table os_templates add column if not exists version text;

alter table os_templates drop constraint if exists os_templates_os_type_chk;
alter table os_templates
  add constraint os_templates_os_type_chk check (os_type in ('linux','windows','bsd'));

-- `family` is now a free-form display group (Ubuntu, Debian, FreeBSD, Windows Server, ...);
-- os_type carries the machine-readable behaviour. The old fixed enum blocked every new OS.
alter table os_templates drop constraint if exists os_templates_family_check;
