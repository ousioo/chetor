const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const utils = require('../web/ui-utils.js');

test('settings validation enforces backend bounds and cross-field constraints', () => {
  const settings = {
    health_check_seconds: '15', failure_threshold: '3', slow_latency_ms: '1500', excellent_latency_ms: '1000',
    slow_checks_threshold: '3', recovery_success_checks: '2', bootstrap_timeout_seconds: '300',
    tester_interval_seconds: '5', bridge_cooldown_seconds: '1800', auto_remove_min_tests: '5', auto_remove_below_score: '40',
    auto_remove_low_score: true, automatic_rotation: true, selection_strategy: 'leastPing'
  };
  assert.equal(utils.validateSettings(settings).ok, true);
  assert.equal(utils.validateSettings({ ...settings, failure_threshold: '0' }).ok, false);
  assert.equal(utils.validateSettings({ ...settings, bridge_cooldown_seconds: '' }).ok, false);
  assert.equal(utils.validateSettings({ ...settings, excellent_latency_ms: '2000' }).ok, false);
  assert.equal(utils.validateSettings({ ...settings, selection_strategy: 'fastest' }).ok, false);
});

test('bridge search, filters, ranking, and stable IDs use backend records', () => {
  const records = [
    { id: 'a', short_id: 'obfs4 · abcd…1234', endpoint_host: 'a.example', type: 'obfs4', rank: 'B', score: 72, avg_latency_ms: 400, successes: 8, last_test: 20 },
    { id: 'b', short_id: 'WebTunnel · bcde…2345', endpoint_host: 'edge.example', webtunnel_host: 'edge.example', type: 'webtunnel', rank: 'A', score: 88, avg_latency_ms: 700, successes: 9, last_test: 10 }
  ];
  assert.deepEqual(utils.filterBridges(records, { transport: 'all', rank: 'all', sort: 'rank' }).map(item => item.id), ['b', 'a']);
  assert.deepEqual(utils.filterBridges(records, { query: 'edge', transport: 'webtunnel', rank: 'A' }).map(item => item.id), ['b']);
  assert.deepEqual(utils.filterBridges(records, { sort: 'latency' }).map(item => item.id), ['a', 'b']);
});

test('redacted log export hides credentials, bridge lines, and token values', () => {
  const message = 'Authorization Bearer secret obfs4 relay.example:443 cert=private iat-mode=0';
  const redacted = utils.redactLogText(message);
  assert.equal(redacted.includes('secret'), false);
  assert.equal(redacted.includes('relay.example'), false);
  assert.equal(redacted.includes('cert=private'), false);
  assert.match(redacted, /redacted/);
});

test('frontend sends SSE authentication in headers and never embeds tokens in URLs/storage', () => {
  const app = fs.readFileSync(path.join(__dirname, '../web/app.js'), 'utf8');
  assert.match(app, /const headers = \{ Accept: 'text\/event-stream' \}; if \(state\.token\) headers\.Authorization = `Bearer \$\{state\.token\}`/);
  assert.match(app, /fetch\('\/api\/events', \{ headers, signal: controller\.signal/);
  assert.doesNotMatch(app, /localStorage|sessionStorage|\?token=/);
  assert.match(app, /event\.event === 'sync'/);
});

test('four authenticated pages expose bilingual direction switching and preserve live auth flow', () => {
  const shell = fs.readFileSync(path.join(__dirname, '../web/index.html'), 'utf8');
  const app = fs.readFileSync(path.join(__dirname, '../web/app.js'), 'utf8');
  const views = [...shell.matchAll(/data-view="([^"]+)"/g)].map(match => match[1]);
  assert.deepEqual(views, ['overview', 'bridges', 'logs', 'settings']);
  assert.match(app, /dir = language === 'fa' \? 'rtl' : 'ltr'/);
  assert.match(app, /settingsTitle: 'تنظیمات برنامه'/);
  assert.match(app, /logs: 'گزارش‌ها'/);
  assert.match(app, /event\.event === 'sync'/);
  assert.match(app, /state\.streamId = data\.stream_id; state\.revision = data\.revision/);
});

test('all visible management API calls exist in the Rust router', () => {
  const app = fs.readFileSync(path.join(__dirname, '../web/app.js'), 'utf8');
  const router = fs.readFileSync(path.join(__dirname, '../src/api.rs'), 'utf8');
  for (const endpoint of ['/api/login','/api/status','/api/events','/api/refresh','/api/rotate','/api/tester-toggle','/api/test-all','/api/test-selected','/api/test','/api/bridges','/api/remove','/api/recover','/api/settings']) {
    assert.ok(app.includes(endpoint), `frontend should call ${endpoint}`);
    assert.ok(router.includes(endpoint), `router should support ${endpoint}`);
  }
});

test('empty inventory setup flow uses authenticated initialization and explicit final-removal confirmation', () => {
  const app = fs.readFileSync(path.join(__dirname, '../web/app.js'), 'utf8');
  const router = fs.readFileSync(path.join(__dirname, '../src/api.rs'), 'utf8');
  assert.match(app, /data\.pool_state === 'ready'/);
  assert.match(app, /data\.pool_state === 'running'/);
  assert.match(app, /data-action="initialize-pool"/);
  assert.match(app, /post\('\/api\/initialize'/);
  assert.match(app, /window\.confirm\(t\('confirmEmptyInventory'\)\)/);
  assert.match(router, /"POST", "\/api\/initialize"/);
  assert.match(router, /"POST", "\/api\/remove-confirmed"/);
});

test('development token-free mode opens Overview and remains opt-in and loopback-gated', () => {
  const shell = fs.readFileSync(path.join(__dirname, '../web/index.html'), 'utf8');
  const css = fs.readFileSync(path.join(__dirname, '../web/app.css'), 'utf8');
  const router = fs.readFileSync(path.join(__dirname, '../src/api.rs'), 'utf8');
  assert.match(shell, /ChetorAuthenticationRequired = __CHETOR_AUTH_REQUIRED__/);
  assert.match(shell, /classList\.add\('authless-dev'\)/);
  assert.match(css, /authless-dev #login \{ display: none !important; \}/);
  assert.match(css, /authless-dev #app \{ display: block !important; \}/);
  assert.match(router, /option\.eq_ignore_ascii_case\("false"\)/);
  assert.match(router, /environment\.eq_ignore_ascii_case\("development"\)/);
  assert.match(router, /CHETOR_DEV_CONTAINER_AUTHLESS/);
  assert.match(router, /addr == "0\.0\.0\.0:28780"/);
  assert.match(router, /socket\.ip\(\)\.is_loopback\(\)/);
  assert.match(router, /development_request_allowed/);
  assert.doesNotMatch(router, /CHETOR_DEV_AUTH_BYPASS/);
  assert.doesNotMatch(shell, /localStorage|sessionStorage/);
});

