'use strict';

const I18N = {
  en: {
    overview: 'Overview', bridges: 'Bridges', logs: 'Logs', settings: 'Settings', serving: 'Serving', tester: 'Tester',
    workerPool: 'Tor workers', bridgeInventory: 'Bridge inventory', healthyWorkers: 'Healthy serving workers', retestAll: 'Retest all bridges',
    activeTests: 'Active tests', queuedTests: 'Queued tests', eligibleBridges: 'Eligible bridges', xray: 'Xray', resources: 'Resources',
    cpu: 'CPU', memory: 'Memory', uptime: 'Uptime', unavailable: 'Unavailable', noStatus: 'Waiting for authenticated status.',
    refreshStatus: 'Refresh status', refreshConnections: 'Refresh connections', refreshWorker: 'Refresh worker', rotate: 'Rotate bridge',
    pauseTesters: 'Pause testers', resumeTesters: 'Resume testers', testCandidate: 'Test candidate', testerPool: 'Independent testers',
    bridge: 'Bridge', transport: 'Transport', endpoint: 'Endpoint', score: 'Score', rank: 'Rank', latency: 'Latency', reliability: 'Reliability',
    tested: 'Completed tests', lastTest: 'Last tested', result: 'Result', assigned: 'Assigned', select: 'Select', actions: 'Actions',
    search: 'Search bridge ID or endpoint', allTransports: 'All transports', allRanks: 'All ranks', sort: 'Sort by',
    addBridges: 'Add bridge candidates', importHint: 'Paste one or more obfs4 or WebTunnel lines. Credentials stay hidden in the interface and logs.',
    bridgeLines: 'Bridge lines', addAndTest: 'Add bridges', testSelected: 'Test selected', removeSelected: 'Remove selected', removeCandidate: 'Remove',
    clearSelection: 'Clear selection', selected: 'selected', rejected: 'Quarantined bridges', recoveryHint: 'Restore with the complete bridge line. Input is cleared after submission.',
    bridgeLine: 'Complete bridge line', recover: 'Recover bridge', noBridges: 'No bridges match these filters.', noRejected: 'No quarantined bridges.',
    recentEvents: 'Recent manager events', logInfo: 'Only recent manager events are available in current status data.',
    missingLogs: 'Per-process logs, event severity and timestamps are not supplied by the current API.', stage: 'Stage', reasonManualRefresh: 'Manual refresh', reasonRefreshAll: 'Pool refresh', reasonRotate: 'Manual rotation', reasonQuarantine: 'Bridge quarantined', reasonReliability: 'Reliability threshold', reasonBootstrap: 'Repeated bootstrap failures', reasonConnectivity: 'Connectivity failures', reasonFailures: 'Connection failure threshold', reasonRecovery: 'Slow recovery failed',
    severity: 'Severity', allSeverity: 'All available', unclassified: 'Unclassified', source: 'Source', allSources: 'All sources', time: 'Time',
    timestampUnavailable: 'Timestamp unavailable', sourceManager: 'Manager', message: 'Event', export: 'Export redacted log',
    settingsTitle: 'Application settings', settingsHint: 'Only settings supported by the current manager API are shown.',
    healthCheck: 'Health-check interval (seconds)', failureThreshold: 'Connection failure threshold', slowLatency: 'Slow latency threshold (ms)',
    excellentLatency: 'Excellent latency threshold (ms)', slowChecks: 'Slow checks before recovery', recoveryChecks: 'Good checks to recover',
    bootstrapTimeout: 'Bootstrap timeout (seconds)', testerInterval: 'Tester interval (seconds)', cooldown: 'Bridge cooldown (seconds)',
    minTests: 'Minimum tests before quarantine', quarantineScore: 'Quarantine below score', autoRemove: 'Automatically quarantine low-ranked bridges',
    automaticRotation: 'Rotate unhealthy workers automatically', selectionStrategy: 'Xray selection strategy', save: 'Save settings',
    saveSuccess: 'Settings saved.', invalidSettings: 'Settings invalid. Review highlighted values.', loading: 'Loading live state…',
    live: 'Live', reconnecting: 'Reconnecting', disconnected: 'Disconnected', stale: 'Stale', logout: 'Log out', signIn: 'Sign in',
    loginTitle: 'CHETOR sign in', loginPrompt: 'Enter the management token to view and manage this pool.', token: 'Management token',
    invalidToken: 'Invalid management token. Try again.', sessionExpired: 'Session expired. Sign in again.', requestFailed: 'Request failed.',
    noToken: 'Select one or more bridges first.', importCounts: 'Added {added}; duplicates {duplicate}; rejected {rejected}; invalid {invalid}.',
    testsQueued: '{count} bridge tests queued.', connectionsQueued: 'Connection refresh queued.', refreshQueued: 'Worker refresh queued.',
    rotateQueued: 'Bridge rotation queued.', testerUpdated: 'Tester control updated.', removed: '{count} bridge(s) removed.',
    nothingSelected: 'No bridges selected.', failed: 'Failed', rotating: 'Rotating', recovering: 'Recovering', healthy: 'Healthy', acceptable: 'Acceptable', excellent: 'Excellent', slow: 'Slow', disconnectedStatus: 'Disconnected', bootstrapping: 'Bootstrapping', testing: 'Testing', queued: 'Queued', running: 'Running', paused: 'Paused', complete: 'Complete', statusUnavailable: 'Status unavailable', noEvents: 'No manager events in the current snapshot.',
    bootstrap: 'Bootstrap', failures: 'Failures', recovery: 'Recovery', rotation: 'Rotations', lastCheck: 'Last check', diagnostics: 'Diagnostics',
    transportMode: 'Transport mode', webTunnelHost: 'WebTunnel host', hiddenCredentials: 'Bridge credentials hidden',
    exportNotice: 'Export contains redacted manager event text only. No bridge configuration or credentials.',
    statusRefreshed: 'Status refreshed.', importPlaceholder: 'Paste bridge lines here', xraySelected: 'Observed outbound', healthyPool: 'Healthy pool',
    setupRequired: 'Setup required', poolReady: 'Ready to initialize', setupDetail: '{count} eligible bridges available; {required} required. Tor workers and Xray remain stopped until initialized.', initializePool: 'Initialize worker pool', confirmEmptyInventory: 'Remove the final eligible bridge? This returns CHETOR to setup-required state.',
    bridgeHistory: 'Latency history', latencyUnavailable: 'No completed latency measurements', nothingSelected: 'No bridges selected.', authenticated: 'Authenticated', skipContent: 'Skip to content', primaryNavigation: 'Primary navigation', openNavigation: 'Open navigation', liveFooter: 'Live status from CHETOR · bridge credentials are never shown.', weighted: 'weighted', selectVisible: 'Select visible bridges', connection: 'connection', testerTests: 'tester tests', bootstrapReliability: 'bootstrap', connectivityReliability: 'connectivity'
  },
  fa: {
    overview: 'نمای کلی', bridges: 'پل‌ها', logs: 'گزارش‌ها', settings: 'تنظیمات', serving: 'سرویس‌دهنده', tester: 'آزمایشگر',
    workerPool: 'کارگرهای Tor', bridgeInventory: 'موجودی پل‌ها', healthyWorkers: 'کارگر سرویس‌دهنده سالم', retestAll: 'آزمایش دوباره همه پل‌ها', activeTests: 'آزمایش فعال',
    queuedTests: 'آزمایش در صف', eligibleBridges: 'پل واجد شرایط', xray: 'Xray', resources: 'منابع', cpu: 'پردازنده', memory: 'حافظه', uptime: 'مدت فعالیت',
    unavailable: 'در دسترس نیست', noStatus: 'در انتظار وضعیت احراز هویت‌شده.', refreshStatus: 'به‌روزرسانی وضعیت', refreshConnections: 'نوسازی اتصال‌ها',
    refreshWorker: 'نوسازی کارگر', rotate: 'چرخش پل', pauseTesters: 'توقف آزمایشگرها', resumeTesters: 'ادامه آزمایشگرها',
    testCandidate: 'آزمایش نامزد', testerPool: 'آزمایشگرهای مستقل', bridge: 'پل', transport: 'انتقال', endpoint: 'نشانی', score: 'امتیاز', rank: 'رتبه',
    latency: 'تأخیر', reliability: 'پایایی', tested: 'آزمایش تکمیل‌شده', lastTest: 'آخرین آزمایش', result: 'نتیجه', assigned: 'اختصاص‌یافته',
    select: 'انتخاب', actions: 'عملیات', search: 'جست‌وجوی شناسه یا نشانی پل', allTransports: 'همه انتقال‌ها', allRanks: 'همه رتبه‌ها', sort: 'مرتب‌سازی',
    addBridges: 'افزودن نامزد پل', importHint: 'یک یا چند خط obfs4 یا WebTunnel وارد کنید. اطلاعات محرمانه در رابط و گزارش‌ها پنهان می‌مانند.',
    bridgeLines: 'خطوط پل', addAndTest: 'افزودن پل‌ها', testSelected: 'آزمایش انتخاب‌شده‌ها', removeSelected: 'حذف انتخاب‌شده‌ها', removeCandidate: 'حذف',
    clearSelection: 'پاک‌کردن انتخاب', selected: 'انتخاب‌شده', rejected: 'پل‌های قرنطینه‌شده',
    recoveryHint: 'بازیابی با خط کامل پل انجام می‌شود. ورودی پس از ارسال پاک می‌شود.', bridgeLine: 'خط کامل پل', recover: 'بازیابی پل',
    noBridges: 'پلی با این فیلترها پیدا نشد.', noRejected: 'پل قرنطینه‌شده‌ای نیست.', recentEvents: 'رویدادهای اخیر مدیر',
    logInfo: 'فقط رویدادهای اخیر مدیر در داده وضعیت فعلی موجودند.', missingLogs: 'گزارش فرایندها، شدت رویداد و زمان در API فعلی ارائه نمی‌شود.', stage: 'مرحله', reasonManualRefresh: 'نوسازی دستی', reasonRefreshAll: 'نوسازی مجموعه', reasonRotate: 'چرخش دستی', reasonQuarantine: 'قرنطینه پل', reasonReliability: 'آستانه پایایی', reasonBootstrap: 'خطاهای تکراری راه‌اندازی', reasonConnectivity: 'خطاهای اتصال', reasonFailures: 'آستانه خطای اتصال', reasonRecovery: 'بازیابی تأخیر ناموفق',
    severity: 'شدت', allSeverity: 'همه موارد موجود', unclassified: 'دسته‌بندی‌نشده', source: 'منبع', allSources: 'همه منابع', time: 'زمان',
    timestampUnavailable: 'زمان در دسترس نیست', sourceManager: 'مدیر', message: 'رویداد', export: 'خروجی پالایش‌شده',
    settingsTitle: 'تنظیمات برنامه', settingsHint: 'فقط تنظیمات پشتیبانی‌شده توسط API فعلی مدیر نمایش داده می‌شوند.',
    healthCheck: 'فاصله بررسی سلامت (ثانیه)', failureThreshold: 'آستانه خطای اتصال', slowLatency: 'آستانه تأخیر بالا (میلی‌ثانیه)',
    excellentLatency: 'آستانه تأخیر عالی (میلی‌ثانیه)', slowChecks: 'بررسی کند پیش از بازیابی', recoveryChecks: 'بررسی سالم برای بازیابی',
    bootstrapTimeout: 'مهلت راه‌اندازی (ثانیه)', testerInterval: 'فاصله آزمایش (ثانیه)', cooldown: 'زمان انتظار پل (ثانیه)',
    minTests: 'حداقل آزمایش پیش از قرنطینه', quarantineScore: 'قرنطینه زیر امتیاز', autoRemove: 'قرنطینه خودکار پل‌های کم‌رتبه',
    automaticRotation: 'چرخش خودکار کارگر ناسالم', selectionStrategy: 'راهبرد انتخاب Xray', save: 'ذخیره تنظیمات',
    saveSuccess: 'تنظیمات ذخیره شد.', invalidSettings: 'تنظیمات نامعتبر است. مقادیر مشخص‌شده را بررسی کنید.', loading: 'در حال دریافت وضعیت زنده…',
    live: 'زنده', reconnecting: 'اتصال دوباره', disconnected: 'قطع', stale: 'قدیمی', logout: 'خروج', signIn: 'ورود',
    loginTitle: 'ورود به CHETOR', loginPrompt: 'برای مشاهده و مدیریت مجموعه، رمز مدیریت را وارد کنید.', token: 'رمز مدیریت',
    invalidToken: 'رمز مدیریت نامعتبر است. دوباره تلاش کنید.', sessionExpired: 'نشست پایان یافت. دوباره وارد شوید.', requestFailed: 'درخواست ناموفق بود.',
    noToken: 'ابتدا یک یا چند پل انتخاب کنید.', importCounts: 'افزوده: {added}؛ تکراری: {duplicate}؛ ردشده: {rejected}؛ نامعتبر: {invalid}.',
    testsQueued: '{count} آزمایش پل در صف قرار گرفت.', connectionsQueued: 'نوسازی اتصال در صف قرار گرفت.', refreshQueued: 'نوسازی کارگر در صف قرار گرفت.',
    rotateQueued: 'چرخش پل در صف قرار گرفت.', testerUpdated: 'کنترل آزمایشگر به‌روز شد.', removed: '{count} پل حذف شد.',
    nothingSelected: 'پل انتخاب نشده است.', failed: 'ناموفق', rotating: 'در حال چرخش', recovering: 'در حال بازیابی', healthy: 'سالم', acceptable: 'قابل‌قبول', excellent: 'عالی', slow: 'کند', disconnectedStatus: 'قطع', bootstrapping: 'در حال راه‌اندازی', testing: 'در حال آزمایش', queued: 'در صف', running: 'در حال اجرا', paused: 'متوقف', complete: 'تکمیل‌شده', statusUnavailable: 'وضعیت در دسترس نیست', noEvents: 'رویداد مدیریتی در وضعیت فعلی نیست.',
    bootstrap: 'راه‌اندازی', failures: 'خطاها', recovery: 'بازیابی', rotation: 'چرخش‌ها', lastCheck: 'آخرین بررسی', diagnostics: 'جزئیات',
    transportMode: 'حالت انتقال', webTunnelHost: 'میزبان WebTunnel', hiddenCredentials: 'اطلاعات محرمانه پل پنهان است',
    exportNotice: 'خروجی فقط متن رویداد مدیر را پس از پالایش دارد. پیکربندی و اطلاعات محرمانه پل حذف‌اند.',
    statusRefreshed: 'وضعیت به‌روز شد.', importPlaceholder: 'خطوط پل را وارد کنید', xraySelected: 'مسیر خروجی مشاهده‌شده', healthyPool: 'مجموعه سالم',
    setupRequired: 'نیازمند راه‌اندازی', poolReady: 'آماده راه‌اندازی', setupDetail: '{count} پل واجد شرایط موجود است؛ {required} مورد لازم است. کارگرهای Tor و Xray تا زمان راه‌اندازی متوقف می‌مانند.', initializePool: 'راه‌اندازی مجموعه کارگرها', confirmEmptyInventory: 'آخرین پل واجد شرایط حذف شود؟ CHETOR به وضعیت نیازمند راه‌اندازی بازمی‌گردد.',
    bridgeHistory: 'تاریخچه تأخیر', latencyUnavailable: 'اندازه‌گیری تأخیر تکمیل‌شده‌ای نیست', authenticated: 'احراز هویت‌شده', skipContent: 'رفتن به محتوا', primaryNavigation: 'پیمایش اصلی', openNavigation: 'باز کردن ناوبری', liveFooter: 'وضعیت زنده CHETOR · اطلاعات محرمانه پل نمایش داده نمی‌شود.', weighted: 'وزن‌دار', selectVisible: 'انتخاب پل‌های نمایان', connection: 'اتصال', testerTests: 'آزمایش مستقل', bootstrapReliability: 'راه‌اندازی', connectivityReliability: 'اتصال'
  }
};

