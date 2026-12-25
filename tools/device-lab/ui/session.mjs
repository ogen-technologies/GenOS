// Physical guidance follows the current transaction, never an old unplug line.
export function sessionPhase(state, now = Date.now()) {
  const busy = Boolean(state.job?.running);
  const offline = ['campaign-create','campaign-refresh','campaign-prepare','campaign-reconcile'].includes(state.job?.action);
  const collecting = ['inventory','campaign-collect'].includes(state.job?.action);
  const progress = state.job?.owner_progress;
  // Legacy sessions retain their previous display. Durable jobs never infer a
  // physical instruction from diagnostic text or an earlier process's log.
  const joined = state.job?.durable ? '' : (state.job?.lines || []).join('\n');
  const returning = ['probe-boot-return', 'probe-normal-boot'].includes(state.job?.action)
    || progress?.operator_action === 'unplug-fastboot' || joined.includes('reconnect when FASTBOOT');
  const restoring = busy && !offline && !collecting && ['restoring', 'fastboot_return_observed', 'retained_sram_collected']
    .some(marker => progress?.phase === marker || progress?.phase?.startsWith('restoring') || joined.includes(marker));
  const measuring = busy && !offline && !collecting && !restoring &&
    (['unplug-fastboot','unplug-stock'].includes(progress?.operator_action) || joined.includes('UNPLUG_USB_NOW'));
  const requested = Date.parse(progress?.requested_at || state.pending_restorations?.[0]?.requested_at || '');
  const waiting = measuring && Number.isFinite(requested) && now - requested > 60000;
  let guidance = 'idle';
  if (state.job?.durable && state.job.phase === 'needs-reconciliation' && !busy) guidance = 'restore-pending';
  else if (state.pending_restorations?.length && !busy) guidance = 'restore-pending';
  else if (busy && offline) guidance = 'offline';
  else if (busy && collecting) guidance = 'collect';
  else if (restoring) guidance = 'restore';
  else if (waiting) guidance = returning ? 'await-fastboot' : 'await-stock';
  else if (measuring) guidance = returning ? 'unplug-fastboot'
    : state.job.action.startsWith('probe-') ? 'unplug-automatic'
    : state.job.action.startsWith('verify-') ? 'unplug-verify' : 'unplug-calibration';
  else if (busy) guidance = 'prepare';
  return { busy, measuring, restoring, guidance };
}
