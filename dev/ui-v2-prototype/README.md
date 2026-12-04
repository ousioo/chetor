# CHETOR UI V2 · Stage 2B prototype

Development-only static prototype. No Tor process, management API, credential, bridge configuration, container or service is used. All worker, Xray, resource, bridge and log values are illustrative; hostnames use `.example`, identifiers are synthetic and abbreviated.

Open `index.html` directly in a browser. Sidebar navigation has exactly three views: Overview, Bridges and Logs. Language toggle switches English/Persian and RTL direction. Mobile uses the existing slide-out drawer; tablet collapses the sidebar.

Overview contains four serving-worker and two isolated-tester sample cards, expandable diagnostics, pool and bridge summaries, Xray/resources, recent events and expandable settings. Refresh controls and settings alter sample page state only. Bridges retains sortable/filterable rows, stable checkbox selection, bulk sample actions, import preview that clears pasted text without saving it, and expandable measurement details. Logs combines sample operational events and diagnostics; severity, source and time filters update only table rows. Export downloads filtered, redacted sample fields only.

## Files

- `index.html` — accessible three-view shell and navigation.
- `styles.css` — dark purple/mint responsive design system, compact worker cards, data table and Persian RTL layout.
- `app.js` — sample data, bilingual labels and local prototype interactions.

No data persists after reload. Prototype does not connect to or replace CHETOR's authenticated SSE dashboard. SSE heartbeat, reconnect and stale-state behavior remain outside this static design stage and must be preserved during later integration.

## Checks

`node --check app.js` and static HTML/navigation/CSS structure checks pass. Browser rendering and interaction screenshots remain unverified: Chrome executable unavailable, Playwright Firefox unavailable in the agent environment.
