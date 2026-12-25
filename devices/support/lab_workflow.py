"""Durable dependency scheduling over existing campaign owners.

This module never flashes, qualifies, repairs or retries a device itself.
Task receipts are immutable. BSP journals remain authoritative for USB writes.
An interrupted started action must be reconciled, not implicitly dispatched.
"""
from concurrent.futures import ThreadPoolExecutor, wait, FIRST_COMPLETED
from contextlib import ExitStack
from datetime import datetime, timezone
import fcntl
import json
import os
from pathlib import Path
import secrets
import sqlite3
import time
from contextlib import contextmanager

from . import lab_repository as repo
from .lab_contracts import Task, WorkClass, task_graph, name
from .catalog import ROOT

MAX_WORKFLOWS = 128
TERMINAL = ('completed', 'failed', 'needs-reconciliation')


def held(path):
    """A kernel lease, never a PID, identifies a still-running owner."""
    if not path.exists():
        return False
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return True
        return False
    finally:
        os.close(fd)


@contextmanager
def slot(root, group):
    """Cross-process limits, including separate workbench/CLI invocations."""
    budget = 4 if group == 'offline' else 2
    with ExitStack() as stack:
        for number in range(budget):
            try:
                stack.enter_context(repo.locked(root, directory(root) / 'resources' / f'{group}-{number}.lock'))
                break
            except RuntimeError:
                continue
        else:
            raise RuntimeError('Workflow resource capacity is busy; no action was started')
        yield


def now():
    return datetime.now(timezone.utc).isoformat()


def directory(root):
    return Path(root) / 'state/device-lab/workflows'


def create(tasks, *, root=ROOT):
    tasks = task_graph(tasks)
    base = directory(root)
    with repo.locked(root, base / '.create.lock'):
        repo.bounded_entries(root, base, '*/workflow.json', MAX_WORKFLOWS - 1)
        key = secrets.token_hex(16)
        folder = base / key
        descriptor = {'schema': 1, 'kind': 'ogen-lab-workflow', 'id': key,
                      'created_at': now(), 'tasks': [task.encode() for task in tasks]}
        # Freeze the unit/campaign selection; content changes are expected only
        # through its existing transactional owner.
        for task in tasks:
            if task.campaign:
                from .lab_campaign import open_campaign
                path, _value = open_campaign(repo.local(root, task.campaign), root)
                if str(path.relative_to(Path(root).resolve())) != task.campaign:
                    raise ValueError('Workflow campaign paths must be canonical and relative')
        path = repo.save(root, folder / 'workflow.json', descriptor)
    return path


def load(path, root=ROOT):
    path = repo.local(root, path)
    value = repo.object_at(root, path, 256 * 1024)
    if (value.get('schema') != 1 or value.get('kind') != 'ogen-lab-workflow'
            or path != directory(root).resolve() / name(value.get('id')) / 'workflow.json'):
        raise ValueError('Invalid workflow identity or location')
    return path, value, task_graph(value.get('tasks'))


def task_state(folder, task, root):
    start = folder / 'tasks' / task.id / 'started.json'
    outcome = folder / 'tasks' / task.id / 'outcome.json'
    resolved = folder / 'tasks' / task.id / 'reconciled.json'
    if resolved.exists():
        value = repo.object_at(root, resolved, 16384)
        if (value.get('schema') != 1 or value.get('task_sha256') != repo.identity(task.encode())
                or value.get('state') not in ('completed', 'failed')
                or value.get('started') != repo.reference(root, start, 16384)):
            raise ValueError('Invalid reconciled task receipt')
        repo.verify_reference(root, value['owner_outcome'], 65536)
        return value
    if outcome.exists():
        value = repo.object_at(root, outcome, 16384)
        if (value.get('task_sha256') != repo.identity(task.encode())
                or value.get('state') not in TERMINAL
                or not start.exists()
                or value.get('started') != repo.reference(root, start, 16384)):
            raise ValueError('Task receipt differs from its frozen task/start')
        return value
    if start.exists():
        value = repo.object_at(root, start, 16384)
        if value.get('task_sha256') != repo.identity(task.encode()):
            raise ValueError('Started task differs from its immutable definition')
        running = held(repo.local(root, folder / 'tasks' / task.id / '.task.lock'))
        return {'state': 'running' if running else 'needs-reconciliation',
                'reason': 'owning-process-active' if running else 'started-without-outcome'}
    return {'state': 'pending'}


