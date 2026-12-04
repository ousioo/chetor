const icons = {
  overview: '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="5" rx="1.5"/><rect x="14" y="12" width="7" height="9" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/></svg>',
  workers: '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="9" cy="8" r="3"/><path d="M3.5 20v-1.4a5.5 5.5 0 0 1 11 0V20M16 5.5a3 3 0 0 1 0 5.8M17 14a4.5 4.5 0 0 1 3.5 4.4V20"/></svg>',
  bridges: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 18V7m16 11V7M4 8h16M4 16h16M8 8v8m8-8v8M4 7l2-3 2 3m8 0 2-3 2 3"/></svg>',
  performance: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 19V5m0 14h18M6 15l4-4 3 2 6-7"/><circle cx="19" cy="6" r="1"/></svg>',
  events: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 4.5h14v15H5zM8 8h8M8 12h8M8 16h5"/></svg>',
  settings: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 8.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7Z"/><path d="m19.4 15 .1.1a1.7 1.7 0 1 1-2.4 2.4l-.1-.1a1.7 1.7 0 0 0-2.9 1.2v.2a1.7 1.7 0 1 1-3.4 0v-.2a1.7 1.7 0 0 0-2.9-1.2l-.1.1a1.7 1.7 0 1 1-2.4-2.4l.1-.1A1.7 1.7 0 0 0 4.2 12h-.2a1.7 1.7 0 1 1 0-3.4h.2a1.7 1.7 0 0 0 1.2-2.9l-.1-.1a1.7 1.7 0 1 1 2.4-2.4l.1.1a1.7 1.7 0 0 0 2.9-1.2v-.2a1.7 1.7 0 1 1 3.4 0v.2a1.7 1.7 0 0 0 2.9 1.2l.1-.1a1.7 1.7 0 1 1 2.4 2.4l-.1.1a1.7 1.7 0 0 0 1.2 2.9h.2a1.7 1.7 0 1 1 0 3.4h-.2a1.7 1.7 0 0 0-1.2 2.9Z" transform="translate(1.3 1.2) scale(.88)"/></svg>',
  search: '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="10.8" cy="10.8" r="6.8"/><path d="m16 16 4.5 4.5"/></svg>',
  refresh: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 7v5h-5M4 17v-5h5"/><path d="M6 9a7 7 0 0 1 12-2l2 2M4 15l2 2a7 7 0 0 0 12-2"/></svg>',
  arrow: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 12h14m-6-6 6 6-6 6"/></svg>',
  chevron: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m7 10 5 5 5-5"/></svg>',
  menu: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16"/></svg>',
  info: '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 11v5m0-8h.01"/></svg>',
  plus: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>',
  download: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3v12m-5-5 5 5 5-5M4 20h16"/></svg>',
  filter: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 6h16M7 12h10m-7 6h4"/></svg>'
};

