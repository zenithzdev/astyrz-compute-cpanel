# Screenshots

Generated from an isolated demo installation (`astyrz_demo` database, port 8091) seeded with
fictional customers, plans and servers. No production data, customer names, addresses or
credentials are shown. Addresses use the `203.0.113.0/24` documentation range.

Regenerate with:

```bash
# demo panel on http://127.0.0.1:8091 with fixture data, then:
cd frontend && npm install && npx playwright install chromium
node ../docs/shots.cjs
```