def status(path, *, root=ROOT):
    path, value, tasks = load(path, root)
    states = {task.id: task_state(path.parent, task, root) for task in tasks}
    completed = {key for key, state in states.items() if state['state'] == 'completed'}
    rows = []
    for task in tasks:
        state = states[task.id]['state']
        if state == 'pending':
            state = ('waiting-operator' if task.work_class == WorkClass.OPERATOR else 'ready') \
                if set(task.depends_on) <= completed else 'blocked'
        rows.append({'id': task.id, 'action': task.action, 'state': state,
                     'work_class': task.work_class.value, 'reason': task.reason,
                     'depends_on': list(task.depends_on),
                     'outcome': states[task.id] if states[task.id]['state'] != 'pending' else None})
    return {'schema': 1, 'kind': 'ogen-lab-workflow-status', 'id': value['id'],
            'tasks': rows, 'complete': len(completed) == len(tasks),
            'hardware_qualified': False, 'deployment_authorized': False}


def selection(task, root):
    if task.campaign is None:
        return None
    from .lab_campaign import open_campaign
    return open_campaign(repo.local(root, task.campaign), root)[1]['unit_sha256']


def listing(*,root=ROOT,unit=None):
    result=[]
    for path in reversed(repo.bounded_entries(root,directory(root),'*/workflow.json',MAX_WORKFLOWS)):
        _,_,tasks=load(path,root)
        if unit is not None and not any(task.campaign and selection(task,root)==unit for task in tasks):continue
        result.append(status(path,root=root))
        if len(result)==8:break
    return result


def _dispatch(task, serial, root):
    from . import lab_campaign
    path = repo.local(root, task.campaign)
    action = task.action.split('.')[1]
    if action == 'refresh':
        lab_campaign.refresh(path, root=root)
    elif action == 'reconcile':
        lab_campaign.reconcile(path, root=root)  # offline only; cannot acquire a device lease
    else:
        lab_campaign.execute(path, action, root=root, serial=serial)


def execute_task(path, task_id, *, root=ROOT, serials=None, device_actions=False,
                 dispatcher=None, observation=None):
    path, _value, tasks = load(path, root)
    task = next((task for task in tasks if task.id == task_id), None)
    if task is None:
        raise ValueError('Unknown workflow task')
    usb = task.work_class in (WorkClass.USB_READ, WorkClass.USB_WRITE)
    if usb and not device_actions:
        raise ValueError('Device actions require explicit workflow execution selection')
    unit = selection(task, root)
    serial = (serials or {}).get(unit)
    if usb and (not serial or repo.unit_selector(serial) != unit):
        raise ValueError('Exact selected unit is required for a USB action')
    if task.work_class == WorkClass.OPERATOR:
        if not isinstance(observation, str) or not 1 <= len(observation) <= 1024:
            raise ValueError('A bounded explicit operator observation is required')
    elif observation is not None:
        raise ValueError('An observation cannot complete an executable task')
    folder = path.parent / 'tasks' / task.id
    with ExitStack() as locks:
        if task.work_class != WorkClass.OPERATOR:
            locks.enter_context(slot(root, 'usb' if usb else 'offline'))
        locks.enter_context(repo.locked(root, folder / '.task.lock'))
        # Separate from the BSP's nested USB lock, and shared across workflows.
        if unit:
            locks.enter_context(repo.locked(root, directory(root) / 'resources' / (unit + '.lock')))
        states = status(path, root=root)
        row = next(row for row in states['tasks'] if row['id'] == task.id)
        if row['state'] not in ('ready', 'waiting-operator'):
            raise ValueError('Task is not ready; reconcile an uncertain action before continuing')
        previous_operation = None
        if task.campaign:
            from .lab_campaign import open_campaign
            previous_operation = open_campaign(repo.local(root, task.campaign), root)[1].get('operation')
        started = repo.save(root, folder / 'started.json', {
            'schema': 1, 'task_sha256': repo.identity(task.encode()), 'started_at': now(),
            'work_class': task.work_class.value, 'unit_sha256': unit,
            'previous_operation_id': previous_operation.get('id') if previous_operation else None})
        outcome = {'schema': 1, 'task_sha256': repo.identity(task.encode()),
                   'started': repo.reference(root, started, 16384)}
        measured = time.monotonic()
        try:
            if task.work_class == WorkClass.OPERATOR:
                outcome['observation'] = observation
                outcome['hardware_qualified'] = False
            else:
                (dispatcher or _dispatch)(task, serial, root)
            outcome['state'] = 'completed'
        except Exception as error:
            outcome['state'] = 'needs-reconciliation' if usb else 'failed'
            outcome['error_type'] = type(error).__name__
            # No subprocess output, serial, secret or unbounded exception text.
        outcome.update(finished_at=now(), elapsed_ms=round((time.monotonic() - measured) * 1000))
        repo.save(root, folder / 'outcome.json', outcome)
        return outcome