const i18n = {
  en: {
    workspace: 'WORKSPACE', overview: 'Overview', workers: 'Workers', bridges: 'Bridges', performance: 'Performance', events: 'Events & Logs', settings: 'Settings', logs: 'Logs', sampleData: 'Sample data', failures: 'Failures',
    allSystemsNominal: 'Sample dashboard', prototypeMode: 'Prototype mode', opsConsole: 'Operations console', live: 'SIMULATED', mockStream: 'Mock stream',
    mockDisclaimer: 'Illustrative data · No Tor processes or management APIs are connected.', viewOverview: 'Network overview', overviewDesc: 'Serving pool, bridge health and recent activity at a glance.', refreshStatus: 'Sync preview', refreshConnections: 'Refresh connections',
    activeWorkers: 'Serving workers', testingWorkers: 'Bridge testers', eligibleBridges: 'Eligible bridges', medianLatency: 'Median latency', ready: 'ready', of: 'of', healthy: 'healthy', testing: 'testing', queued: 'queued',
    workerPool: 'Worker pool', servingSlots: '4 serving slots', testerSlots: '2 independent testers', viewAll: 'View all', bridgeHealth: 'Bridge inventory health', last24h: 'Current eligible inventory', rankDistribution: 'Score distribution', torConnectivity: 'Tor connectivity', allCircuitsReady: 'All circuits established', xrayRouter: 'Xray router', routingActive: 'Routing across serving pool', resourceUse: 'Resource use', cpu: 'CPU', memory: 'Memory', recentEvents: 'Recent events', seeEventLog: 'See event log',
    workersTitle: 'Workers', workersDesc: 'Six isolated Tor instances · testers never route client traffic.', serving: 'SERVING', tester: 'TESTER', currentBridge: 'Current bridge', endpoint: 'Endpoint', latency: 'Latency', bootstrap: 'Bootstrap', reliability: 'Reliability', rotation: 'Last rotation', diagnostics: 'Diagnostics', refreshWorker: 'Refresh worker', rotateBridge: 'Rotate bridge', testCandidate: 'Test candidate', queueNext: 'Queue next', pauseTester: 'Pause tester', resumeTester: 'Resume tester',
    bridgesTitle: 'Bridge inventory', bridgesDesc: 'Rank candidates, inspect test history and manage the selection queue.', addBridge: 'Add bridge', searchBridges: 'Search identifier or endpoint', allTransports: 'All transports', allRanks: 'All ranks', sortBy: 'Sort by', score: 'Score', lastTested: 'Last tested', successRate: 'Reliability', selected: 'selected', clear: 'Clear', testSelected: 'Test selected', removeSelected: 'Remove selected', selectAll: 'Select visible bridges',
    bridge: 'Bridge', transport: 'Transport', rank: 'Rank', tests: 'Tests', detail: 'Details', history: 'Latency history', samples: 'samples', avg: 'avg', latest: 'latest', assigned: 'Assigned', result: 'Last result', noBridges: 'No bridges match these filters.', showDetails: 'Show details', hideDetails: 'Hide details', test: 'Test',
    performanceTitle: 'Performance', performanceDesc: 'Illustrative latency and reliability measurements from the mock pool.', p50: 'Median', p95: '95th percentile', successRateLabel: 'Connectivity success', latencyTrend: 'Serving worker latency', lastHour: 'Last hour · sample data', byWorker: 'Latency by worker', bootstrapSuccess: 'Bootstrap success', probes: 'Connectivity probes',
    eventsTitle: 'Events & logs', eventsDesc: 'Operational history for the manager, workers and bridge testers.', allSeverity: 'All severity', info: 'Info', warning: 'Warning', error: 'Error', time: 'Time', source: 'Source', message: 'Event', severity: 'Severity', eventCount: 'events shown', exportLog: 'Export sample log',
    settingsTitle: 'Settings', settingsDesc: 'Prototype controls only. Values are not connected to CHETOR configuration.', healthSection: 'Health monitoring', healthInterval: 'Health-check interval', slowThreshold: 'Slow latency threshold', failureThreshold: 'Failure threshold', rotationSection: 'Bridge rotation', autoRotation: 'Automatic rotation', autoRotationDesc: 'Rotate a worker after its configured failure threshold.', cooldown: 'Bridge cooldown', testerSection: 'Bridge testers', testerInterval: 'Tester interval', testerEnabled: 'Background testing', testerEnabledDesc: 'Test eligible candidates in the shared queue.', interfaceSection: 'Interface', language: 'Language', darkAppearance: 'Dark appearance', saveSettings: 'Save preview settings', resetSettings: 'Reset', settingsSaved: 'Preview settings saved.', settingsReset: 'Preview settings reset.',
    stateHealthy: 'Healthy', stateExcellent: 'Excellent', stateAcceptable: 'Acceptable', stateSlow: 'Slow', stateTesting: 'Testing', stateBootstrapping: 'Bootstrapping', stateQueued: 'Queued', stateRecovering: 'Recovering', stateDisconnected: 'Disconnected', statePaused: 'Paused',
    testPassed: 'Test passed', testRunning: 'Test running', testQueued: 'Test queued', scoreRank: 'Score rank', endpointDetails: 'Endpoint details', bootstrapReliability: 'Bootstrap reliability', connectivityReliability: 'Connectivity reliability', recentMeasurements: 'Recent measurements', rotationReason: 'Rotation reason', operationComplete: 'Prototype action complete.', refreshQueued: 'Worker refresh simulated.', testerPausedToast: 'Tester paused.', testerResumedToast: 'Tester resumed.', bridgesQueuedToast: 'Selected bridges queued for mock tests.', noSelection: 'Select at least one bridge first.', selectionCleared: 'Selection cleared.', prototypeOnly: 'Prototype only · changes are local to this page.', hostName: 'Host name', port: 'Port', mode: 'Mode', updated: 'Updated',
    persian: 'فارسی', english: 'English', backToTop: 'Back to top', success: 'Success', warningLabel: 'Warning', failure: 'Failure', workerRefreshStarted: 'Refresh started for Tor', testerStatus: 'Tester status', anonymized: 'Mock identifiers · no bridge credentials', assignedBridgeCannotRemove: 'Assigned bridge retained; active worker assignments stay protected.'
  },
  fa: {
    workspace: 'محیط کاری', overview: 'نمای کلی', workers: 'کارگرها', bridges: 'پل‌ها', performance: 'کارایی', events: 'رویدادها و گزارش‌ها', settings: 'تنظیمات', logs: 'گزارش‌ها', sampleData: 'داده نمونه', failures: 'خطاها',
    allSystemsNominal: 'داشبورد نمونه', prototypeMode: 'حالت نمونه', opsConsole: 'کنسول عملیات', live: 'شبیه‌سازی', mockStream: 'جریان نمونه',
    mockDisclaimer: 'داده‌های نمونه · هیچ فرایند Tor یا API مدیریتی متصل نیست.', viewOverview: 'نمای کلی شبکه', overviewDesc: 'وضعیت کارگرها، سلامت پل‌ها و رویدادهای اخیر.', refreshStatus: 'به‌روزرسانی نمونه', refreshConnections: 'نوسازی اتصال‌ها',
    activeWorkers: 'کارگرهای سرویس‌دهنده', testingWorkers: 'آزمایشگرهای پل', eligibleBridges: 'پل‌های واجد شرایط', medianLatency: 'میانه تأخیر', ready: 'آماده', of: 'از', healthy: 'سالم', testing: 'در حال آزمایش', queued: 'در صف',
    workerPool: 'مجموعه کارگرها', servingSlots: '۴ جایگاه سرویس', testerSlots: '۲ آزمایشگر مستقل', viewAll: 'مشاهده همه', bridgeHealth: 'سلامت موجودی پل', last24h: 'موجودی واجد شرایط', rankDistribution: 'توزیع امتیاز', torConnectivity: 'اتصال Tor', allCircuitsReady: 'همه مدارها برقرارند', xrayRouter: 'مسیریاب Xray', routingActive: 'مسیریابی میان کارگرهای سرویس', resourceUse: 'مصرف منابع', cpu: 'پردازنده', memory: 'حافظه', recentEvents: 'رویدادهای اخیر', seeEventLog: 'مشاهده گزارش رویداد',
    workersTitle: 'کارگرها', workersDesc: 'شش نمونه مستقل Tor · آزمایشگرها ترافیک کاربران را عبور نمی‌دهند.', serving: 'سرویس', tester: 'آزمایشگر', currentBridge: 'پل فعلی', endpoint: 'نشانی', latency: 'تأخیر', bootstrap: 'راه‌اندازی', reliability: 'پایایی', rotation: 'آخرین چرخش', diagnostics: 'جزئیات', refreshWorker: 'نوسازی کارگر', rotateBridge: 'تعویض پل', testCandidate: 'آزمایش پل', queueNext: 'در صف بعدی', pauseTester: 'توقف آزمایشگر', resumeTester: 'ادامه آزمایشگر',
    bridgesTitle: 'موجودی پل‌ها', bridgesDesc: 'رتبه‌بندی نامزدها، بررسی تاریخچه و مدیریت صف انتخاب.', addBridge: 'افزودن پل', searchBridges: 'جست‌وجوی شناسه یا نشانی', allTransports: 'همه انتقال‌ها', allRanks: 'همه رتبه‌ها', sortBy: 'مرتب‌سازی', score: 'امتیاز', lastTested: 'آخرین آزمایش', successRate: 'پایایی', selected: 'انتخاب‌شده', clear: 'پاک‌کردن', testSelected: 'آزمایش انتخاب‌شده‌ها', removeSelected: 'حذف انتخاب‌شده‌ها', selectAll: 'انتخاب پل‌های نمایان',
    bridge: 'پل', transport: 'انتقال', rank: 'رتبه', tests: 'آزمایش‌ها', detail: 'جزئیات', history: 'تاریخچه تأخیر', samples: 'نمونه', avg: 'میانگین', latest: 'آخرین', assigned: 'اختصاص‌یافته', result: 'نتیجه آخر', noBridges: 'پلی با این فیلترها پیدا نشد.', showDetails: 'نمایش جزئیات', hideDetails: 'بستن جزئیات', test: 'آزمایش',
    performanceTitle: 'کارایی', performanceDesc: 'اندازه‌گیری‌های نمونه تأخیر و پایایی مجموعه.', p50: 'میانه', p95: 'صدک ۹۵', successRateLabel: 'موفقیت اتصال', latencyTrend: 'تأخیر کارگرهای سرویس', lastHour: 'یک ساعت اخیر · داده نمونه', byWorker: 'تأخیر بر پایه کارگر', bootstrapSuccess: 'موفقیت راه‌اندازی', probes: 'کاوش‌های اتصال',
    eventsTitle: 'رویدادها و گزارش‌ها', eventsDesc: 'سابقه عملیاتی مدیر، کارگرها و آزمایشگرها.', allSeverity: 'همه سطوح', info: 'اطلاع', warning: 'هشدار', error: 'خطا', time: 'زمان', source: 'منبع', message: 'رویداد', severity: 'شدت', eventCount: 'رویداد', exportLog: 'دریافت گزارش نمونه',
    settingsTitle: 'تنظیمات', settingsDesc: 'فقط کنترل‌های نمونه. مقادیر به پیکربندی CHETOR متصل نیستند.', healthSection: 'پایش سلامت', healthInterval: 'فاصله بررسی سلامت', slowThreshold: 'آستانه تأخیر بالا', failureThreshold: 'آستانه خطا', rotationSection: 'چرخش پل', autoRotation: 'چرخش خودکار', autoRotationDesc: 'پس از رسیدن به آستانه خطا، کارگر تعویض شود.', cooldown: 'زمان انتظار پل', testerSection: 'آزمایشگر پل', testerInterval: 'فاصله آزمایش', testerEnabled: 'آزمایش پس‌زمینه', testerEnabledDesc: 'نامزدهای موجود در صف مشترک آزمایش شوند.', interfaceSection: 'رابط کاربری', language: 'زبان', darkAppearance: 'نمای تیره', saveSettings: 'ذخیره تنظیم نمونه', resetSettings: 'بازنشانی', settingsSaved: 'تنظیم نمونه ذخیره شد.', settingsReset: 'تنظیم نمونه بازنشانی شد.',
    stateHealthy: 'سالم', stateExcellent: 'عالی', stateAcceptable: 'قابل‌قبول', stateSlow: 'کند', stateTesting: 'در حال آزمایش', stateBootstrapping: 'در حال راه‌اندازی', stateQueued: 'در صف', stateRecovering: 'بازیابی', stateDisconnected: 'قطع', statePaused: 'متوقف',
    testPassed: 'آزمایش موفق', testRunning: 'آزمایش در جریان', testQueued: 'آزمایش در صف', scoreRank: 'رتبه امتیاز', endpointDetails: 'جزئیات نشانی', bootstrapReliability: 'پایایی راه‌اندازی', connectivityReliability: 'پایایی اتصال', recentMeasurements: 'اندازه‌گیری‌های اخیر', rotationReason: 'دلیل چرخش', operationComplete: 'عملیات نمونه انجام شد.', refreshQueued: 'نوسازی کارگر شبیه‌سازی شد.', testerPausedToast: 'آزمایشگر متوقف شد.', testerResumedToast: 'آزمایشگر ادامه یافت.', bridgesQueuedToast: 'پل‌های انتخابی به صف نمونه افزوده شدند.', noSelection: 'ابتدا یک پل انتخاب کنید.', selectionCleared: 'انتخاب پاک شد.', prototypeOnly: 'فقط نمونه · تغییرها محلی هستند.', hostName: 'نام میزبان', port: 'درگاه', mode: 'حالت', updated: 'به‌روزرسانی',
    persian: 'فارسی', english: 'English', backToTop: 'بازگشت به بالا', success: 'موفق', warningLabel: 'هشدار', failure: 'خطا', workerRefreshStarted: 'نوسازی Tor آغاز شد', testerStatus: 'وضعیت آزمایشگر', anonymized: 'شناسه نمونه · بدون اطلاعات محرمانه پل', assignedBridgeCannotRemove: 'پل تخصیص‌یافته حفظ شد؛ تخصیص فعال کارگر تغییر نکرد.'
  }
};

