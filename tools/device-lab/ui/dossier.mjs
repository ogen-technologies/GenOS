// Snapshot projection only. A diagnostic success never grants installation.
const actions = {
  reconcile: 'Réconcilier la dernière opération avant toute reprise.',
  'restore-reserved-image': 'Terminer la restauration déjà enregistrée.',
  collect: 'Collecter l’inventaire complet de cette unité.',
  'review-identity': 'Examiner les identités contradictoires avant un essai.',
  prepare: 'Valider les entrées exactes et archiver l’image.',
  'finish-maintenance': 'Terminer le retour du système de référence.',
  native: 'Diagnostic prêt à être qualifié : lancement explicite depuis le terminal.',
  'implement-or-prepare-bsp': 'Préparer un pilote et une image pour cette carte.'
};
const states = {
  'observed-pass': 'Réussi sur l’image de diagnostic indiquée',
  'observed-failure': 'Échec mesuré à examiner',
  'unresolved-newer-attempt': 'Essai plus récent non résolu',
  'not-observed': 'Pas encore mesuré'
};
export function dossierView(state) {
  const campaign = state.campaign;
  const available = state.dossier_available && !state.dossier_error;
  const pending = campaign?.next_actions?.some(a => a.id === 'reconcile');
  return {
    title: state.dossier_error ? 'À examiner' : campaign ? 'Dossier conservé' : 'À créer',
    create: Boolean(available && !campaign), refresh: Boolean(available && campaign),
    prepare: Boolean(available && campaign?.candidate && !pending),
    reconcile: Boolean(available && pending),
    next: (campaign?.next_actions || []).map(a => actions[a.id] || a.id),
    measurements: (campaign?.measurements || []).map(m => `${m.title} · ${states[m.status] || m.status}`)
  };
}
export function renderDossier(state, busy) {
  const $ = id => document.getElementById(id);
  const view = dossierView(state), campaign = state.campaign;
  $('campaign-status').textContent = view.title;
  for (const action of ['create', 'refresh', 'prepare', 'reconcile']) {
    $(`campaign-${action}`).disabled = busy || !view[action];
  }
  const s = campaign?.summary;
  $('campaign-summary').textContent = state.dossier_error || (s
    ? `${s.domains} domaines · ${s.collected_fields} champs collectés · ${s.missing_fields} à compléter. Instantané : ${new Date(campaign.generated_at).toLocaleString('fr-FR')}.`
    : 'Sélectionnez une carte et une unité au lancement de l’atelier. Les captures restent dans leur dossier.');
  $('campaign-next').textContent = view.next.join(' ');
  function list(id, rows) {
    const target = $(id); target.replaceChildren();
    for (const value of rows) {
      const row = document.createElement('li'); row.textContent = value; target.append(row);
    }
  }
  list('campaign-domains', (campaign?.domains || []).map(d =>
    `${d.title} · ${d.missing_probes.length ? `Champs à compléter : ${d.missing_probes.join(', ')}` : 'Inventaire collecté'} · ${d.native_tests} contrôles natifs, ${d.unimplemented_tests} à implémenter.`));
  list('campaign-measurements', [...view.measurements,
    ...(campaign?.remaining_driver_work || []).map(m => `${m.title} · À terminer`),
    ...(campaign?.issues || []).map(m => `${m.code} · ${m.reason || m.attempt || m.field || ''}`)]);
  const bank = state.image_library || {count: 0, entries: []};
  $('image-count').textContent = `${bank.count} image(s) référencée(s). ${bank.count > bank.entries.length ? `Les ${bank.entries.length} dernières sont affichées. ` : ''}L’archivage ne qualifie pas une installation.`;
  list('image-library', bank.entries.map(i =>
    `${i.variant} · ${i.purpose === 'diagnostic' ? 'Diagnostic' : i.purpose === 'reserved-rollback' ? 'Retour réservé par le journal' : `OGEN ${i.os_version || ''}`} · ${i.scope === 'unit' ? 'Cette unité uniquement' : 'Cette carte'} · ${Math.ceil(i.bytes / 1024)} Kio · ${i.related_manifests?.length || 1} manifeste(s) · SHA-256 ${i.image_sha256}`));
}
