// Structured task states only. Task reasons and dependency ids are plain text.
export function renderWorkflows(workflows, container) {
  container.replaceChildren();
  container.hidden = !workflows?.length;
  const labels = { ready:'Prête', blocked:'Attend une dépendance', running:'En cours',
    completed:'Terminée', failed:'Échec à examiner', 'waiting-operator':'Attend une observation',
    'needs-reconciliation':'Résultat à rapprocher du journal', pending:'En attente' };
  for (const workflow of (workflows || []).slice(0, 8)) {
    const section=document.createElement('section');section.className='glass session';
    const title=document.createElement('h2');title.textContent=`Parcours ${workflow.id.slice(0,8)}`;section.append(title);
    const list=document.createElement('ol');
    for (const task of workflow.tasks.slice(0,128)) {
      const item=document.createElement('li');const name=document.createElement('strong');
      name.textContent=`${task.id} · ${labels[task.state] || task.state}`;item.append(name);
      const why=document.createElement('p');why.textContent=task.reason;item.append(why);
      if(task.depends_on.length){const dependencies=document.createElement('small');dependencies.textContent=`Après : ${task.depends_on.join(', ')}`;item.append(dependencies);}
      list.append(item);
    }
    section.append(list);container.append(section);
  }
}
