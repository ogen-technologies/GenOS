import assert from 'node:assert/strict';
import test from 'node:test';
import { sessionPhase } from './ui/session.mjs';
import { dossierView } from './ui/dossier.mjs';
const start = Date.parse('2026-11-08T00:00:00Z');
test('durable guidance requires an explicit owner action and ignores diagnostic prose', () => {
  const value={job:{durable:true,running:true,action:'probe-boot-return',lines:['UNPLUG_USB_NOW'],
    owner_progress:{phase:'recovery_requested'}}};
  assert.equal(sessionPhase(value,start).guidance,'prepare');
  value.job.owner_progress.operator_action='unplug-fastboot';
  assert.equal(sessionPhase(value,start).guidance,'unplug-fastboot');
  value.job.owner_progress.phase='restoring_boot';
  assert.equal(sessionPhase(value,start).guidance,'restore');
});
function state(action, lines) {
  return { job: { action, running: true, lines }, usb_visible: false,
    pending_restorations: [{ requested_at: new Date(start).toISOString() }] };
}
test('restoration always removes unplug guidance, even after a long USB wait', () => {
  for (const marker of ['restoring_boot', 'fastboot_return_observed', 'retained_sram_collected']) {
    const phase = sessionPhase(state('probe-normal-boot', ['UNPLUG_USB_NOW', marker]), start + 120000);
    assert.equal(phase.guidance, 'restore');
    assert.equal(phase.measuring, false);
  }
});
test('return trials reconnect at Fastboot; storage trials wait for the stock home', () => {
  for (const action of ['probe-boot-return', 'probe-normal-boot']) {
    const value = state(action, ['UNPLUG_USB_NOW']);
    assert.equal(sessionPhase(value, start + 1000).guidance, 'unplug-fastboot');
    assert.equal(sessionPhase(value, start + 70000).guidance, 'await-fastboot');
  }
  const value = state('probe-storage-volume', ['UNPLUG_USB_NOW']);
  assert.equal(sessionPhase(value, start + 1000).guidance, 'unplug-automatic');
  assert.equal(sessionPhase(value, start + 70000).guidance, 'await-stock');
});
test('an interrupted transaction keeps restoration guidance when its worker exits', () => {
  const value = state('probe-normal-boot', ['UNPLUG_USB_NOW']);value.job.running = false;
  assert.equal(sessionPhase(value, start + 70000).guidance, 'restore-pending');
});
test('offline campaign jobs never request disconnection or claim calibration', () => {
  for (const action of ['campaign-create','campaign-refresh','campaign-prepare','campaign-reconcile']) {
    assert.equal(sessionPhase(state(action, ['UNPLUG_USB_NOW']), start).guidance, 'offline');
  }
  assert.equal(sessionPhase(state('campaign-collect', []), start).guidance, 'collect');
});
test('an uncertain attempt prevents another preparation and exposes reconciliation', () => {
  const input = {dossier_available: true, campaign: {candidate: {}, next_actions: [{id: 'reconcile'}],
    measurements: [{title: 'DMA', status: 'observed-pass'}]}};
  const view = dossierView(input);
  assert.equal(view.prepare, false); assert.equal(view.reconcile, true);
  assert.equal(view.create, false);
  assert.match(view.measurements[0], /image de diagnostic/);
  input.dossier_error = 'Corrupted input';
  assert.equal(dossierView(input).reconcile, false);
});
