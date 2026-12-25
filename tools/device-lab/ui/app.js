'use strict';
import { sessionPhase } from './session.mjs';
import { renderDossier } from './dossier.mjs';
import { renderWorkflows } from './workflow.mjs';
let token='',snapshot=null,inFlight=false,actionError='';
const $=id=>document.getElementById(id);
function text(id,value){$(id).textContent=value;}
function notice(message,error=false){const node=$('notice');node.hidden=!message;node.textContent=message;node.classList.toggle('error',error);}
async function api(path,options={}){
  const response=await fetch(path,{...options,headers:{'X-OGEN-Lab':token,...options.headers}});
  const body=await response.json();if(!response.ok)throw new Error(body.error||'Réponse du laboratoire indisponible');return body;
}
function render(state){
  renderWorkflows(state.workflows,$('workflows'));
  snapshot=state;const busy=Boolean(state.job?.running);
  renderDossier(state,busy||inFlight);
  text('device-name',state.inventory?.name||state.device||'Appareil à inventorier');
  text('device-status',state.inventory?`${state.inventory.domains.length} domaines matériels · profil ${state.device||'à créer'}`:'Inventaire disponible sans profil de carte préalable.');
  $('inventory').disabled=busy||inFlight;
  const qualifiedAdapter=state.native_actions_available===true;
  const ready=qualifiedAdapter&&state.tools.find(tool=>tool.id==='touch')?.implemented;
  $('calibrate').disabled=busy||inFlight||!ready||state.pending_restorations.length>0;
  $('download').disabled=!state.profile;
  $('verify').disabled=busy||inFlight||!qualifiedAdapter||!state.profile||state.pending_restorations.length>0;
  text('safety-status',state.safety?.installation_ready?'Prérequis vérifiés':'Installation bloquée');
  text('safety-summary',qualifiedAdapter?'Chaque image et son retour doivent être qualifiés pour cette unité avant exécution.':'Qualification matérielle de sécurité absente. Inventaire et analyse disponibles ; nouveaux essais et installation bloqués.');
  const requirements=$('safety-requirements');requirements.replaceChildren();
  for(const item of state.safety?.requirements||[]){
    const row=document.createElement('li');row.textContent=`${item.title} · ${item.status==='passed'?'Vérifié':'Preuve requise'}`;requirements.append(row);
  }
  for(const advisory of state.safety?.advisories||[]){
    const row=document.createElement('li');row.textContent=`Information de qualification : ${advisory}`;requirements.append(row);
  }
  const container=$('tools');container.replaceChildren();
  for(const tool of state.tools){
    const card=document.createElement('article');card.className='tool';
    const probes=(state.probes||[]).filter(probe=>probe.domain===tool.id&&probe.implemented);
    const title=document.createElement('h3');title.textContent=tool.title;
    const status=document.createElement('span');status.className='badge'+(tool.implemented||probes.length?' ready':'');status.textContent=tool.implemented?'Calibration disponible':probes.length?'Mesure disponible':'Adaptateur requis';
    const description=document.createElement('p');description.textContent=tool.description;
    const details=document.createElement('details'),summary=document.createElement('summary'),requires=document.createElement('p');summary.textContent='Prérequis matériels';requires.textContent=tool.requires.join(' · ');details.append(summary,requires);
    card.append(title,status,description,details);
    if(tool.id==='display'){
      const graphics=state.inventory?.graphics;
      if(graphics){
        const identity=document.createElement('p');
        identity.textContent=graphics.claims?.map(c=>c.model).filter(Boolean).join(' · ')||'GPU à identifier nativement';
        card.append(identity);
        for(const conflict of graphics.contradictions||[]){
          const message=document.createElement('p');message.textContent=`Identités contradictoires : ${conflict.families.join(' / ')}`;card.append(message);
        }
        const qualification=document.createElement('details'),label=document.createElement('summary');
        label.textContent='Qualification GPU et affichage';qualification.append(label);
        for(const test of graphics.native_tests||[]){
          const row=document.createElement('p');row.textContent=`${test.id} · ${test.hardware_passed?'Vérifié':test.status==='not-run'?'À mesurer':'Adaptateur requis'}`;qualification.append(row);
        }
        card.append(qualification);
      }
    }
    if(tool.id==='storage'){
      const usage=state.inventory?.storage_usage;
      if(usage){
        const note=document.createElement('p');
        const formatted=usage.configured_filesystems.filter(item=>item.may_format).map(item=>item.mountpoint);
        note.textContent=formatted.length?`Volumes reformatables par le système installé : ${[...new Set(formatted)].join(', ')}. Un volume dédié reste à délimiter.`:'La propriété du volume OGEN reste à établir.';
        card.append(note);
      }
    }
    if(tool.implemented&&tool.id!=='touch'){
      const button=document.createElement('button');button.className='button secondary';button.textContent='Lancer';button.disabled=busy||inFlight||!qualifiedAdapter;
      button.addEventListener('click',()=>start('calibrate-'+tool.id));card.append(button);
    }
    for(const probe of probes){
      const button=document.createElement('button');button.className='button secondary';button.textContent=probe.title;
      button.disabled=busy||inFlight||!qualifiedAdapter||!probe.ready||state.pending_restorations.length>0;
      button.title=probe.ready?probe.description:probe.id==='storage-write'?'Calibrez le tactile puis vérifiez les partitions de cet appareil.':'Calibrez d’abord le tactile de cet appareil.';
      button.addEventListener('click',()=>start('probe-'+probe.id));card.append(button);
      const info=state.native?.storage_card_info||state.evidence?.['storage-info']?.observation?.storage_card_info;
      if(probe.id==='storage-info'&&info){
        const result=document.createElement('p');
        result.textContent=info.complete?`${(info.capacity_bytes/1024**3).toFixed(2)} Gio · EXT_CSD lu`:info.transfer_complete?'Configuration reçue · format à examiner':`Mesure incomplète · phase ${info.phase}, erreur ${info.error}`;
        card.append(result);
      }
      const layout=state.native?.storage_layout||state.evidence?.['storage-layout']?.observation?.storage_layout;
      if(probe.id==='storage-layout'&&layout){
        const result=document.createElement('p');
        result.textContent=layout.complete&&layout.reference_verified?`${layout.used_partitions} partitions · deux copies vérifiées`:`Lecture à examiner · phase ${layout.phase}, erreur ${layout.error}`;
        card.append(result);
      }
      const write=state.native?.storage_write||state.evidence?.['storage-write']?.observation?.storage_write;
      if(probe.id==='storage-write'&&write){
        const result=document.createElement('p');
        result.textContent=write.complete&&write.post_reset_verified&&write.fixture_removed?'Deux secteurs vérifiés après redémarrage · fichier nettoyé':`Écriture à examiner · phase ${write.phase}, erreur ${write.error}`;
        card.append(result);
      }
      const volume=state.native?.storage_volume||state.evidence?.['storage-volume']?.observation?.storage_volume;
      if(probe.id==='storage-volume'&&volume){
        const result=document.createElement('p');
        result.textContent=volume.complete&&volume.post_reset_verified&&volume.fixture_removed?'Stockage gen-cypher v7 vérifié après redémarrage · fichier nettoyé':`Volume à examiner · phase ${volume.phase}, erreur ${volume.error}`;
        card.append(result);
      }
      if(['boot-return','normal-boot'].includes(probe.id)&&state.evidence?.[probe.id]){
        const result=document.createElement('p');
        result.textContent=probe.id==='normal-boot'?'Démarrage normal et retour Fastboot vérifiés · original restauré':'Retour automatique Fastboot vérifié · originaux restaurés';
        card.append(result);
      }
    }
    container.append(card);
  }
  text('tool-count',`${state.tools.filter(t=>t.implemented).length} calibration · ${(state.probes||[]).filter(p=>p.implemented).length} mesure native · ${state.tools.length} domaines`);
  const calibration=state.native?.calibration;
  const retained=calibration?.source==='build-profile';
  text('metric-calibration',retained?'Profil réutilisé':calibration?.complete?'5 points validés':calibration?`${calibration.completed_targets} / 5 points`:'À mesurer');
  text('metric-residual',calibration?.complete?`${Math.sqrt(calibration.validation_residual_sq).toFixed(1)} px max`:'—');
  text('metric-hal',state.native?.input_available?'Gestes transmis':retained&&calibration?.complete?'Profil chargé':'À vérifier');
  text('metric-restore',state.native?.restored?'Vérifiée':'—');
  document.querySelectorAll('.target').forEach((node,index)=>node.classList.toggle('measured',Boolean(calibration?.anchors?.some(a=>a.index===index))));
  text('mire-number',calibration?.complete?'✓':'5');text('mire-caption',calibration?.complete?'points validés':'points de contrôle');
  const lines=state.job?.lines||[];const joined=lines.join('\n');text('log',joined||'Aucun essai lancé depuis cet atelier.');
  text('job-status',busy?'Session en cours':state.job?(state.job.returncode===0?'Terminée':'À examiner'):'Au repos');
  const { measuring, restoring, guidance }=sessionPhase(state);
  const nativeJob=/^(probe|verify|calibrate)-/.test(state.job?.action||'');
  const completed=nativeJob?state.job.returncode===0&&!busy:Boolean(state.profile);
  const probeJob=Boolean(state.job?.action.startsWith('probe-'));
  text('step-measure',probeJob?'Mesure matérielle sur l’appareil':'Acquisition guidée sur l’appareil');
  text('step-profile',probeJob?'Rapport lié à la session':'Profil lié au matériel');
  for(const [id,done,active] of [['step-prepare',measuring||restoring||completed,busy&&!measuring&&!restoring],['step-measure',restoring||completed,measuring],['step-validate',completed,restoring],['step-profile',completed,false]]){
    $(id).classList.toggle('done',done);$(id).classList.toggle('active',active&&!done);
  }
  if(guidance==='restore-pending')notice('Une restauration est encore en attente. Reprendre le journal avant tout nouvel essai.',true);
  else if(guidance==='restore')notice('Mesures récupérées. Restauration et relecture des originaux en cours : gardez l’USB branché.');
  else if(guidance==='await-fastboot')notice(state.usb_visible===false?'Retour USB attendu. Rebranchez dès que FASTBOOT apparaît automatiquement.':'USB détecté. Vérification du chargeur puis restauration des originaux.');
  else if(guidance==='await-stock')notice(state.usb_visible===false?'Retour USB attendu. Une fois l’ancien accueil affiché, rebranchez le câble. Si le câble est déjà branché, débranchez puis rebranchez-le une fois.':'USB détecté. Attente du système habituel pour récupérer les mesures et restaurer les originaux.');
  else if(guidance==='unplug-fastboot')notice('Débranchez l’USB maintenant. OGEN s’affiche pendant 45 secondes. Rebranchez dès que FASTBOOT apparaît automatiquement, sans sélectionner de mode avec les boutons.');
  else if(guidance==='unplug-automatic')notice('Débranchez l’USB maintenant. La mesure matérielle est automatique pendant l’aperçu OGEN. Rebranchez au retour complet à l’ancien écran d’accueil.');
  else if(guidance==='unplug-verify')notice('Débranchez l’USB maintenant. OGEN utilise le profil enregistré. Testez ses boutons et gestes, puis rebranchez au retour complet à l’ancien accueil.');
  else if(guidance==='unplug-calibration')notice('Débranchez l’USB maintenant. Sur la tablette : maintenez chaque cible puis relâchez. Après le calibrage, essayez les boutons OGEN. Rebranchez au retour complet à l’ancien écran d’accueil.');
  else if(guidance==='offline')notice('Analyse ou préparation du dossier sur le PC. Aucune manipulation de la tablette.');
  else if(guidance==='collect')notice('Collecte groupée en lecture seule. Gardez le câble branché.');
  else if(guidance==='prepare')notice('Préparation de la session. Gardez le câble branché jusqu’au signal de débranchement.');
  else if(actionError)notice(actionError,true);
  else if(state.job?.returncode===0&&completed&&nativeJob)notice(state.job.action.startsWith('probe-')?'Mesure matérielle vérifiée. La restauration est terminée.':state.job.action.startsWith('verify-')?'Profil réutilisé et gestes vérifiés dans OGEN. La restauration est terminée.':'Profil tactile validé et exportable. La restauration est terminée.');
  else if(state.job&&state.job.returncode!==0)notice('La session demande une vérification. Consultez le journal et l’état de restauration.',true);
  else notice('');
}
async function refresh(){try{render(await api('/api/state'));}catch(error){notice(error.message,true);}}
async function start(action){
  if(inFlight||!snapshot||!token)return;inFlight=true;actionError='';render(snapshot);
  try{await api('/api/jobs',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({action})});await refresh();}
  catch(error){actionError=error.message;}finally{inFlight=false;if(snapshot)render(snapshot);}
}
$('inventory').addEventListener('click',()=>start(snapshot?.campaign?'campaign-collect':'inventory'));
for(const action of ['campaign-create','campaign-refresh','campaign-prepare','campaign-reconcile']){
  $(action).addEventListener('click',()=>start(action));
}
$('calibrate').addEventListener('click',()=>start('calibrate-touch'));
$('verify').addEventListener('click',()=>start('verify-touch'));
$('download').addEventListener('click',()=>{
  if(!snapshot?.profile)return;
  const url=URL.createObjectURL(new Blob([JSON.stringify(snapshot.profile,null,2)+'\n'],{type:'application/json'}));
  const a=document.createElement('a');a.href=url;a.download='ogen-touch-calibration.json';a.click();setTimeout(()=>URL.revokeObjectURL(url),1000);
});
(async()=>{try{token=(await api('/api/session')).token;await refresh();setInterval(refresh,2000);}catch(error){notice(error.message,true);}})();