Object.assign(i18n.en, {
  managerActivity: 'Manager and worker activity', currentEligible: 'Current eligible inventory', managerContainerSample: 'Manager container · sample',
  withinThreshold: 'Within configured threshold', previousPeriod: 'Previous period', daySample: 'Last 24 hours · sample', testsCompleted: 'Across 83 completed tests',
  latestCheck: 'Latest check', activeCircuits: 'active circuits', servingInstances: 'serving instances', servingTestSlots: '4 serving · 2 isolated testers · SOCKS ports 19060–19065',
  workerProbes: 'Worker probes and automatic health state transitions.', rotationPolicy: 'Rotation policy for serving workers.', sequentialTests: 'Shared sequential candidate testing.',
  primaryAppearance: 'Primary console appearance', latencyMeasurements: 'Illustrative latency measurements', manager: 'Manager', torCircuits: 'Tor circuits',
  redactedExportNotice: 'Redacted sample export · excludes bridge configuration and credentials', importLabel: 'Import bridge candidates', importHint: 'Preview only · entries are never sent or saved. Clear field when finished.', importPreview: 'Validate import preview', importResult: 'Import preview checked · no bridge data saved.', allSources: 'All sources', timeRange: 'Time range', last24Hours: 'Last 24 hours', allTime: 'All time', exportReady: 'Redacted sample log exported.', controlsMock: 'All controls change sample state only.', testThreshold: 'Within configured threshold', hostAvailability: 'No real network endpoints are shown.'
});
Object.assign(i18n.fa, {
  managerActivity: 'فعالیت مدیر و کارگرها', currentEligible: 'موجودی واجد شرایط فعلی', managerContainerSample: 'کانتینر مدیر · نمونه',
  withinThreshold: 'در محدوده آستانه تنظیم‌شده', previousPeriod: 'دوره پیشین', daySample: '۲۴ ساعت اخیر · نمونه', testsCompleted: 'از میان ۸۳ آزمایش تکمیل‌شده',
  latestCheck: 'آخرین بررسی', activeCircuits: 'مدار فعال', servingInstances: 'نمونه سرویس‌دهنده', servingTestSlots: '۴ سرویس‌دهنده · ۲ آزمایشگر مستقل · درگاه‌های SOCKS ۱۹۰۶۰ تا ۱۹۰۶۵',
  workerProbes: 'کاوش کارگرها و گذار خودکار وضعیت سلامت.', rotationPolicy: 'سیاست چرخش کارگرهای سرویس‌دهنده.', sequentialTests: 'آزمایش ترتیبی نامزدها در صف مشترک.',
  primaryAppearance: 'نمای اصلی کنسول', latencyMeasurements: 'اندازه‌گیری‌های نمونه تأخیر', manager: 'مدیر', torCircuits: 'مدارهای Tor',
  redactedExportNotice: 'خروجی نمونه پالایش‌شده · بدون پیکربندی و اطلاعات محرمانه پل', importLabel: 'واردکردن نامزدهای پل', importHint: 'فقط پیش‌نمایش · ورودی ارسال یا ذخیره نمی‌شود. پس از پایان، کادر را پاک کنید.', importPreview: 'اعتبارسنجی پیش‌نمایش', importResult: 'پیش‌نمایش بررسی شد · داده پل ذخیره نشد.', allSources: 'همه منابع', timeRange: 'بازه زمانی', last24Hours: '۲۴ ساعت اخیر', allTime: 'همه زمان‌ها', exportReady: 'گزارش نمونه پالایش‌شده دریافت شد.', controlsMock: 'همه کنترل‌ها فقط داده نمونه را تغییر می‌دهند.', testThreshold: 'در محدوده آستانه تنظیم‌شده', hostAvailability: 'نشانی شبکه واقعی نمایش داده نمی‌شود.'
});

const workerData = [
  { id: 1, role: 'serving', state: 'healthy', bootstrap: 100, bridge: 'obfs4 · 8b3f…71ad', host: 'relay-east.example.net', port: 443, latency: 412, reliability: 99.3, rotation: '2h 14m', failures: 0, circuits: 14, reason: 'Scheduled refresh', history: [510,478,460,445,430,419,412] },
  { id: 2, role: 'serving', state: 'excellent', bootstrap: 100, bridge: 'WebTunnel · d12a…0c42', host: 'edge-north.example.org', port: 8443, latency: 356, reliability: 99.8, rotation: '5h 08m', failures: 0, circuits: 18, reason: 'Manual rotation', history: [440,422,401,395,377,362,356] },
  { id: 3, role: 'serving', state: 'acceptable', bootstrap: 100, bridge: 'obfs4 · 419e…a20f', host: 'relay-west.example.net', port: 443, latency: 884, reliability: 97.6, rotation: '48m', failures: 1, circuits: 9, reason: 'Recovery completed', history: [720,761,830,925,897,890,884] },
  { id: 4, role: 'serving', state: 'healthy', bootstrap: 100, bridge: 'WebTunnel · 2cc7…6b1e', host: 'gateway-south.example.org', port: 443, latency: 621, reliability: 98.8, rotation: '1h 31m', failures: 0, circuits: 11, reason: 'Latency threshold', history: [688,660,649,641,638,626,621] },
  { id: 5, role: 'tester', state: 'testing', bootstrap: 78, bridge: 'obfs4 · 92af…d173', host: 'candidate-05.example.net', port: 443, latency: null, reliability: null, rotation: 'Candidate test', failures: 0, circuits: 0, reason: 'Connectivity probes', history: [] },
  { id: 6, role: 'tester', state: 'queued', bootstrap: 0, bridge: 'Next candidate queued', host: '—', port: null, latency: null, reliability: null, rotation: 'Queue position 2', failures: 0, circuits: 0, reason: 'Waiting for tester slot', history: [] }
];