const ICONS = {
  overview: '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="5" rx="1.5"/><rect x="14" y="12" width="7" height="9" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/></svg>',
  bridges: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 18V7m16 11V7M4 8h16M4 16h16M8 8v8m8-8v8M4 7l2-3 2 3m8 0 2-3 2 3"/></svg>',
  events: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 4.5h14v15H5zM8 8h8M8 12h8M8 16h5"/></svg>',
  settings: '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="3"/><path d="M19 13.5a7 7 0 0 0 0-3l2-1.5-2-3.5-2.4 1a8 8 0 0 0-2.6-1.5L13.5 2h-4L9 5a8 8 0 0 0-2.6 1.5L4 5.5 2 9l2 1.5a7 7 0 0 0 0 3L2 15l2 3.5 2.4-1A8 8 0 0 0 9 19l.5 3h4l.5-3a8 8 0 0 0 2.6-1.5l2.4 1 2-3.5z"/></svg>',
  menu: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16"/></svg>',
  search: '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="10.8" cy="10.8" r="6.8"/><path d="m16 16 4.5 4.5"/></svg>',
  refresh: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 7v5h-5M4 17v-5h5M6 9a7 7 0 0 1 12-2l2 2M4 15l2 2a7 7 0 0 0 12-2"/></svg>',
  plus: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>',
  download: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3v12m-5-5 5 5 5-5M4 20h16"/></svg>',
  arrow: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 12h14m-6-6 6 6-6 6"/></svg>',
  chevron: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m7 10 5 5 5-5"/></svg>'
};
const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];
const html = value => String(value ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const t = key => I18N[state.language][key] || I18N.en[key] || key;
const num = value => new Intl.NumberFormat(state.language === 'fa' ? 'fa-IR' : 'en-US').format(value);
const fmtEpoch = value => value ? new Intl.DateTimeFormat(state.language === 'fa' ? 'fa-IR' : 'en-US', { dateStyle: 'medium', timeStyle: 'short' }).format(new Date(value * 1000)) : t('unavailable');
const fmtBytes = value => Number.isFinite(value) ? `${num((value / 1048576).toFixed(1))} MiB` : t('unavailable');
const safeId = value => html(value).replace(/[^a-zA-Z0-9_-]/g, '_');

const state = {
  language: 'en', view: 'overview', token: '', authless: window.ChetorAuthenticationRequired === false, data: null, streamId: '', revision: -1,
  selected: new Set(), rows: new Map(), expandedWorkers: new Set(), expandedBridges: new Set(), filter: { query: '', transport: 'all', rank: 'all', sort: 'rank' },
  logFilter: { query: '', source: 'all' }, dirtySettings: false, streamController: null,
  startedAt: 0, lastHeartbeat: 0, connection: 'Disconnected'
};

function setConnection(status) {
  state.connection = status;
  const el = $('#connection-state');
  if (!el) return;
  el.dataset.state = status.toLowerCase();
  $('#connection-label').textContent = t(status.toLowerCase());
}
function message(text, error = false) {
  const el = $('#action-message');
  el.textContent = text;
  el.dataset.tone = error ? 'error' : 'success';
}
function toast(text, error = false) {
  const el = document.createElement('div'); el.className = `toast${error ? ' error' : ''}`; el.textContent = text;
  $('#toast-region').append(el); setTimeout(() => el.remove(), 3500);
}
function button(label, action, kind = '') {
  return `<button type="button" class="button ${kind}" data-action="${html(action)}">${html(label)}</button>`;
}
function heading(title, description, actions = '') {
  return `<div class="page-heading"><div><p class="eyebrow">CHETOR / ${html(pageTitle(state.view))}</p><h1 tabindex="-1">${html(t(title))}</h1><p>${html(t(description))}</p></div><div class="heading-actions">${actions}</div></div>`;
}
function rotationReason(value) { const keys = { 'manual-refresh':'reasonManualRefresh', 'manual-refresh-all':'reasonRefreshAll', 'manual-rotate':'reasonRotate', 'bridge-quarantined':'reasonQuarantine', 'reliability-failure':'reasonReliability', 'repeated-bootstrap-failure':'reasonBootstrap', 'recovery-connectivity-failed':'reasonConnectivity', 'connection-failure-threshold':'reasonFailures', 'failed-slow-recovery':'reasonRecovery' }; return value && keys[value] ? t(keys[value]) : value || t('unavailable'); }
function transportLabel(value) { return String(value).toLowerCase() === 'webtunnel' ? 'WebTunnel' : String(value || t('unavailable')); }
function workerForBridge(data, id) { return (data.workers || []).find(worker => worker.bridge_key === id); }
function bridgeForWorker(data, worker) { return (data.bridges || []).find(bridge => bridge.id === worker.bridge_key); }
function safeLogText(value) { const redacted = ChetorUiUtils.redactLogText(value); return state.token ? redacted.split(state.token).join('[redacted]') : redacted; }
function normalizedStatus(status) { return String(status || '').trim().toLowerCase().replace(/_/g, '-'); }
function statusClass(status) {
  const value = normalizedStatus(status);
  if (['healthy','acceptable','excellent','running','connected','complete','tester-complete'].includes(value)) return 'status-good';
  if (value === 'disconnected' || /failed|failure|error|unavailable|timeout/.test(value)) return 'status-bad';
  return 'status-warn';
}
function statusText(status) {
  const value = normalizedStatus(status);
  if (value === 'healthy') return t('healthy');
  if (value === 'acceptable') return t('acceptable');
  if (value === 'excellent') return t('excellent');
  if (value === 'slow') return t('slow');
  if (value === 'disconnected') return t('disconnectedStatus');
  if (value.includes('failed') || value.includes('failure') || value.includes('timeout')) return t('failed');
  if (value === 'unavailable') return t('unavailable');
  if (value === 'rotating') return t('rotating');
  if (value === 'recovering' || value === 'recovery-failed') return value.includes('failed') ? t('failed') : t('recovering');
  if (value === 'bootstrapping' || value.startsWith('bootstrap')) return t('bootstrapping');
  if (value.includes('testing')) return t('testing');
  if (value.includes('queued')) return t('queued');
  if (value === 'running') return t('running');
  if (value === 'paused') return t('paused');
  if (value.includes('complete')) return t('complete');
  return status || t('unavailable');
}
function statusBadge(status) {
  const klass = statusClass(status);
  const sign = klass === 'status-good' ? '✓' : klass === 'status-warn' ? '!' : '×';
  return `<span class="status-text ${klass}"><span class="status-mark" aria-hidden="true">${sign}</span>${html(statusText(status))}</span>`;
}
function pageTitle(view) {
  const key = { overview: 'overview', bridges: 'bridgeInventory', logs: 'logs', settings: 'settingsTitle' }[view];
  return t(key);
}
function navigate(view) {
  if (!['overview', 'bridges', 'logs', 'settings'].includes(view)) return;
  state.view = view;
  $$('.nav-item').forEach(item => {
    const active = item.dataset.view === view; item.classList.toggle('active', active);
    if (active) item.setAttribute('aria-current', 'page'); else item.removeAttribute('aria-current');
  });
  $('#current-location').textContent = pageTitle(view);
  document.title = `${pageTitle(view)} · CHETOR`;
  closeDrawer();
  renderPage();
  $('#view-root h1')?.focus({ preventScroll: true });
  history.replaceState(null, '', `#${view}`);
}
function metric(label, value, detail = '') {
  return `<div class="metric"><div class="metric-label">${html(t(label))}</div><div class="metric-value">${html(value)}<small>${html(detail)}</small></div></div>`;
}
function liveEmpty() {
  return `<div class="empty-state">${html(state.data ? t('statusUnavailable') : t('noStatus'))}</div>`;
}
function workerCard(worker, data) {
  const tester = worker.id >= 5;
  const bridge = bridgeForWorker(data, worker);
  const actionButtons = tester
    ? `${worker.bridge_key ? button(t('testCandidate'), `test-one:${worker.bridge_key}`, 'small') : ''}${button(data.tester_paused ? t('resumeTesters') : t('pauseTesters'), 'tester-toggle', 'small subtle')}`
    : `${button(t('refreshWorker'), `refresh:${worker.id}`, 'small')}${button(t('rotate'), `rotate:${worker.id}`, 'small subtle')}`;
  return `<article class="worker-compact ${tester ? 'testing' : ''}"><div class="worker-compact-top"><span class="worker-number">${num(worker.id)}</span><div class="worker-meta"><strong>Tor ${num(worker.id)} <small>${html(t(tester ? 'tester' : 'serving'))}</small></strong><small>${statusBadge(worker.status)}</small></div><span class="worker-socks" dir="ltr">SOCKS ${num(worker.port)}</span></div><div class="worker-compact-bridge" dir="ltr"><span>${html(worker.bridge_id || t('unavailable'))}</span><small>${bridge ? `${html(bridge.endpoint_host)}:${num(bridge.endpoint_port)}` : ''}</small></div><div class="worker-compact-progress"><span>${html(t('bootstrap'))}</span><strong>${num(worker.bootstrap || 0)}%</strong><div class="progress-track" role="progressbar" aria-label="Tor ${num(worker.id)} bootstrap" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${Number(worker.bootstrap) || 0}"><span style="width:${Math.max(0, Math.min(100, Number(worker.bootstrap) || 0))}%"></span></div></div><div class="worker-compact-bottom"><span>${worker.latency_ms == null ? html(t('unavailable')) : `${num(worker.latency_ms)} ms`} <small>${html(t('latency'))}</small></span><span>${html(statusText(worker.reliability_state || t('unavailable')))} <small>${html(t('reliability'))}</small></span><div class="worker-compact-actions">${actionButtons}</div></div><details class="worker-diagnostics" data-worker-details="${worker.id}" ${state.expandedWorkers.has(worker.id) ? 'open' : ''}><summary data-worker-summary="${worker.id}">${html(t('diagnostics'))}</summary><div>${html(t('failures'))}: ${num(worker.failures)} (${num(worker.connection_failures)} ${html(t('connection'))})<br>${html(t('recovery'))}: ${num(worker.recovery_checks)}/${num(worker.recovery_required)} · ${num(worker.slow_checks)} slow<br>${html(t('rotation'))}: ${num(worker.rotations)} · ${fmtEpoch(worker.last_rotation)}<br>${html(t('stage'))}: ${html(worker.stage || t('unavailable'))}<br>${html(t('lastCheck'))}: ${fmtEpoch(worker.last_check)}<br>${html(rotationReason(worker.rotation_reason))}</div></details></article>`;
}
function renderOverview() {
  const data = state.data;
  if (!data) return `${heading('overview','overview')} ${liveEmpty()}`;
  const workers = [...(data.workers || [])].sort((a,b) => a.id - b.id);
  const actions = `${button(t('refreshStatus'), 'refresh-status', 'small')}${button(t('refreshConnections'), 'refresh-all', 'small primary')}`;
  const ready = data.pool_state === 'ready';
  const running = data.pool_state === 'running';
  const setup = !running ? `<section class="surface setup-notice" role="status"><h2>${html(t(ready ? 'poolReady' : 'setupRequired'))}</h2><p>${html(t('setupDetail').replace('{count}', num(data.eligible_bridge_count ?? data.bridge_count ?? 0)).replace('{required}', num(data.pool_required ?? 4)))}</p><button class="button small" data-action="view:bridges">${html(t('addBridges'))}</button>${ready ? ` <button class="button primary small" data-action="initialize-pool">${html(t('initializePool'))}</button>` : ''}</section>` : '';
  const workerCards = running ? (workers.length ? workers.map(worker => workerCard(worker, data)).join('') : liveEmpty()) : `<div class="empty-state">${html(t('setupRequired'))}</div>`;
  return `${heading('overview','workerPool',actions)}${setup}<div class="metric-strip">${metric('healthyWorkers', `${num(data.healthy_workers ?? 0)} / 4`)}${metric('activeTests', `${num(data.active_tests ?? 0)} / 2`)}${metric('queuedTests', num(data.tester_queue ?? 0))}${metric('eligibleBridges', num(data.eligible_bridge_count ?? data.bridge_count ?? 0))}</div><div class="overview-grid overview-compact-grid"><section class="surface worker-pool-surface"><div class="surface-head"><div><h2>${html(t('workerPool'))}</h2><small>4 ${html(t('serving'))} · 2 ${html(t('tester'))}</small></div></div><div class="worker-card-grid">${workerCards}</div></section><div class="overview-column"><section class="surface"><div class="surface-head"><h2>${html(t('xray'))}</h2>${statusBadge(data.xray_running ? 'Running' : 'Unavailable')}</div><div class="surface-body"><div class="service-row"><div class="service-copy"><strong>${html(t('xraySelected'))}</strong><small>${html(data.xray_selected || t('unavailable'))}</small></div></div><div class="service-row"><div class="service-copy"><strong>${html(t('resources'))}</strong><small>${html(t('cpu'))}: ${data.metrics?.cpu_percent == null ? html(t('unavailable')) : `${num(data.metrics.cpu_percent)}%`} · ${html(t('memory'))}: ${fmtBytes(data.metrics?.memory_bytes)}</small></div></div><div class="service-row"><div class="service-copy"><strong>${html(t('uptime'))}</strong><small>${num(data.uptime_seconds ?? 0)} s</small></div></div></div></section><section class="surface"><div class="surface-head"><h2>${html(t('testerPool'))}</h2>${statusBadge(data.tester_paused ? 'Paused' : 'Running')}</div><div class="surface-body"><p>${num(data.tester_queue ?? 0)} ${html(t('queuedTests').toLowerCase())} · ${num(data.active_tests ?? 0)} ${html(t('activeTests').toLowerCase())}</p>${running ? `${button(data.tester_paused ? t('resumeTesters') : t('pauseTesters'), 'tester-toggle', 'small')} ${button(t('retestAll'), 'test-all', 'small subtle')}` : html(t('setupRequired'))}</div></section><section class="surface"><div class="surface-head"><h2>${html(t('recentEvents'))}</h2><button class="button small subtle" data-action="view:logs">${html(t('logs'))}</button></div><div class="surface-body event-list">${(data.events || []).slice(0, 5).map(event => `<div class="event-item"><span class="event-glyph good" aria-hidden="true">i</span><div class="event-copy"><strong>${html(safeLogText(event))}</strong><small>${html(t('sourceManager'))} · ${html(t('timestampUnavailable'))}</small></div></div>`).join('') || `<p class="muted">${html(t('noEvents'))}</p>`}</div></section></div></div>`;
}
function bridgeMatches(bridge) {
  const query = state.filter.query;
  return (!query || `${bridge.short_id} ${bridge.endpoint_host} ${bridge.webtunnel_host || ''} ${bridge.type}`.toLowerCase().includes(query.toLowerCase()))
    && (state.filter.transport === 'all' || bridge.type === state.filter.transport)
    && (state.filter.rank === 'all' || bridge.rank === state.filter.rank);
}
function renderBridgesPage() {
  const data = state.data;
  const bridges = data?.bridges || [];
  const ranks = ['S', 'A', 'B', 'C', 'F'];
  return `${heading('bridgeInventory','bridgeInventory')}<details class="surface bridge-import"><summary>${html(t('addBridges'))}</summary><div class="bridge-import-body"><p>${html(t('importHint'))}</p><label for="bridge-input">${html(t('bridgeLines'))}</label><textarea id="bridge-input" autocomplete="off" spellcheck="false" placeholder="${html(t('importPlaceholder'))}"></textarea><button class="button primary small" data-action="add-bridges">${html(t('addAndTest'))}</button><span id="import-result" role="status"></span></div></details><div class="toolbar"><label class="search-field">${ICONS.search}<input id="bridge-search" type="search" value="${html(state.filter.query)}" placeholder="${html(t('search'))}" aria-label="${html(t('search'))}"></label><select id="transport-filter" class="control" aria-label="${html(t('transport'))}"><option value="all">${html(t('allTransports'))}</option><option value="obfs4">obfs4</option><option value="webtunnel">WebTunnel</option></select><select id="rank-filter" class="control" aria-label="${html(t('rank'))}"><option value="all">${html(t('allRanks'))}</option>${ranks.map(rank => `<option value="${rank}">${rank}</option>`).join('')}</select><select id="bridge-sort" class="control" aria-label="${html(t('sort'))}"><option value="rank">${html(t('rank'))} / ${html(t('score'))}</option><option value="latency">${html(t('latency'))}</option><option value="reliability">${html(t('reliability'))}</option><option value="last_test">${html(t('lastTest'))}</option></select></div><section class="table-shell" role="region" tabindex="0" aria-label="${html(t('bridgeInventory'))}"><table class="data-table"><thead><tr><th class="select-cell"><input id="select-visible" class="bridge-check" type="checkbox" aria-label="${html(t('selectVisible'))}"></th><th>${html(t('bridge'))}</th><th>${html(t('endpoint'))}</th><th>${html(t('transport'))}</th><th>${html(t('rank'))} / ${html(t('score'))}</th><th>${html(t('latency'))}</th><th>${html(t('tested'))}</th><th>${html(t('reliability'))}</th><th>${html(t('lastTest'))}</th><th>${html(t('assigned'))}</th><th>${html(t('actions'))}</th></tr></thead><tbody id="bridge-rows"></tbody></table><div class="selected-toolbar"><strong id="selected-count">0 ${html(t('selected'))}</strong><div class="bulk-actions">${button(t('clearSelection'),'clear-selection','small subtle')}${button(t('testSelected'),'test-selected','small')}${button(t('removeSelected'),'remove-selected','small danger')}</div></div></section><details class="surface recovery-panel"><summary>${html(t('rejected'))} · ${num(data?.rejected_bridges?.length || 0)}</summary><p>${html(t('recoveryHint'))}</p><ul class="rejected-list">${(data?.rejected_bridges || []).map(item => `<li><strong>${html(item.id)}</strong> · ${num(item.score)}/100 · ${html(item.reason || t('unavailable'))} · ${fmtEpoch(item.rejected_at)}</li>`).join('') || `<li>${html(t('noRejected'))}</li>`}</ul><label for="recover-input">${html(t('bridgeLine'))}</label><input id="recover-input" type="password" autocomplete="off"><button class="button small" data-action="recover-bridge">${html(t('recover'))}</button></details><p class="toolbar-note">${num(bridges.length)} ${html(t('eligibleBridges').toLowerCase())} · ${html(t('hiddenCredentials'))}</p>`;
}
function renderLogsPage() {
  const events = state.data?.events || [];
  return `${heading('logs','recentEvents',button(t('export'),'export-log','small'))}<p class="log-notice">${html(t('logInfo'))} ${html(t('missingLogs'))}</p><div class="toolbar"><label class="search-field">${ICONS.search}<input id="log-search" type="search" value="${html(state.logFilter.query)}" placeholder="${html(t('message'))}" aria-label="${html(t('message'))}"></label><select id="log-source" class="control" aria-label="${html(t('source'))}"><option value="all">${html(t('allSources'))}</option><option value="manager">${html(t('sourceManager'))}</option></select><select class="control" disabled aria-label="${html(t('severity'))}"><option>${html(t('unclassified'))} · ${html(t('unavailable'))}</option></select><span class="muted">${html(t('timestampUnavailable'))}</span></div><section class="table-shell" role="region" tabindex="0" aria-label="${html(t('logs'))}"><table class="data-table events-table"><thead><tr><th>${html(t('time'))}</th><th>${html(t('severity'))}</th><th>${html(t('source'))}</th><th>${html(t('message'))}</th></tr></thead><tbody id="log-rows"></tbody></table></section><p class="toolbar-note">${html(t('exportNotice'))}</p>`;
}
const SETTING_FIELDS = [
  ['health_check_seconds','healthCheck',5,3600], ['failure_threshold','failureThreshold',1,20],
  ['slow_latency_ms','slowLatency',100,60000], ['excellent_latency_ms','excellentLatency',100,60000],
  ['slow_checks_threshold','slowChecks',1,10], ['recovery_success_checks','recoveryChecks',1,10],
  ['bootstrap_timeout_seconds','bootstrapTimeout',30,3600], ['tester_interval_seconds','testerInterval',5,86400],
  ['bridge_cooldown_seconds','cooldown',0,86400], ['auto_remove_min_tests','minTests',3,100],
  ['auto_remove_below_score','quarantineScore',0,100]
];
function renderSettingsPage() {
  const data = state.data;
  const settings = data?.settings || {};
  const controls = SETTING_FIELDS.map(([key,label,min,max]) => `<div class="form-row"><label for="setting-${key}">${html(t(label))}</label><input id="setting-${key}" name="${key}" type="number" min="${min}" max="${max}" step="1" value="${settings[key] ?? ''}" required></div>`).join('');
  return `${heading('settings','settingsHint')}<section class="surface settings-page"><form id="settings-form"><div class="settings-grid">${controls}<label class="toggle-row"><span>${html(t('autoRemove'))}</span><input name="auto_remove_low_score" type="checkbox" ${settings.auto_remove_low_score ? 'checked' : ''}></label><label class="toggle-row"><span>${html(t('automaticRotation'))}</span><input name="automatic_rotation" type="checkbox" ${settings.automatic_rotation ? 'checked' : ''}></label><div class="form-row"><label for="setting-selection_strategy">${html(t('selectionStrategy'))}</label><select id="setting-selection_strategy" name="selection_strategy"><option value="leastPing" ${settings.selection_strategy === 'leastPing' ? 'selected' : ''}>leastPing</option><option value="leastLoad" ${settings.selection_strategy === 'leastLoad' ? 'selected' : ''}>leastLoad</option></select></div></div><div class="action-row"><button class="button primary" type="submit">${html(t('save'))}</button><span id="settings-feedback" role="status" aria-live="polite"></span></div></form></section>`;
}
function renderPage() {
  const root = $('#view-root');
  if (state.view === 'overview') root.innerHTML = renderOverview();
  else if (state.view === 'bridges') root.innerHTML = renderBridgesPage();
  else if (state.view === 'logs') root.innerHTML = renderLogsPage();
  else root.innerHTML = renderSettingsPage();
  if (state.view === 'bridges') bindBridgeControls();
  if (state.view === 'logs') bindLogControls();
  if (state.view === 'settings') bindSettingsForm();
  if (state.data) updateVisibleData();
}
function renderBridgeTable() {
  const body = $('#bridge-rows');
  if (!body || !state.data) return;
  const items = ChetorUiUtils.filterBridges(state.data.bridges || [], state.filter);
  ChetorBridgeSelection.reconcile(state.selected, (state.data.bridges || []).map(item => item.id));
  const ids = new Set(items.map(item => item.id));
  for (const [id, entry] of state.rows) if (!ids.has(id)) { entry.row.remove(); if (!(state.data.bridges || []).some(item => item.id === id)) state.rows.delete(id); }
  if (!items.length) {
    for (const entry of state.rows.values()) entry.row.remove();
    let empty = body.querySelector('[data-empty]');
    if (!empty) { empty = document.createElement('tr'); empty.dataset.empty = 'true'; empty.innerHTML = `<td colspan="11" class="empty-state">${html(t('noBridges'))}</td>`; body.append(empty); }
    updateSelectionCount(); return;
  }
  body.querySelector('[data-empty]')?.remove();
  for (const bridge of items) {
    const fingerprint = JSON.stringify(bridge);
    let entry = state.rows.get(bridge.id);
    if (!entry) { const row = document.createElement('tr'); row.className = 'bridge-row'; row.dataset.bridgeRow = bridge.id; entry = { row, fingerprint: '' }; state.rows.set(bridge.id, entry); }
    if (entry.fingerprint !== fingerprint) {
      if (entry.row.contains(document.activeElement) && entry.fingerprint) entry.pending = bridge;
      else { entry.row.innerHTML = bridgeRowHtml(bridge); entry.fingerprint = fingerprint; }
    }
    entry.row.classList.toggle('selected', state.selected.has(bridge.id));
    const checkbox = entry.row.querySelector('[data-bridge-id]');
    if (checkbox) checkbox.checked = state.selected.has(bridge.id);
  }
  const orderedRows = items.map(item => state.rows.get(item.id).row);
  const currentOrder = [...body.querySelectorAll('[data-bridge-row]')].map(row => row.dataset.bridgeRow);
  const desiredOrder = items.map(item => item.id);
  if (currentOrder.join('\0') !== desiredOrder.join('\0')) {
    const activeRow = document.activeElement?.closest?.('[data-bridge-row]');
    if (activeRow && body.contains(activeRow)) state.pendingBridgeOrder = desiredOrder;
    else { for (const row of orderedRows) body.append(row); state.pendingBridgeOrder = null; }
  }
  const visible = items.filter(item => state.selected.has(item.id)).length;
  const master = $('#select-visible'); if (master) { master.checked = items.length > 0 && visible === items.length; master.indeterminate = visible > 0 && visible < items.length; }
  updateSelectionCount();
}
function bridgeRowHtml(bridge) {
  const history = (bridge.latency_history || []).filter(item => item.latency_ms != null);
  const average = bridge.avg_latency_ms == null ? t('unavailable') : `${num(Math.round(bridge.avg_latency_ms))} ms`;
  const mode = bridge.transport_mode ? `<small>${html(t('transportMode'))}: ${html(bridge.transport_mode)}</small>` : '';
  const tunnel = bridge.webtunnel_host ? `<small>${html(t('webTunnelHost'))}: <span dir="ltr">${html(bridge.webtunnel_host)}</span></small>` : '';
  const diagnostic = `<details class="bridge-history" data-bridge-details="${html(bridge.id)}" ${state.expandedBridges.has(bridge.id) ? 'open' : ''}><summary>${history.length ? `${num(history.length)} · ${html(t('bridgeHistory'))}` : html(t('latencyUnavailable'))}</summary><ol>${history.map(item => `<li>${num(item.latency_ms)} ms · ${fmtEpoch(item.at)}</li>`).join('')}</ol><small>${html(t('reliability'))}: ${num(Math.round((bridge.connectivity_reliability || 0) * 100))}% · ${html(t('bootstrap'))}: ${num(Math.round((bridge.bootstrap_reliability || 0) * 100))}% · ${html(t('failures'))}: ${num(bridge.failure_streak || 0)}</small></details>`;
  const rankClass = ['C','F'].includes(bridge.rank) ? bridge.rank.toLowerCase() : '';
  return `<td class="select-cell"><input class="bridge-check" type="checkbox" data-bridge-id="${html(bridge.id)}" aria-label="${html(t('select'))} ${html(bridge.short_id)}"></td><td><span class="bridge-id">${html(bridge.short_id)}</span></td><td><span class="bridge-host" dir="ltr">${html(bridge.endpoint_host)}:${num(bridge.endpoint_port)}</span>${tunnel}</td><td><span class="transport-label">${html(transportLabel(bridge.type))}</span>${mode}<small>${html(t('hiddenCredentials'))}</small></td><td><span class="rank-badge ${rankClass}">${html(bridge.rank)}</span><span class="latency-main">${num(bridge.score)}/100</span><small>${num(Number(bridge.rank_score || 0).toFixed(1))} ${html(t('weighted'))}</small></td><td><span class="latency-main">${average}</span>${diagnostic}</td><td>${num(bridge.successes)} / ${num((bridge.connection_failures || 0) + (bridge.bootstrap_failures || 0))}<small>${num(bridge.tester_tests)} ${html(t('testerTests'))}</small></td><td>${num(Math.round((bridge.bootstrap_reliability || 0) * 100))}% ${html(t('bootstrapReliability'))}<small>${num(Math.round((bridge.connectivity_reliability || 0) * 100))}% ${html(t('connectivityReliability'))}</small></td><td>${fmtEpoch(bridge.last_test)}<small>${html(bridge.result || t('unavailable'))}</small></td><td>${bridge.assigned_worker == null ? '—' : `Tor ${num(bridge.assigned_worker)}`}</td><td><div class="bridge-row-actions">${button(t('testCandidate'), `test-bridge:${bridge.id}`, 'small')}${button(t('removeCandidate'), `remove-bridge:${bridge.id}`, 'small danger')}</div></td>`;
}
function updateSelectionCount() {
  const count = $('#selected-count');
  if (count) count.textContent = `${num(state.selected.size)} ${t('selected')}`;
  const master = $('#select-visible');
  if (master && state.data) { const visible = ChetorUiUtils.filterBridges(state.data.bridges || [], state.filter); const selected = visible.filter(item => state.selected.has(item.id)).length; master.checked = visible.length > 0 && selected === visible.length; master.indeterminate = selected > 0 && selected < visible.length; }
}
function bindBridgeControls() {
  const search = $('#bridge-search'); search.value = state.filter.query;
  search.addEventListener('input', () => { state.filter.query = search.value; renderBridgeTable(); });
  const transport = $('#transport-filter'); transport.value = state.filter.transport;
  transport.addEventListener('change', () => { state.filter.transport = transport.value; renderBridgeTable(); });
  const rank = $('#rank-filter'); rank.value = state.filter.rank;
  rank.addEventListener('change', () => { state.filter.rank = rank.value; renderBridgeTable(); });
  const sort = $('#bridge-sort'); sort.value = state.filter.sort;
  sort.addEventListener('change', () => { state.filter.sort = sort.value; renderBridgeTable(); });
  $('#bridge-rows').addEventListener('change', event => {
    const checkbox = event.target.closest('[data-bridge-id]'); if (!checkbox) return;
    ChetorBridgeSelection.set(state.selected, checkbox.dataset.bridgeId, checkbox.checked);
    checkbox.closest('tr').classList.toggle('selected', checkbox.checked); updateSelectionCount();
  });
  $('#select-visible').addEventListener('change', event => {
    ChetorUiUtils.filterBridges(state.data?.bridges || [], state.filter).forEach(item => ChetorBridgeSelection.set(state.selected, item.id, event.target.checked));
    renderBridgeTable();
  });
  $('#bridge-rows').addEventListener('toggle', event => { const details = event.target.closest('[data-bridge-details]'); if (!details) return; if (details.open) state.expandedBridges.add(details.dataset.bridgeDetails); else state.expandedBridges.delete(details.dataset.bridgeDetails); }, true);
  $('#bridge-rows').addEventListener('focusout', event => {
    const row = event.target.closest('[data-bridge-row]'); if (!row) return;
    queueMicrotask(() => {
      if (row.contains(document.activeElement)) return;
      const entry = state.rows.get(row.dataset.bridgeRow);
      if (entry?.pending) { const latest = entry.pending; entry.pending = null; entry.row.innerHTML = bridgeRowHtml(latest); entry.fingerprint = JSON.stringify(latest); }
      const body = $('#bridge-rows');
      if (state.pendingBridgeOrder && body && !body.contains(document.activeElement?.closest?.('[data-bridge-row]'))) {
        for (const id of state.pendingBridgeOrder) { const pending = state.rows.get(id); if (pending && body.contains(pending.row)) body.append(pending.row); }
        state.pendingBridgeOrder = null;
      }
      renderBridgeTable();
    });
  });
}
function bindLogControls() {
  $('#log-search').addEventListener('input', event => { state.logFilter.query = event.target.value; renderLogRows(); });
  $('#log-source').value = state.logFilter.source;
  $('#log-source').addEventListener('change', event => { state.logFilter.source = event.target.value; renderLogRows(); });
}
function renderLogRows() {
  const body = $('#log-rows'); if (!body) return;
  const query = state.logFilter.query.toLowerCase();
  const items = (state.data?.events || []).map((text, index) => ({ id: index, text: safeLogText(text) }))
    .filter(item => !query || item.text.toLowerCase().includes(query));
  body.replaceChildren();
  for (const item of items) {
    const row = document.createElement('tr');
    row.innerHTML = `<td>${html(t('timestampUnavailable'))}</td><td><span class="severity status-info">${html(t('unclassified'))}</span></td><td>${html(t('sourceManager'))}</td><td class="event-main">${html(item.text)}</td>`;
    body.append(row);
  }
  if (!items.length) { const row = document.createElement('tr'); row.innerHTML = `<td colspan="4" class="empty-state">${html(t('noEvents'))}</td>`; body.append(row); }
}
function renderSettingsForm() {
  const form = $('#settings-form'); if (!form || !state.data?.settings || state.dirtySettings) return;
  const settings = state.data.settings;
  for (const [key] of SETTING_FIELDS) if (form.elements[key] && document.activeElement !== form.elements[key]) form.elements[key].value = settings[key];
  for (const key of ['auto_remove_low_score','automatic_rotation']) if (form.elements[key] && document.activeElement !== form.elements[key]) form.elements[key].checked = settings[key];
  if (form.elements.selection_strategy && document.activeElement !== form.elements.selection_strategy) form.elements.selection_strategy.value = settings.selection_strategy;
}
function bindSettingsForm() {
  const form = $('#settings-form');
  form.addEventListener('input', () => { state.dirtySettings = true; });
  form.addEventListener('change', () => { state.dirtySettings = true; });
  form.addEventListener('submit', async event => { event.preventDefault(); await saveSettings(form); });
  renderSettingsForm();
}
function updateOverview() {
  if (state.view !== 'overview') return;
  const active = document.activeElement;
  const focusedWorkerSummary = active?.dataset?.workerSummary;
  for (const item of $$('[data-worker-details][open]')) state.expandedWorkers.add(Number(item.dataset.workerDetails));
  for (const item of $$('[data-worker-details]:not([open])')) state.expandedWorkers.delete(Number(item.dataset.workerDetails));
  const focusAction = active?.dataset?.action;
  const selectionStart = active && 'selectionStart' in active ? active.selectionStart : null;
  $('#view-root').innerHTML = renderOverview();
  if (focusAction) {
    const replacement = $(`[data-action="${CSS.escape(focusAction)}"]`);
    replacement?.focus({ preventScroll: true });
    if (selectionStart != null && replacement?.setSelectionRange) replacement.setSelectionRange(selectionStart, selectionStart);
  } else if (focusedWorkerSummary) {
    $(`[data-worker-summary="${CSS.escape(focusedWorkerSummary)}"]`)?.focus({ preventScroll: true });
  }
}
function updateVisibleData() {
  if (state.view === 'overview') updateOverview();
  else if (state.view === 'bridges') renderBridgeTable();
  else if (state.view === 'logs') renderLogRows();
  else renderSettingsForm();
  const healthy = state.data?.healthy_workers;
  $('#sidebar-health').textContent = healthy == null ? t('unavailable') : `${num(healthy)} / 4 ${t('healthyPool').toLowerCase()}`;
  $('#sidebar-health-detail').textContent = `${num(state.data?.bridge_count ?? 0)} ${t('eligibleBridges').toLowerCase()}`;
}
function applySnapshot(data, eventName, eventId) {
  if (!data || typeof data.revision !== 'number' || typeof data.stream_id !== 'string') return false;
  const newSession = data.stream_id !== state.streamId;
  if (!newSession && data.revision <= state.revision && eventName !== 'sync') return false;
  if (!newSession && data.revision < state.revision) return false;
  state.streamId = data.stream_id; state.revision = data.revision; state.data = data;
  updateVisibleData();
  return true;
}
function drawState() {
  if (state.view === 'overview') updateOverview();
  else if (state.view === 'bridges') renderBridgeTable();
  else if (state.view === 'logs') renderLogRows();
  else renderSettingsForm();
}
async function api(url, options = {}) {
  const headers = new Headers(options.headers || {});
  if (state.token) headers.set('Authorization', `Bearer ${state.token}`);
  try {
    const response = await fetch(url, { ...options, headers, cache: 'no-store' });
    if (response.status === 401) { showLogin(t('sessionExpired')); return null; }
    return response;
  } catch (_) { message(t('requestFailed'), true); return null; }
}
async function apiJson(url, options = {}) {
  const response = await api(url, options); if (!response) return null;
  const data = await response.json().catch(() => ({}));
  if (!response.ok) { message(data.error || t('requestFailed'), true); return null; }
  return data;
}
async function loadStatus() {
  const response = await api('/api/status'); if (!response || !response.ok) return;
  try { applySnapshot(await response.json(), 'sync'); message(t('statusRefreshed')); }
  catch (_) { message(t('requestFailed'), true); }
}
function parseSseFrame(frame) {
  const item = { event: 'message', id: '', data: '' };
  for (const line of frame.split(/\r?\n/)) {
    if (!line || line.startsWith(':')) continue;
    const index = line.indexOf(':'); const key = index < 0 ? line : line.slice(0, index);
    const value = index < 0 ? '' : line.slice(index + 1).replace(/^ /, '');
    if (key === 'event') item.event = value;
    else if (key === 'id') item.id = value;
    else if (key === 'data') item.data += `${item.data ? '\n' : ''}${value}`;
  }
  return item;
}
async function connectLive() {
  let delay = 1000; state.startedAt = Date.now();
  while (state.token || state.authless) {
    const controller = new AbortController(); state.streamController = controller;
    try {
      setConnection('Reconnecting');
      const headers = { Accept: 'text/event-stream' }; if (state.token) headers.Authorization = `Bearer ${state.token}`;
      const response = await fetch('/api/events', { headers, signal: controller.signal, cache: 'no-store' });
      if (response.status === 401) { showLogin(t('sessionExpired')); return; }
      if (!response.ok || !response.body) throw new Error('SSE unavailable');
      const reader = response.body.getReader(); const decoder = new TextDecoder(); let buffer = '';
      state.lastHeartbeat = Date.now();
      const timer = setInterval(() => {
        if (Date.now() - state.lastHeartbeat > 45000) { setConnection('Stale'); controller.abort(); }
      }, 3000);
      try {
        while (state.token || state.authless) {
          const { value, done } = await reader.read(); if (done) throw new Error('SSE ended');
          buffer += decoder.decode(value, { stream: true });
          let boundary;
          while ((boundary = buffer.search(/\r?\n\r?\n/)) >= 0) {
            const frame = buffer.slice(0, boundary); const separator = buffer.slice(boundary).match(/^\r?\n\r?\n/)[0];
            buffer = buffer.slice(boundary + separator.length); const event = parseSseFrame(frame);
            if (event.event === 'heartbeat') { state.lastHeartbeat = Date.now(); setConnection('Live'); continue; }
            if (event.event === 'sync' || event.event === 'state') {
              let data; try { data = JSON.parse(event.data); } catch (_) { continue; }
              if (applySnapshot(data, event.event, event.id)) { state.lastHeartbeat = Date.now(); delay = 1000; setConnection('Live'); }
            }
          }
        }
      } finally { clearInterval(timer); reader.cancel().catch(() => {}); }
    } catch (_) {
      if (!state.token && !state.authless) return;
      setConnection(Date.now() - state.startedAt > 30000 ? 'Disconnected' : 'Reconnecting');
      await new Promise(resolve => setTimeout(resolve, delay + Math.random() * 300));
      delay = Math.min(delay * 2, 30000);
    }
  }
}
async function post(url, body = '') {
  const response = await apiJson(url, { method: 'POST', body });
  if (response) { await loadStatus(); return response; }
  return null;
}
async function saveSettings(form) {
  const raw = {};
  for (const [key] of SETTING_FIELDS) raw[key] = form.elements[key].value;
  raw.auto_remove_low_score = form.elements.auto_remove_low_score.checked;
  raw.automatic_rotation = form.elements.automatic_rotation.checked;
  raw.selection_strategy = form.elements.selection_strategy.value;
  const checked = ChetorUiUtils.validateSettings(raw);
  const feedback = $('#settings-feedback');
  if (!checked.ok) { feedback.textContent = checked.error; feedback.dataset.tone = 'error'; return; }
  const body = Object.entries(checked.values).map(([key,value]) => `${key}=${value}`).join('\n');
  const result = await post('/api/settings', body);
  if (!result) { feedback.textContent = t('requestFailed'); feedback.dataset.tone = 'error'; return; }
  if (result) { state.dirtySettings = false; feedback.textContent = t('saveSuccess'); feedback.dataset.tone = 'success'; renderSettingsForm(); }
}
async function addBridges() {
  const input = $('#bridge-input'); const lines = input.value;
  if (!lines.trim()) { message(t('invalidSettings'), true); return; }
  const result = await post('/api/bridges', lines);
  if (result) { input.value = ''; $('#import-result').textContent = t('importCounts').replace('{added}', num(result.added)).replace('{duplicate}', num(result.duplicate)).replace('{rejected}', num(result.rejected)).replace('{invalid}', num(result.invalid)); }
}
async function runAction(action, element) {
  if (action === 'refresh-status') return loadStatus();
  if (action === 'initialize-pool') { const result = await post('/api/initialize'); if (result) { await loadStatus(); toast(t('initializePool')); } return; }
  if (action === 'refresh-all') { const result = await post('/api/refresh', ''); if (result) toast(t('connectionsQueued')); return; }
  if (action.startsWith('refresh:')) { const result = await post('/api/refresh', action.split(':')[1]); if (result) toast(t('refreshQueued')); return; }
  if (action.startsWith('rotate:')) { const result = await post('/api/rotate', action.split(':')[1]); if (result) toast(t('rotateQueued')); return; }
  if (action === 'tester-toggle') { const result = await post('/api/tester-toggle'); if (result) toast(t('testerUpdated')); return; }
  if (action === 'test-all') { const result = await post('/api/test-all'); if (result) toast(t('testsQueued').replace('{count}', 'all')); return; }
  if (action.startsWith('test-one:')) { await post('/api/test', action.slice('test-one:'.length)); return; }
  if (action === 'add-bridges') return addBridges();
  if (action === 'test-selected') {
    const ids = ChetorBridgeSelection.ids(state.selected); if (!ids.length) return message(t('noToken'), true);
    const result = await post('/api/test-selected', ids.join(',')); if (result) toast(t('testsQueued').replace('{count}', num(result.queued ?? 0))); return;
  }
  if (action === 'remove-selected') {
    const ids = ChetorBridgeSelection.ids(state.selected); if (!ids.length) return message(t('nothingSelected'), true);
    const confirmEmpty = ids.length >= Number(state.data?.eligible_bridge_count ?? state.data?.bridge_count ?? 0) && !window.confirm(t('confirmEmptyInventory'));
    if (confirmEmpty) return;
    const endpoint = ids.length >= Number(state.data?.eligible_bridge_count ?? state.data?.bridge_count ?? 0) ? '/api/remove-confirmed' : '/api/remove';
    for (const id of ids) { const result = await apiJson(endpoint, { method: 'POST', body: id }); if (!result) return; state.selected.delete(id); }
    await loadStatus(); toast(t('removed').replace('{count}', num(ids.length))); return;
  }
  if (action === 'clear-selection') { ChetorBridgeSelection.clear(state.selected); renderBridgeTable(); return; }
  if (action.startsWith('test-bridge:')) return post('/api/test', action.slice('test-bridge:'.length));
  if (action.startsWith('remove-bridge:')) {
    const id = action.slice('remove-bridge:'.length); const last = Number(state.data?.eligible_bridge_count ?? state.data?.bridge_count ?? 0) <= 1;
    if (last && !window.confirm(t('confirmEmptyInventory'))) return;
    const result = await apiJson(last ? '/api/remove-confirmed' : '/api/remove', { method: 'POST', body: id });
    if (result) { state.selected.delete(id); await loadStatus(); } return;
  }
  if (action === 'recover-bridge') {
    const input = $('#recover-input'); const line = input.value.trim(); if (!line) return message(t('bridgeLine'), true);
    const result = await post('/api/recover', line); input.value = ''; if (result) toast(t('recover')); return;
  }
  if (action === 'export-log') return exportLogs();
  if (action === 'logout') return showLogin('');
  if (action.startsWith('view:')) return navigate(action.slice(5));
}
function exportLogs() {
  const rows = (state.data?.events || []).map(text => safeLogText(text));
  const blob = new Blob([JSON.stringify({ note: t('exportNotice'), timestamp: t('timestampUnavailable'), source: t('sourceManager'), events: rows }, null, 2)], { type: 'application/json' });
  const url = URL.createObjectURL(blob); const link = document.createElement('a'); link.href = url; link.download = 'chetor-redacted-events.json'; link.click(); setTimeout(() => URL.revokeObjectURL(url), 0);
}
function showLogin(errorText = '') {
  state.streamController?.abort(); state.streamController = null; state.token = ''; state.data = null; state.streamId = ''; state.revision = -1; state.selected.clear(); state.rows.clear();
  state.dirtySettings = false; state.pendingBridgeOrder = null;
  $('#app').hidden = true; $('#login').hidden = false; $('#login-error').textContent = errorText; $('#token').value = '';
  $('#view-root').replaceChildren(); $('#action-message').textContent = ''; $('#import-result')?.replaceChildren();
  $('#bridge-input') && ($('#bridge-input').value = ''); $('#recover-input') && ($('#recover-input').value = '');
  $('#settings-form')?.reset();
  setConnection('Disconnected');
}
function setLanguage(language) {
  const form = $('#settings-form');
  const settingsDraft = state.view === 'settings' && state.dirtySettings && form ? Object.fromEntries([...form.elements].filter(field => field.name).map(field => [field.name, field.type === 'checkbox' ? field.checked : field.value])) : null;
  const drafts = Object.fromEntries(['bridge-input','recover-input','bridge-search','log-search'].map(id => [id, $(`#${id}`)?.value]).filter(([,value]) => value !== undefined));
  const focusedId = document.activeElement?.id;
  const focusStart = document.activeElement && 'selectionStart' in document.activeElement ? document.activeElement.selectionStart : null;
  state.language = language; document.documentElement.lang = language; document.documentElement.dir = language === 'fa' ? 'rtl' : 'ltr';
  for (const element of $$('[data-i18n]')) { const key = element.dataset.i18n; if (I18N[language][key]) element.textContent = t(key); }
  for (const id of ['locale-toggle','login-locale']) { const button = $(`#${id}`); if (!button) continue; button.textContent = language === 'en' ? 'فا · فارسی' : 'EN · English'; button.setAttribute('aria-label', language === 'en' ? 'Switch language to Persian' : 'تغییر زبان به انگلیسی'); }
  for (const element of $$('[data-i18n-aria]')) { const key = element.dataset.i18nAria; element.setAttribute('aria-label', t(key)); }
  $('#menu-toggle').setAttribute('aria-label', t('openNavigation'));
  if (state.data) { renderPage(); if (settingsDraft && $('#settings-form')) { for (const [key,value] of Object.entries(settingsDraft)) { const field = $('#settings-form').elements[key]; if (field) field.type === 'checkbox' ? field.checked = value : field.value = value; } } for (const [id,value] of Object.entries(drafts)) { const field = $(`#${id}`); if (field) field.value = value; } if (focusedId) { const focused = $(`#${CSS.escape(focusedId)}`); focused?.focus({ preventScroll: true }); if (focusStart != null && focused?.setSelectionRange) focused.setSelectionRange(focusStart, focusStart); } }
  setConnection(state.connection);
}
function closeDrawer() {
  $('#sidebar').classList.remove('open'); $('#mobile-scrim').hidden = true; $('#menu-toggle').setAttribute('aria-expanded', 'false');
}
function setDrawer(open) {
  $('#sidebar').classList.toggle('open', open); const mobile = matchMedia('(max-width: 600px)').matches;
  $('#mobile-scrim').hidden = !mobile || !open; $('#menu-toggle').setAttribute('aria-expanded', String(mobile && open));
}

for (const element of $$('[data-icon]')) element.innerHTML = ICONS[element.dataset.icon] || '';
$('#navigation').addEventListener('click', event => { const item = event.target.closest('[data-view]'); if (item) navigate(item.dataset.view); });
document.addEventListener('click', async event => {
  const control = event.target.closest('[data-action]'); if (!control) return;
  if (control.dataset.action === 'view:logs') return navigate('logs');
  control.disabled = true;
  try { await runAction(control.dataset.action, control); }
  finally { if (control.isConnected) control.disabled = false; }
});
$('#locale-toggle').addEventListener('click', () => setLanguage(state.language === 'en' ? 'fa' : 'en'));
$('#login-locale').addEventListener('click', () => setLanguage(state.language === 'en' ? 'fa' : 'en'));
$('#menu-toggle').addEventListener('click', () => setDrawer(!$('#sidebar').classList.contains('open')));
$('#mobile-scrim').addEventListener('click', closeDrawer);
document.addEventListener('keydown', event => { if (event.key === 'Escape' && $('#sidebar').classList.contains('open')) { closeDrawer(); $('#menu-toggle').focus(); } });
window.addEventListener('resize', closeDrawer);
$('#login-form').addEventListener('submit', async event => {
  event.preventDefault(); $('#login-error').textContent = '';
  const supplied = $('#token').value;
  const response = await api('/api/login', { method: 'POST', body: supplied });
  if (!response) { $('#login-error').textContent = t('requestFailed'); return; }
  if (!response.ok) { $('#login-error').textContent = t('invalidToken'); return; }
  state.token = supplied; $('#token').value = ''; $('#login').hidden = true; $('#app').hidden = false;
  const hash = location.hash.slice(1); navigate(['overview','bridges','logs','settings'].includes(hash) ? hash : 'overview');
  await loadStatus(); connectLive();
});

if (state.authless) {
  $('#login').hidden = true; $('#app').hidden = false; navigate('overview'); loadStatus(); connectLive();
} else {
  setConnection('Disconnected');
}
setInterval(() => {
  if ((state.token || state.authless) && state.connection === 'Live' && Date.now() - state.lastHeartbeat > 45000) setConnection('Stale');
}, 5000);
