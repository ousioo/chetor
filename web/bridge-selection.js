(function (root, factory) {
  const selection = factory();
  if (typeof module === 'object' && module.exports) module.exports = selection;
  root.ChetorBridgeSelection = selection;
})(globalThis, function () {
  function reconcile(selected, currentIds) {
    const current = new Set(currentIds);
    for (const id of selected) {
      if (!current.has(id)) selected.delete(id);
    }
    return selected;
  }

  function set(selected, id, checked) {
    if (checked) selected.add(id);
    else selected.delete(id);
    return selected;
  }

  function clear(selected) {
    selected.clear();
    return selected;
  }

  function ids(selected) {
    return [...selected];
  }

  return { reconcile, set, clear, ids };
});