const bridgeData = [
  { id: 'bridge-01', short: 'obfs4 · 8b3f…71ad', host: 'relay-east.example.net', port: 443, transport: 'obfs4', rank: 'S', score: 94, age: 2, latency: 412, reliability: 99.3, tests: 46, passed: 44, last: '2m ago', result: 'Success', assigned: 'Tor 1', mode: 'obfs4', history: [510,478,460,445,430,419,412], bootstrap: '97.8%', connectivity: '98.1%' },
  { id: 'bridge-02', short: 'WebTunnel · d12a…0c42', host: 'edge-north.example.org', port: 8443, transport: 'WebTunnel', rank: 'A', score: 88, age: 4, latency: 356, reliability: 99.8, tests: 39, passed: 39, last: '4m ago', result: 'Success', assigned: 'Tor 2', mode: 'HTTPS / WebSocket', history: [440,422,401,395,377,362,356], bootstrap: '100%', connectivity: '100%' },
  { id: 'bridge-03', short: 'obfs4 · 419e…a20f', host: 'relay-west.example.net', port: 443, transport: 'obfs4', rank: 'A', score: 84, age: 8, latency: 884, reliability: 97.6, tests: 42, passed: 40, last: '8m ago', result: 'Success', assigned: 'Tor 3', mode: 'obfs4', history: [720,761,830,925,897,890,884], bootstrap: '95.2%', connectivity: '96.4%' },
  { id: 'bridge-04', short: 'WebTunnel · 2cc7…6b1e', host: 'gateway-south.example.org', port: 443, transport: 'WebTunnel', rank: 'B', score: 76, age: 11, latency: 621, reliability: 98.8, tests: 34, passed: 33, last: '11m ago', result: 'Success', assigned: 'Tor 4', mode: 'HTTPS / WebSocket', history: [688,660,649,641,638,626,621], bootstrap: '97.0%', connectivity: '97.1%' },
  { id: 'bridge-05', short: 'obfs4 · 92af…d173', host: 'candidate-05.example.net', port: 443, transport: 'obfs4', rank: 'B', score: 71, age: 18, latency: 938, reliability: 95.1, tests: 28, passed: 26, last: '18m ago', result: 'Testing', assigned: 'Tor 5', mode: 'obfs4', history: [1012,990,972,961,950,944,938], bootstrap: '92.8%', connectivity: '93.0%' },
  { id: 'bridge-06', short: 'WebTunnel · 6a10…93bf', host: 'tunnel-central.example.org', port: 443, transport: 'WebTunnel', rank: 'B', score: 68, age: 26, latency: 1_142, reliability: 93.4, tests: 31, passed: 28, last: '26m ago', result: 'Success', assigned: 'Tor 6', mode: 'HTTPS / WebSocket', history: [1020,1055,1080,1098,1107,1129,1142], bootstrap: '90.3%', connectivity: '91.6%' },
  { id: 'bridge-07', short: 'obfs4 · e301…4c8a', host: 'relay-coast.example.net', port: 9001, transport: 'obfs4', rank: 'C', score: 56, age: 38, latency: 1_460, reliability: 87.5, tests: 24, passed: 21, last: '38m ago', result: 'Slow', assigned: '—', mode: 'obfs4', history: [1260,1310,1380,1412,1430,1450,1460], bootstrap: '87.5%', connectivity: '84.0%' },
  { id: 'bridge-08', short: 'WebTunnel · 3e59…b100', host: 'tunnel-west.example.org', port: 8443, transport: 'WebTunnel', rank: 'C', score: 43, age: 52, latency: 1_670, reliability: 82.1, tests: 19, passed: 16, last: '52m ago', result: 'Slow', assigned: '—', mode: 'HTTPS / WebSocket', history: [1390,1450,1510,1575,1610,1650,1670], bootstrap: '84.2%', connectivity: '78.9%' }
];

const events = [
  { id: 1, level: 'good', key: 'eventRecovered', time: '12:42:18', source: 'Tor 3', text: 'Recovery complete · 2 consecutive healthy checks' },
  { id: 2, level: 'good', key: 'eventTester', time: '12:39:06', source: 'Tester 5', text: 'Connectivity verified · candidate 92af…d173' },
  { id: 3, level: 'warn', key: 'eventSlow', time: '12:31:44', source: 'Tor 3', text: 'Latency elevated · 1,528 ms · recovery started' },
  { id: 4, level: 'good', key: 'eventRotate', time: '12:24:53', source: 'Tor 4', text: 'Worker healthy · bridge assignment updated' },
  { id: 5, level: 'good', key: 'eventScore', time: '12:17:31', source: 'Manager', text: 'Bridge score updated · reliability window refreshed' },
  { id: 6, level: 'warn', key: 'eventBootstrap', time: '12:11:02', source: 'Tester 6', text: 'Bootstrap stalled at 64% · candidate retained' },
  { id: 7, level: 'good', key: 'eventCircuit', time: '12:03:19', source: 'Tor 1', text: 'Circuit established · 14 active circuits' },
  { id: 8, level: 'bad', key: 'eventConnect', time: '11:56:48', source: 'Tor 3', text: 'Probe timeout · failure streak 1 of 3' }
];

const diagnosticLogs = [
  { id: 9002, time: '12:43:02', level: 'good', source: 'Manager', message: { en: 'Heartbeat received · sample stream sequence 208', fa: 'ضربان دریافت شد · توالی نمونه ۲۰۸' } },
  { id: 9001, time: '12:41:37', level: 'warn', source: 'Xray', message: { en: 'leastPing probe exceeded sample threshold · Tor 3 retained', fa: 'کاوش leastPing از آستانه نمونه گذشت · Tor ۳ حفظ شد' } }
];

const eventText = {
  eventRecovered: { en: 'Worker recovered after two healthy checks', fa: 'کارگر پس از دو بررسی سالم بازیابی شد' },
  eventTester: { en: 'Candidate bridge passed connectivity test', fa: 'پل نامزد آزمون اتصال را گذراند' },
  eventSlow: { en: 'Latency exceeded threshold · recovery started', fa: 'تأخیر از آستانه گذشت · بازیابی آغاز شد' },
  eventRotate: { en: 'Worker healthy · bridge assignment updated', fa: 'کارگر سالم · تخصیص پل به‌روز شد' },
  eventScore: { en: 'Bridge score updated · reliability window refreshed', fa: 'امتیاز پل به‌روز شد · پنجره پایایی تازه شد' },
  eventBootstrap: { en: 'Bootstrap stalled at 64% · candidate retained', fa: 'راه‌اندازی روی ۶۴٪ ماند · نامزد حفظ شد' },
  eventCircuit: { en: 'Circuit established · 14 active circuits', fa: 'مدار برقرار شد · ۱۴ مدار فعال' },
  eventConnect: { en: 'Probe timeout · failure streak 1 of 3', fa: 'مهلت کاوش تمام شد · از ۳ خطا، ۱ مورد' }
};

const state = {
  view: 'overview',
  language: 'en',
  selected: new Set(),
  expandedWorkers: new Set(),
  expandedBridges: new Set(),
  bridgeFilter: { query: '', transport: 'all', rank: 'all', sort: 'score' },
  eventFilter: { level: 'all', source: 'all', period: '24h' },
  testerPaused: false,
  settings: { healthInterval: 15, slowThreshold: 1500, failureThreshold: 3, autoRotation: true, cooldown: 1800, testerInterval: 300, backgroundTesting: true }
};