def reconcile_task(path, task_id, *, root=ROOT, serial=None, reference=None):
    """Resolve a lost acknowledgement from the owning journal, never replay it."""
    from . import lab_campaign
    path, _value, tasks = load(path, root)
    task = next((task for task in tasks if task.id == task_id), None)
    if task is None or task.action not in ('campaign.collect', 'campaign.prepare', 'campaign.native'):
        raise ValueError('This task has no reconcilable campaign operation')
    folder = path.parent / 'tasks' / task.id
    with repo.locked(root, folder / '.task.lock'):
        if (folder/'reconciled.json').exists():return task_state(path.parent,task,root)
        start = repo.object_at(root, folder / 'started.json', 16384)
        if start.get('task_sha256') != repo.identity(task.encode()):
            raise ValueError('Task start binding changed')
        campaign_path, campaign = lab_campaign.open_campaign(repo.local(root, task.campaign), root)
        operation = campaign.get('operation')
        if (not operation or operation['id'] == start.get('previous_operation_id')
                or operation['step'] != task.action.split('.')[1]
                or operation['started_at'] < start['started_at']):
            raise ValueError('No matching owner operation; do not retry an uncertain task')
        lab_campaign.reconcile(campaign_path, root=root, serial=serial, reference=reference)
        _, campaign = lab_campaign.open_campaign(campaign_path, root)
        current = campaign['operation']
        if current['id'] != operation['id'] or current['state'] not in ('completed', 'reconciled', 'failed'):
            raise ValueError('Owner still requires reconciliation')
        # Freeze the owner's conclusion. A recovered failure does not qualify a trial.
        successful = current['state'] == 'completed'
        if task.action == 'campaign.native' and current['state']!='failed' and not current.get('reconciliation'):
            lab_campaign.require_native_outcome(current, lab_campaign.board_state(campaign, root))
            successful = True
        proof=folder/'owner-outcome.json'
        if proof.exists():
            if repo.object_at(root,proof,65536)!=current:raise ValueError('Owner conclusion changed after reconciliation')
        else:repo.save(root,proof,current)
        result = {'schema': 1, 'task_sha256': repo.identity(task.encode()),
                  'started': repo.reference(root, folder / 'started.json', 16384),
                  'owner_outcome': repo.reference(root, proof, 65536),
                  'state': 'completed' if successful else 'failed', 'reconciled_at': now()}
        repo.save(root, folder / 'reconciled.json', result)
        return result


