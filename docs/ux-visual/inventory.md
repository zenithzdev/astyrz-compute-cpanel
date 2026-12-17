# UX visual inventory

## App shell
- Sidebar (desktop, 220px) + mobile drawer; sticky top bar; max width 1360.
- Design system: Tailwind tokens + `ui.tsx` primitives (Card, Stat, Button, Badge, Meter, Tabs, Modal, EmptyState, inputs).
- Dark theme default, light toggle. Geist/Geist Mono, 14px base.

## Routes / states reachable
- `/login`, `/forgot-password`, `/reset-password`: signed-out auth shell.
- `/` overview: admin empty (no VMs), customer empty.
- `/servers`: empty state, filters/tabs; with VMs.
- `/servers/:id` 20 sections: overview, console, power, reinstall, credentials, hostname, networking, DNS, SSH keys, firewall, storage, backups, snapshots, monitoring, hardware, ISO, rescue, schedules, activity, settings. Requires a VM; not reachable with no VMs.
- `/activity`: empty and populated.
- `/account`: profile/security/2FA/API keys/sessions.
- `/support`: ticket list/detail empty and selected.
- `/billing`: plan/invoices empty.
- `/admin`: tabs overview, nodes, customers, discovery, plans, OS images, network, billing, automation, tickets, audit. Most are empty states; node exists.
- 404.
- Dialogs: create customer, create plan, add node, add template, confirm dialogs, toasts.

## Reachable now
No VMs on host; server detail states require a disposable VM. Admin role exists; no customers. Node astyrz-compute connected.