const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];
const t = key => i18n[state.language][key] || i18n.en[key] || key;
const safe = value => String(value ?? '').replace(/[&<>"']/g, ch => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[ch]));
const num = value => new Intl.NumberFormat(state.language === 'fa' ? 'fa-IR' : 'en-US').format(value);
const icon = name => icons[name] || '';
$$('[data-icon]').forEach(el => { el.innerHTML = icon(el.dataset.icon); });
const statusKey = value => ({ healthy: 'stateHealthy', excellent: 'stateExcellent', acceptable: 'stateAcceptable', slow: 'stateSlow', testing: 'stateTesting', bootstrapping: 'stateBootstrapping', queued: 'stateQueued', recovering: 'stateRecovering', disconnected: 'stateDisconnected', paused: 'statePaused' })[value] || value;

function setLanguage(language) {
  state.language = language;
  document.documentElement.lang = language;
  document.documentElement.dir = language === 'fa' ? 'rtl' : 'ltr';
  document.title = `${t(pageInfo[state.view][0])} · CHETOR`;
  $('#menu-toggle').setAttribute('aria-label', language === 'en' ? 'Open navigation' : 'باز کردن ناوبری');
  $('#locale-toggle').innerHTML = language === 'en' ? 'فا <span>فارسی</span>' : 'EN <span>English</span>';
  $('#locale-toggle').setAttribute('aria-label', language === 'en' ? 'Switch language to Persian' : 'تغییر زبان به انگلیسی');
  $$('[data-i18n]').forEach(el => { const key = el.dataset.i18n; if (i18n[language][key]) el.textContent = t(key); });
  render();
}

const pageInfo = { overview: ['viewOverview', 'overviewDesc'], bridges: ['bridgesTitle', 'bridgesDesc'], logs: ['eventsTitle', 'eventsDesc'] };

function navigate(view) {
  if (!pageInfo[view]) return;
  state.view = view;
  $$('.nav-item').forEach(button => {
    const active = button.dataset.view === view;
    button.classList.toggle('active', active);
    if (active) button.setAttribute('aria-current', 'page'); else button.removeAttribute('aria-current');
  });
  $('#current-location').textContent = t(pageInfo[view][0]);
  setSidebarOpen(false);
  render();
  $('#view-root h1').focus({ preventScroll: true });
  window.history.replaceState(null, '', `#${view}`);
}

function heading(titleKey, descKey, actions = '') {
  return `<div class="page-heading"><div><p class="eyebrow">CHETOR / ${safe(t('prototypeMode'))}</p><h1 tabindex="-1">${safe(t(titleKey))}</h1><p>${safe(t(descKey))}</p></div><div class="heading-actions">${actions}</div></div>`;
}

function button(label, action, options = {}) {
  const classes = ['button', options.primary && 'primary', options.subtle && 'subtle', options.danger && 'danger', options.small && 'small'].filter(Boolean).join(' ');
  return `<button type="button" class="${classes}" data-action="${safe(action)}" ${options.disabled ? 'disabled' : ''}>${options.icon ? icon(options.icon) : ''}${safe(label)}</button>`;
}

function metric(labelKey, value, detail, note, tone = '') {
  return `<div class="metric"><div class="metric-label">${safe(t(labelKey))}</div><div class="metric-value">${value}<small>${detail}</small></div><div class="metric-note ${tone}">${note}</div></div>`;
}

function statusBadge(value, mode = '') {
  const className = value === 'healthy' || value === 'excellent' || value === 'acceptable' ? 'status-good' : value === 'slow' || value === 'recovering' || value === 'testing' || value === 'queued' ? 'status-warn' : 'status-bad';
  const symbol = className === 'status-good' ? '✓' : className === 'status-warn' ? '!' : '×';
  return `<span class="status-text ${className}" ${mode ? `title="${safe(mode)}"` : ''}><span class="status-mark" aria-hidden="true">${symbol}</span>${safe(t(statusKey(value)))}</span>`;
}

function renderOverview() {
  const actions = `${button(t('refreshStatus'), 'sync', { icon: 'refresh' })}${button(t('refreshConnections'), 'refresh-all', { icon: 'arrow', primary: true })}`;
  const serving = workerData.filter(worker => worker.role === 'serving');
  const latencies = serving.map(worker => worker.latency).filter(Number.isFinite).sort((a,b) => a-b);
  const median = Math.round((latencies[1] + latencies[2]) / 2);
  const ranks = bridgeData.reduce((sum, bridge) => { sum[bridge.rank] = (sum[bridge.rank] || 0) + 1; return sum; }, {});
  const total = bridgeData.length;
  const workers = workerData.map(worker => {
    const tester = worker.role === 'tester';
    const actions = tester ? button(state.testerPaused ? t('resumeTester') : t('pauseTester'), `toggle-tester:${worker.id}`, { small: true }) : `${button(t('refreshWorker'), `refresh-worker:${worker.id}`, { small: true })}${button(t('rotateBridge'), `rotate-worker:${worker.id}`, { small: true, subtle: true })}`;
    return `<article class="worker-compact ${tester ? 'testing' : ''}"><div class="worker-compact-top"><span class="worker-number">${num(worker.id)}</span><div class="worker-meta"><strong>Tor ${num(worker.id)} <small>${safe(t(tester ? 'tester' : 'serving'))}</small></strong><small>${statusBadge(worker.state)}</small></div><span class="worker-socks" dir="ltr">1906${worker.id}</span></div><div class="worker-compact-bridge" dir="ltr"><span>${safe(worker.bridge)}</span><small>${safe(worker.host)}${worker.port ? `:${num(worker.port)}` : ''}</small></div><div class="worker-compact-progress"><span>${safe(t('bootstrap'))}</span><strong>${num(worker.bootstrap)}%</strong><div class="progress-track" role="progressbar" aria-label="Tor ${worker.id} bootstrap" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${worker.bootstrap}"><span style="width:${worker.bootstrap}%"></span></div></div><div class="worker-compact-bottom"><span>${worker.latency == null ? '—' : `${num(worker.latency)} ms`} <small>${safe(t('latency').toLowerCase())}</small></span><span>${worker.reliability == null ? '—' : `${num(worker.reliability)}%`} <small>${safe(t('reliability').toLowerCase())}</small></span><div class="worker-compact-actions">${actions}</div></div><details class="worker-diagnostics"><summary>${safe(t('diagnostics'))}</summary><div>${safe(t('rotation'))}: ${safe(worker.rotation)} · ${num(worker.failures)} ${safe(t('failures').toLowerCase())}<br>${safe(t('rotationReason'))}: ${safe(worker.reason)} · ${num(worker.circuits)} ${safe(t('activeCircuits'))}</div></details></article>`;
  }).join('');
  const eventItems = events.slice(0, 4).map(eventItem).join('');
  return `${heading('viewOverview','overviewDesc',actions)}<div class="metric-strip" aria-label="Illustrative pool summary">${metric('activeWorkers', num(4), `/ ${num(4)}`, t('healthy'), 'good')}${metric('testingWorkers', num(1), `/ ${num(2)}`, `${num(1)} ${t('testing').toLowerCase()} · ${num(1)} ${t('queued')}`, 'warn')}${metric('eligibleBridges', num(total), '', `${num(ranks.S || 0)} S · ${num(ranks.A || 0)} A · ${num(ranks.B || 0)} B`, 'good')}${metric('medianLatency', `${num(median)}<small>ms</small>`, '', 'Sample measurement · 60 min', 'good')}</div>
  <div class="overview-grid overview-compact-grid"><section class="surface worker-pool-surface"><div class="surface-head"><div><h2>${safe(t('workerPool'))}</h2><small>${safe(t('servingSlots'))} · ${safe(t('testerSlots'))} · ${safe(t('servingTestSlots'))}</small></div><span class="sample-tag">${safe(t('sampleData'))}</span></div><div class="worker-card-grid">${workers}</div></section><div class="overview-column">
  <section class="surface"><div class="surface-head"><h2>${safe(t('bridgeHealth'))}</h2><span class="sample-tag">${num(total)} ${safe(t('eligibleBridges').toLowerCase())}</span></div><div class="surface-body"><div class="inventory-health"><div class="inventory-health-head"><strong>${num(total)} <span>/ ${num(total)}</span></strong><span>${safe(t('rankDistribution'))}</span></div><div class="stacked-meter" role="img" aria-label="Illustrative bridge score distribution"><span style="width:${(ranks.S || 0) / total * 100}%"></span><span class="rank-a" style="width:${(ranks.A || 0) / total * 100}%"></span><span class="rank-b" style="width:${(ranks.B || 0) / total * 100}%"></span><span class="rank-c" style="width:${(ranks.C || 0) / total * 100}%"></span></div><div class="rank-legend"><span>S ${num(ranks.S || 0)}</span><span>A ${num(ranks.A || 0)}</span><span>B ${num(ranks.B || 0)}</span><span>C ${num(ranks.C || 0)}</span></div></div></div></section>
  <section class="surface"><div class="surface-head"><h2>${safe(t('xrayRouter'))}</h2>${statusBadge('healthy')}</div><div class="surface-body compact-services"><div class="service-row"><div class="service-copy"><strong>Tor 1–4 · leastPing</strong><small>${safe(t('routingActive'))} · testers excluded</small></div><span class="service-tail">Xray · sample</span></div><div class="service-row"><div class="service-copy"><strong>${safe(t('resourceUse'))}</strong><small>${safe(t('cpu'))} 7.4% · ${safe(t('memory'))} 186 MiB</small></div><span class="service-tail">sample</span></div></div></section>
  <details class="surface inline-settings"><summary>${safe(t('settingsTitle'))}<small>${safe(t('controlsMock'))}</small></summary><div class="inline-settings-body">${settingRow('healthInterval','healthInterval',state.settings.healthInterval)}${settingRow('slowThreshold','slowThreshold',state.settings.slowThreshold)}${settingRow('failureThreshold','failureThreshold',state.settings.failureThreshold)}${settingRow('autoRotation','autoRotation',state.settings.autoRotation,'switch','autoRotationDesc')}${settingRow('testerInterval','testerInterval',state.settings.testerInterval)}${settingRow('cooldown','cooldown',state.settings.cooldown)}${settingRow('backgroundTesting','backgroundTesting',state.settings.backgroundTesting,'switch','testerEnabledDesc')}<div class="action-row">${button(t('saveSettings'),'save-settings',{small:true,primary:true})}</div></div></details>
  <section class="surface"><div class="surface-head"><div><h2>${safe(t('recentEvents'))}</h2><small>${safe(t('managerActivity'))} · sample</small></div>${button(t('seeEventLog'), 'view:logs', { subtle: true, icon: 'arrow' })}</div><div class="surface-body"><div class="event-list">${eventItems}</div></div></section></div></div>`;
}


function filteredBridges() {
  const query = state.bridgeFilter.query.trim().toLowerCase();
  const rows = bridgeData.filter(bridge => {
    const matchesQuery = !query || `${bridge.short} ${bridge.host} ${bridge.transport}`.toLowerCase().includes(query);
    return matchesQuery && (state.bridgeFilter.transport === 'all' || bridge.transport === state.bridgeFilter.transport) && (state.bridgeFilter.rank === 'all' || bridge.rank === state.bridgeFilter.rank);
  });
  const key = state.bridgeFilter.sort;
  rows.sort((a,b) => key === 'latency' ? a.latency - b.latency : key === 'reliability' ? b.reliability - a.reliability : key === 'last' ? a.age - b.age : b.score - a.score);
  return rows;
}

function bridgeHistory(bridge) {
  const points = bridge.history;
  const min = Math.min(...points), max = Math.max(...points), span = Math.max(1, max - min);
  const polyline = points.map((point,index) => `${8 + index * 14},${24 - ((point - min) / span) * 16}`).join(' ');
  return `<svg class="sparkline" viewBox="0 0 100 28" role="img" aria-label="${safe(t('history'))}: ${points.map(point => `${point} ms`).join(', ')}"><polyline points="${polyline}"></polyline></svg>`;
}

function bridgeDetailRow(bridge) {
  return `<tr class="table-detail-row"><td colspan="10"><div class="table-detail-grid"><div class="detail-block"><small>${safe(t('endpointDetails'))}</small><strong dir="ltr">${safe(bridge.host)}:${num(bridge.port)} · ${safe(bridge.mode)}</strong></div><div class="detail-block"><small>${safe(t('bootstrapReliability'))}</small><strong>${safe(bridge.bootstrap)}</strong></div><div class="detail-block"><small>${safe(t('connectivityReliability'))}</small><strong>${safe(bridge.connectivity)}</strong></div><div class="detail-block"><small>${safe(t('recentMeasurements'))} · ${num(bridge.history.length)}</small>${bridgeHistory(bridge)}</div></div></td></tr>`;
}

function logRecords() {
  const operational = events.map(item => ({ ...item, message: eventText[item.key]?.[state.language] || '[redacted operational record]' }));
  const diagnostics = diagnosticLogs.map(item => ({ ...item, message: item.message[state.language] }));
  return [...operational, ...diagnostics];
}

function filteredLogs() {
  return logRecords().filter(item => {
    const level = state.eventFilter.level === 'all' || item.level === state.eventFilter.level;
    const source = state.eventFilter.source === 'all' || item.source === state.eventFilter.source;
    const hour = Number((item.time.match(/^(\d{1,2})/) || [])[1]);
    const ageHours = (12 - hour + 24) % 24;
    const period = state.eventFilter.period === 'all' || !Number.isFinite(hour) || (state.eventFilter.period === '1h' ? ageHours <= 1 : ageHours <= 24);
    return level && source && period;
  }).sort((a,b) => b.id - a.id);
}

function logRow(item) {
  const level = item.level === 'good' ? 'good' : item.level === 'warn' ? 'warn' : 'bad';
  const label = level === 'good' ? t('success') : level === 'warn' ? t('warningLabel') : t('failure');
  return `<tr data-log-id="${safe(item.id)}"><td dir="ltr">${safe(item.time)}</td><td><span class="severity status-${level}">${safe(label)}</span></td><td>${safe(item.source === 'Manager' ? t('manager') : item.source)}</td><td class="event-main">${safe(item.message || '[redacted operational record]')}</td></tr>`;
}

function renderLogs() {
  const rows = filteredLogs();
  const sources = [...new Set(logRecords().map(item => item.source))].sort();
  return `${heading('eventsTitle','eventsDesc',button(t('exportLog'), 'export-log', { icon: 'download' }))}<div class="log-summary"><span id="log-count" class="log-count">${num(rows.length)}</span>${safe(t('eventCount'))}<span>·</span><span>${safe(t('redactedExportNotice'))}</span></div><div class="toolbar log-toolbar"><select id="event-filter" class="control" aria-label="${safe(t('severity'))}"><option value="all">${safe(t('allSeverity'))}</option><option value="good">${safe(t('success'))}</option><option value="warn">${safe(t('warningLabel'))}</option><option value="bad">${safe(t('failure'))}</option></select><select id="source-filter" class="control" aria-label="${safe(t('source'))}"><option value="all">${safe(t('allSources'))}</option>${sources.map(source => `<option value="${safe(source)}">${safe(source === 'Manager' ? t('manager') : source)}</option>`).join('')}</select><select id="time-filter" class="control" aria-label="${safe(t('timeRange'))}"><option value="1h">${safe(t('lastHour'))}</option><option value="24h">${safe(t('last24Hours'))}</option><option value="all">${safe(t('allTime'))}</option></select></div><section class="table-shell" role="region" tabindex="0" aria-label="${safe(t('eventsTitle'))}"><table class="data-table events-table"><thead><tr><th scope="col">${safe(t('time'))}</th><th scope="col">${safe(t('severity'))}</th><th scope="col">${safe(t('source'))}</th><th scope="col">${safe(t('message'))}</th></tr></thead><tbody id="log-rows">${rows.map(logRow).join('') || `<tr><td colspan="4" class="empty-state">${safe(t('noBridges'))}</td></tr>`}</tbody></table></section>`;
}

function updateLogRows() {
  const body = $('#log-rows');
  if (!body) return;
  const rows = filteredLogs();
  body.innerHTML = rows.map(logRow).join('') || `<tr><td colspan="4" class="empty-state">${safe(t('noBridges'))}</td></tr>`;
  $('#log-count').textContent = num(rows.length);
}

function renderBridges() {
  const actions = button(t('addBridge'), 'add-bridge', { primary: true, icon: 'plus' });
  const rows = filteredBridges();
  const visibleIds = new Set(bridgeData.map(bridge => bridge.id));
  for (const id of state.selected) if (!visibleIds.has(id)) state.selected.delete(id);
  const rowsHtml = rows.map(bridge => {
    const selected = state.selected.has(bridge.id);
    const expanded = state.expandedBridges.has(bridge.id);
    const rankClass = ['C','F'].includes(bridge.rank) ? bridge.rank.toLowerCase() : '';
    const detail = expanded ? bridgeDetailRow(bridge) : '';
    return `<tr class="${selected ? 'selected' : ''}" data-bridge-row="${bridge.id}"><td class="select-cell"><input class="bridge-check" type="checkbox" data-select-bridge="${bridge.id}" aria-label="${safe(t('bridge'))} ${safe(bridge.short)}" ${selected ? 'checked' : ''}></td><td><span class="bridge-id" dir="ltr">${safe(bridge.short)}</span></td><td><span class="bridge-host" dir="ltr">${safe(bridge.host)}:${num(bridge.port)}</span></td><td><span class="transport-label">${safe(bridge.transport)}</span></td><td><span class="rank-badge ${rankClass}">${bridge.rank}</span><span class="latency-main">${num(bridge.score)}</span></td><td><span class="latency-main">${num(bridge.latency)} ms</span><span class="latency-sub">${safe(t('avg'))} · 7 ${safe(t('samples'))}</span></td><td><div class="reliability-line"><span>${num(bridge.reliability)}%</span><span class="tiny-track" aria-hidden="true"><span style="width:${bridge.reliability}%"></span></span></div><span class="latency-sub">${num(bridge.passed)} / ${num(bridge.tests)} ${safe(t('tests'))}</span></td><td><span class="latency-main">${safe(bridge.last)}</span><span class="latency-sub">${safe(bridge.result)}</span></td><td><span class="latency-main">${safe(bridge.assigned)}</span></td><td><button class="icon-button" type="button" data-action="expand-bridge:${bridge.id}" aria-label="${safe(expanded ? t('hideDetails') : t('showDetails'))}" aria-expanded="${expanded}" title="${safe(expanded ? t('hideDetails') : t('showDetails'))}">${icon('chevron')}</button></td></tr>${detail}`;
  }).join('');
  const selectedCount = state.selected.size;
  return `${heading('bridgesTitle','bridgesDesc',actions)}<details class="surface bridge-import" id="bridge-import"><summary>${safe(t('importLabel'))}</summary><div class="bridge-import-body"><p>${safe(t('importHint'))}</p><label for="bridge-import-input">${safe(t('importLabel'))}</label><textarea id="bridge-import-input" rows="3" autocomplete="off" spellcheck="false" placeholder="obfs4 &lt;redacted bridge line&gt;
webtunnel &lt;redacted bridge line&gt;"></textarea>${button(t('importPreview'),'validate-import',{small:true,primary:true})}</div></details><div class="toolbar"><label class="search-field">${icon('search')}<input id="bridge-search" type="search" value="${safe(state.bridgeFilter.query)}" placeholder="${safe(t('searchBridges'))}" aria-label="${safe(t('searchBridges'))}"></label><select id="transport-filter" class="control" aria-label="${safe(t('transport'))}"><option value="all">${safe(t('allTransports'))}</option><option value="obfs4">obfs4</option><option value="WebTunnel">WebTunnel</option></select><select id="rank-filter" class="control" aria-label="${safe(t('rank'))}"><option value="all">${safe(t('allRanks'))}</option>${['S','A','B','C','F'].map(rank => `<option>${rank}</option>`).join('')}</select><select id="bridge-sort" class="control" aria-label="${safe(t('sortBy'))}"><option value="score">${safe(t('score'))}</option><option value="latency">${safe(t('latency'))}</option><option value="reliability">${safe(t('successRate'))}</option><option value="last">${safe(t('lastTested'))}</option></select><span class="minor" style="margin-inline-start:auto;color:var(--muted);font-size:9px">${safe(t('anonymized'))}</span></div><section class="table-shell" role="region" tabindex="0" aria-label="${safe(t('bridgesTitle'))}"><table class="data-table"><thead><tr><th scope="col" class="select-cell"><input id="select-visible" class="bridge-check" type="checkbox" aria-label="${safe(t('selectAll'))}"></th><th scope="col">${safe(t('bridge'))}</th><th scope="col">${safe(t('endpoint'))}</th><th scope="col">${safe(t('transport'))}</th><th scope="col">${safe(t('rank'))} / ${safe(t('score'))}</th><th scope="col">${safe(t('latency'))}</th><th scope="col">${safe(t('reliability'))}</th><th scope="col">${safe(t('lastTested'))}</th><th scope="col">${safe(t('assigned'))}</th><th scope="col"></th></tr></thead><tbody>${rowsHtml || `<tr><td colspan="10" class="empty-state">${safe(t('noBridges'))}</td></tr>`}</tbody></table><div class="selected-toolbar"><strong>${num(selectedCount)} ${safe(t('selected'))}</strong><div class="bulk-actions">${button(t('clear'), 'clear-selection', { small: true, disabled: selectedCount === 0 })}${button(t('testSelected'), 'test-selected', { small: true, disabled: selectedCount === 0 })}${button(t('removeSelected'), 'remove-selected', { small: true, danger: true, disabled: selectedCount === 0 })}</div></div></section><p class="toolbar-note" style="color:var(--muted);font-size:9px;margin-top:9px">${safe(t('prototypeOnly'))}</p>`;
}


function appendLogEntry(item) {
  const body = $('#log-rows');
  if (!body || !filteredLogs().some(entry => entry.id === item.id)) return;
  body.querySelector('.empty-state')?.closest('tr')?.remove();
  body.insertAdjacentHTML('afterbegin', logRow(item));
  $('#log-count').textContent = num(filteredLogs().length);
}

function settingRow(label, name, value, type = 'number', detail = '') {
  if (type === 'switch') return `<div class="toggle-row"><div class="toggle-copy"><strong>${safe(t(label))}</strong><small>${safe(t(detail))}</small></div><input class="switch" type="checkbox" data-setting="${name}" ${value ? 'checked' : ''} aria-label="${safe(t(label))}"></div>`;
  return `<div class="form-row"><label for="setting-${name}">${safe(t(label))}</label><input id="setting-${name}" type="number" data-setting="${name}" value="${value}" min="1" max="86400"></div>`;
}


function eventItem(event) {
  const level = event.level === 'good' ? 'good' : event.level === 'warn' ? 'warn' : 'bad';
  const source = event.source === 'Manager' ? t('manager') : event.source;
  return `<div class="event-item"><span class="event-glyph ${level}" aria-hidden="true">${level === 'good' ? '✓' : level === 'warn' ? '!' : '×'}</span><div class="event-copy"><strong>${safe(eventText[event.key][state.language])}</strong><small>${safe(source)}</small></div><time class="event-time" dir="ltr">${safe(event.time)}</time></div>`;
}

function render() {
  const view = state.view;
  const templates = { overview: renderOverview, bridges: renderBridges, logs: renderLogs };
  $('#view-root').innerHTML = templates[view]();
  $('#current-location').textContent = t(pageInfo[view][0]);
  bindViewControls();
}

function bindViewControls() {
  const search = $('#bridge-search');
  if (search) search.addEventListener('input', event => { state.bridgeFilter.query = event.target.value; const start = event.target.selectionStart; render(); const next = $('#bridge-search'); next.focus(); next.setSelectionRange(start,start); });
  const transport = $('#transport-filter');
  if (transport) { transport.value = state.bridgeFilter.transport; transport.addEventListener('change', event => { state.bridgeFilter.transport = event.target.value; render(); }); }
  const rank = $('#rank-filter');
  if (rank) { rank.value = state.bridgeFilter.rank; rank.addEventListener('change', event => { state.bridgeFilter.rank = event.target.value; render(); }); }
  const sort = $('#bridge-sort');
  if (sort) { sort.value = state.bridgeFilter.sort; sort.addEventListener('change', event => { state.bridgeFilter.sort = event.target.value; render(); }); }
  const eventFilter = $('#event-filter');
  if (eventFilter) { eventFilter.value = state.eventFilter.level; eventFilter.addEventListener('change', event => { state.eventFilter.level = event.target.value; updateLogRows(); }); }
  const sourceFilter = $('#source-filter');
  if (sourceFilter) { sourceFilter.value = state.eventFilter.source; sourceFilter.addEventListener('change', event => { state.eventFilter.source = event.target.value; updateLogRows(); }); }
  const timeFilter = $('#time-filter');
  if (timeFilter) { timeFilter.value = state.eventFilter.period; timeFilter.addEventListener('change', event => { state.eventFilter.period = event.target.value; updateLogRows(); }); }
  const all = $('#select-visible');
  if (all) { const visible = filteredBridges(); const selectedVisible = visible.filter(bridge => state.selected.has(bridge.id)).length; all.checked = visible.length > 0 && selectedVisible === visible.length; all.indeterminate = selectedVisible > 0 && selectedVisible < visible.length; }
  if (all) all.addEventListener('change', () => { filteredBridges().forEach(bridge => all.checked ? state.selected.add(bridge.id) : state.selected.delete(bridge.id)); render(); });
  $$('[data-select-bridge]').forEach(input => input.addEventListener('change', () => { if (input.checked) state.selected.add(input.dataset.selectBridge); else state.selected.delete(input.dataset.selectBridge); render(); }));
  $$('[data-setting]').forEach(input => input.addEventListener('change', () => { state.settings[input.dataset.setting] = input.type === 'checkbox' ? input.checked : Number(input.value); }));
  const language = $('#settings-language');
  if (language) { language.value = state.language; language.addEventListener('change', () => setLanguage(language.value)); }
}

function toast(message, tone = '') {
  const item = document.createElement('div');
  item.className = `toast ${tone}`;
  item.textContent = message;
  $('#toast-region').append(item);
  window.setTimeout(() => item.remove(), 3200);
}

function handleAction(action) {
  if (action.startsWith('view:')) return navigate(action.split(':')[1]);
  if (action === 'sync') { workerData[0].latency = 408; bridgeData[0].latency = 408; render(); return toast(t('operationComplete')); }
  if (action === 'refresh-all') { workerData.slice(0,4).forEach(worker => { worker.state = 'healthy'; worker.bootstrap = 100; }); render(); return toast(t('refreshQueued')); }
  if (action.startsWith('refresh-worker:') || action.startsWith('rotate-worker:')) { const id = Number(action.split(':')[1]); const worker = workerData.find(item => item.id === id); if (worker) { worker.state = 'recovering'; worker.bootstrap = 100; worker.rotation = 'Just now'; window.setTimeout(() => { worker.state = 'healthy'; render(); }, 850); } render(); return toast(`${t('workerRefreshStarted')} ${num(id)}.`); }

  if (action.startsWith('expand-bridge:')) { const id = action.split(':')[1]; state.expandedBridges.has(id) ? state.expandedBridges.delete(id) : state.expandedBridges.add(id); return render(); }
  if (action.startsWith('toggle-tester:')) { state.testerPaused = !state.testerPaused; toast(t(state.testerPaused ? 'testerPausedToast' : 'testerResumedToast')); return render(); }
  if (action === 'clear-selection') { state.selected.clear(); render(); return toast(t('selectionCleared')); }
  if (action === 'test-selected') { if (!state.selected.size) return toast(t('noSelection'),'warn'); toast(`${num(state.selected.size)} ${t('bridgesQueuedToast')}`); const item = { id: Date.now(), level: 'good', key: 'eventTester', time: new Date().toLocaleTimeString(state.language === 'fa' ? 'fa-IR' : 'en-US'), source: 'Manager', text: '' }; events.unshift(item); appendLogEntry(item); return; }
  if (action === 'remove-selected') { if (!state.selected.size) return toast(t('noSelection'),'warn'); const ids = new Set([...state.selected].filter(id => bridgeData.find(bridge => bridge.id === id)?.assigned === '—')); let removed = 0; for (let index = bridgeData.length - 1; index >= 0; index--) if (ids.has(bridgeData[index].id)) { state.selected.delete(bridgeData[index].id); bridgeData.splice(index,1); removed++; } render(); return toast(removed ? `${num(removed)} ${t('operationComplete')}` : t('assignedBridgeCannotRemove'),'warn'); }
  if (action === 'add-bridge') { const panel = $('#bridge-import'); panel.open = true; $('#bridge-import-input').focus(); return; }
  if (action === 'validate-import') { const input = $('#bridge-import-input'); const lines = input.value.split(/\r?\n/).map(line => line.trim()).filter(Boolean); const valid = lines.filter(line => /^(Bridge\s+)?(obfs4|webtunnel)\s+\S+/i.test(line)).length; input.value = ''; return toast(`${t('importResult')} ${num(valid)} / ${num(lines.length)}`); }
  if (action === 'save-settings') { $$('[data-setting]').forEach(input => { state.settings[input.dataset.setting] = input.type === 'checkbox' ? input.checked : Number(input.value); }); return toast(t('settingsSaved')); }
  if (action === 'reset-settings') { state.settings = { healthInterval: 15, slowThreshold: 1500, failureThreshold: 3, autoRotation: true, cooldown: 1800, testerInterval: 300, backgroundTesting: true }; render(); return toast(t('settingsReset')); }
  if (action === 'export-log') { const payload = filteredLogs().map(item => ({ time: item.time, severity: item.level, source: item.source, message: item.message || '[redacted]' })); const blob = new Blob([JSON.stringify({ note: t('redactedExportNotice'), entries: payload }, null, 2)], { type: 'application/json' }); const url = URL.createObjectURL(blob); const link = document.createElement('a'); link.href = url; link.download = 'chetor-sample-redacted-log.json'; link.click(); window.setTimeout(() => URL.revokeObjectURL(url), 0); return toast(t('exportReady')); }
  toast(t('operationComplete'));
}

document.addEventListener('click', event => {
  const action = event.target.closest('[data-action]');
  if (action) handleAction(action.dataset.action);
});

$('#navigation').addEventListener('click', event => {
  const item = event.target.closest('[data-view]');
  if (item) navigate(item.dataset.view);
});
$('#locale-toggle').addEventListener('click', () => setLanguage(state.language === 'en' ? 'fa' : 'en'));
$('#menu-toggle').addEventListener('click', () => {
  setSidebarOpen(!$('#sidebar').classList.contains('open'));
});
$('#mobile-scrim').addEventListener('click', () => setSidebarOpen(false));
document.addEventListener('keydown', event => { if (event.key === 'Escape' && $('#sidebar').classList.contains('open')) { setSidebarOpen(false); $('#menu-toggle').focus(); } });
function setSidebarOpen(open) { const sidebar = $('#sidebar'); sidebar.classList.toggle('open', open); const mobile = window.matchMedia('(max-width: 600px)').matches; sidebar.inert = mobile && !open; $('#mobile-scrim').hidden = !mobile || !open; $('#menu-toggle').setAttribute('aria-expanded', String(mobile && open)); }
window.addEventListener('resize', () => setSidebarOpen(false));
setSidebarOpen(false);

const initialView = window.location.hash.slice(1);
if (pageInfo[initialView]) state.view = initialView;
navigate(state.view);
