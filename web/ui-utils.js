(function (root, factory) {
  const api = factory();
  if (typeof module === 'object' && module.exports) module.exports = api;
  root.ChetorUiUtils = api;
})(globalThis, function () {
  function validateSettings(raw) {
    const numeric = [
      ['health_check_seconds', 5, 3600], ['failure_threshold', 1, 20],
      ['slow_latency_ms', 100, 60000], ['excellent_latency_ms', 100, 60000],
      ['slow_checks_threshold', 1, 10], ['recovery_success_checks', 1, 10],
      ['bootstrap_timeout_seconds', 30, 3600], ['tester_interval_seconds', 5, 86400],
      ['bridge_cooldown_seconds', 0, 86400],
      ['auto_remove_min_tests', 3, 100], ['auto_remove_below_score', 0, 100]
    ];
    const values = {};
    for (const [key, min, max] of numeric) {
      if (raw[key] == null || String(raw[key]).trim() === '') return { ok: false, error: `${key} is required` };
      const value = Number(raw[key]);
      if (!Number.isInteger(value) || value < min || value > max) {
        return { ok: false, error: `${key} must be an integer from ${min} to ${max}` };
      }
      values[key] = value;
    }
    if (values.excellent_latency_ms > values.slow_latency_ms) {
      return { ok: false, error: 'excellent_latency_ms must not exceed slow_latency_ms' };
    }
    if (raw.selection_strategy !== 'leastPing' && raw.selection_strategy !== 'leastLoad') {
      return { ok: false, error: 'selection_strategy is unsupported' };
    }
    for (const key of ['auto_remove_low_score', 'automatic_rotation']) {
      if (typeof raw[key] !== 'boolean') return { ok: false, error: `${key} must be boolean` };
      values[key] = raw[key];
    }
    values.selection_strategy = raw.selection_strategy;
    return { ok: true, values };
  }

  function redactLogText(value) {
    return String(value ?? '')
      .replace(/\bBearer\s+\S+/gi, 'Bearer [redacted]')
      .replace(/(?:Bridge\s+)?(?:obfs4|webtunnel)\s+[^\r\n]+/gi, '[bridge configuration redacted]')
      .replace(/\b[0-9a-f]{8}-[0-9a-f-]{27,}\b/gi, '[identifier redacted]');
  }

  function filterBridges(items, options = {}) {
    const query = String(options.query || '').trim().toLowerCase();
    const result = items.filter(item => {
      const text = `${item.short_id || ''} ${item.endpoint_host || ''} ${item.webtunnel_host || ''} ${item.type || ''}`.toLowerCase();
      return (!query || text.includes(query))
        && (options.transport === 'all' || !options.transport || item.type === options.transport)
        && (options.rank === 'all' || !options.rank || item.rank === options.rank);
    });
    const key = options.sort || 'rank';
    return result.sort((a, b) => {
      if (key === 'latency') return (a.avg_latency_ms ?? Infinity) - (b.avg_latency_ms ?? Infinity);
      if (key === 'reliability') {
        const rate = item => item.successes / Math.max(1, item.successes + item.connection_failures + item.bootstrap_failures);
        return rate(b) - rate(a);
      }
      if (key === 'last_test') return (b.last_test || 0) - (a.last_test || 0);
      return b.score - a.score;
    });
  }

  return { validateSettings, redactLogText, filterBridges };
});
