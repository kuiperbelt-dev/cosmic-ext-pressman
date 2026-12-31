# Code carried in this repository

Do not edit `cosmic-ext-parts/`, `cosmic-ext-devices/`, `eds-contacts/` or `contacts-core/` here. They are copies of
code shared with other apps.

| Path | What it is | Source commit | License |
|---|---|---|---|
| `cosmic-ext-parts/` | menus, drawer, sidebar, empty page and pictures of printers; copied by that repository's `tools/copy-to.sh` | named in its `SOURCE` | GPL-3.0-or-later |
| `cosmic-ext-devices/` | finding printers and scanners, and the region's paper; no window parts; `tools/copy-to.sh --crate cosmic-ext-devices` | named in its `SOURCE` | GPL-3.0-or-later |
| `eds-contacts/` | address books of Evolution Data Server over D-Bus, built without writing, and its private test server in `rig/`; `tools/sync-contacts.sh` | named in its `SOURCE` | GPL-3.0-or-later |
| `contacts-core/` | contact cards: reading and searching; `tools/sync-contacts.sh` | named in its `SOURCE` | GPL-3.0-or-later |