def run(path, *, root=ROOT, serials=None, device_actions=False, dispatcher=None):
    """One explicit drain: four offline slots, two USB slots, per-unit leases.

    No daemon automatically resumes after a crash. Live threads hold resource
    leases until their owning campaign has returned (including restoration).
    """
    path, _value, tasks = load(path, root)
    definitions = {task.id: task for task in tasks}
    active = {}
    attempted = set()
    with repo.locked(root, path.parent / '.runner.lock'), ThreadPoolExecutor(max_workers=6) as pool:
        while True:
            rows = status(path, root=root)['tasks']
            units = {selection(definitions[key], root) for key in active.values()}
            counts = {'offline': 0, 'usb': 0}
            for key in active.values():
                counts['offline' if definitions[key].work_class == WorkClass.OFFLINE else 'usb'] += 1
            for row in rows:
                key = row['id']; task = definitions[key]
                if row['state'] != 'ready' or key in attempted or key in active.values():
                    continue
                group = 'offline' if task.work_class == WorkClass.OFFLINE else 'usb'
                if group == 'usb' and not device_actions:
                    continue
                unit = selection(task, root)
                if (unit and unit in units) or counts[group] >= (4 if group == 'offline' else 2):
                    continue
                attempted.add(key); units.add(unit); counts[group] += 1
                future = pool.submit(execute_task, path, key, root=root, serials=serials,
                                     device_actions=device_actions, dispatcher=dispatcher)
                active[future] = key
            if not active:
                break
            finished, _pending = wait(active, return_when=FIRST_COMPLETED)
            for future in finished:
                future.result()
                del active[future]
    rebuild_index(root=root)
    return status(path, root=root)


def rebuild_index(*, root=ROOT):
    """Disposable projection. It is never consulted by a hardware admission."""
    base = directory(root)
    with repo.locked(root, base / '.index.lock'):
        path = repo.local(root, base / 'index.sqlite')
        # SQLite may create sidecars; validate them as well before opening.
        for suffix in ('-wal', '-shm', '-journal'):
            repo.local(root, str(path) + suffix)
        # Create privately before SQLite opens it; rollback journal inherits mode.
        fd = os.open(path, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
        os.close(fd)
        with sqlite3.connect(path) as database:
            database.execute('PRAGMA journal_mode=DELETE')
            database.execute('CREATE TABLE IF NOT EXISTS workflows (id TEXT PRIMARY KEY, complete INTEGER, projection TEXT NOT NULL)')
            with database:
                database.execute('DELETE FROM workflows')
                for manifest in repo.bounded_entries(root, base, '*/workflow.json', MAX_WORKFLOWS):
                    projection = status(manifest, root=root)
                    database.execute('INSERT INTO workflows VALUES (?, ?, ?)',
                                     (projection['id'], int(projection['complete']), json.dumps(projection)))
        path.chmod(0o600)


def arguments(parser):
    commands = parser.add_subparsers(dest='step', required=True)
    create_parser = commands.add_parser('create', help='freeze a typed dependency plan; no device access')
    create_parser.add_argument('--tasks', type=Path, required=True)
    for step in ('status', 'run', 'observe', 'reconcile'):
        command = commands.add_parser(step)
        command.add_argument('--workflow', type=Path, required=True)
        if step == 'run':
            command.add_argument('--device-actions', action='store_true')
            command.add_argument('--serial', action='append', default=[])
        if step == 'observe':
            command.add_argument('--task', required=True)
            command.add_argument('--observation', required=True)
        if step == 'reconcile':
            command.add_argument('--task', required=True)
            command.add_argument('--serial')
            command.add_argument('--reference', type=Path)
    commands.add_parser('reindex', help='rebuild disposable projections without device access')


def cli(args):
    if args.step == 'create':
        value = repo.object_at(ROOT, args.tasks, 256 * 1024)
        if set(value) != {'schema', 'tasks'} or value['schema'] != 1:
            raise ValueError('Invalid task-plan schema')
        print(create(value['tasks']))
        return
    if args.step == 'reindex':
        rebuild_index(); return
    if args.step == 'run':
        result = run(args.workflow, serials={repo.unit_selector(s): s for s in args.serial},
                     device_actions=args.device_actions)
    elif args.step == 'observe':
        result = execute_task(args.workflow, args.task, observation=args.observation)
    elif args.step == 'reconcile':
        result = reconcile_task(args.workflow, args.task, serial=args.serial, reference=args.reference)
    else:
        result = status(args.workflow)
    print(json.dumps(result, indent=2))
