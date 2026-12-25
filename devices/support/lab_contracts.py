"""Versioned host contracts. Descriptions never grant hardware permissions.

Only the registered dispatcher interprets action names. Neither a workflow nor
an observation may supply a command, a Python module or an MMIO address.
"""
from dataclasses import asdict, dataclass
from enum import StrEnum
import re

from .lab_repository import checksum, identity

MAX_TASKS = 128
MAX_DEPENDENCIES = 32


class WorkClass(StrEnum):
    OFFLINE = 'offline'
    USB_READ = 'usb-read'
    USB_WRITE = 'usb-write'
    OPERATOR = 'operator'


# A caller cannot change the resource/admission class of an action.
ACTIONS = {
    'campaign.refresh': WorkClass.OFFLINE,
    'campaign.prepare': WorkClass.OFFLINE,
    'campaign.collect': WorkClass.USB_READ,
    'campaign.native': WorkClass.USB_WRITE,
    'campaign.reconcile': WorkClass.OFFLINE,
    'operator.observe': WorkClass.OPERATOR,
}


def name(value):
    if not isinstance(value, str) or re.fullmatch(r'[a-z0-9][a-z0-9._-]{0,95}', value) is None:
        raise ValueError('Invalid bounded contract identifier')
    return value


def instant(value):
    if type(value) is not int or not 0 <= value < 2**63:
        raise ValueError('Invalid observation timestamp')
    return value


@dataclass(frozen=True)
class Task:
    id: str
    action: str
    depends_on: tuple[str, ...] = ()
    campaign: str | None = None
    reason: str = ''

    def validate(self):
        name(self.id)
        if self.action not in ACTIONS:
            raise ValueError('Unregistered workflow action')
        if (not isinstance(self.depends_on, tuple)
                or len(self.depends_on) > MAX_DEPENDENCIES
                or len(set(self.depends_on)) != len(self.depends_on)):
            raise ValueError('Invalid task dependencies')
        for dependency in self.depends_on:
            name(dependency)
        if not isinstance(self.reason, str) or not 1 <= len(self.reason) <= 512:
            raise ValueError('Every task needs a bounded reason')
        if self.action.startswith('campaign.'):
            if not isinstance(self.campaign, str) or not 1 <= len(self.campaign) <= 1024:
                raise ValueError('Campaign action requires its existing journal')
        elif self.campaign is not None:
            raise ValueError('Operator observation cannot execute a campaign')
        return self

    @property
    def work_class(self):
        return ACTIONS[self.action]

    def encode(self):
        return asdict(self.validate())

    @classmethod
    def decode(cls, value):
        if not isinstance(value, dict) or set(value) != {'id', 'action', 'depends_on', 'campaign', 'reason'}:
            raise ValueError('Invalid task schema')
        if not isinstance(value['depends_on'], list):
            raise ValueError('Invalid dependency list')
        return cls(**{**value, 'depends_on': tuple(value['depends_on'])}).validate()


def task_graph(values):
    if not isinstance(values, (list, tuple)) or not 1 <= len(values) <= MAX_TASKS:
        raise ValueError('Workflow task budget exceeded')
    tasks = tuple(v.validate() if isinstance(v, Task) else Task.decode(v) for v in values)
    by_id = {task.id: task for task in tasks}
    if len(by_id) != len(tasks):
        raise ValueError('Duplicate task')
    resolved = set()
    while len(resolved) < len(tasks):
        ready = {task.id for task in tasks if task.id not in resolved and set(task.depends_on) <= resolved}
        if not ready:
            raise ValueError('Task dependency cycle or missing dependency')
        resolved.update(ready)
    return tasks


@dataclass(frozen=True)
class Observation:
    """Raw fact chronology; later analysis never refreshes the measurement."""
    unit_sha256: str
    source_sha256: str
    collector_sha256: str
    observed_at: int
    received_at: int
    analyzed_at: int
    status: str

    def validate(self):
        for digest in (self.unit_sha256, self.source_sha256, self.collector_sha256):
            checksum(digest)
        for timestamp in (self.observed_at, self.received_at, self.analyzed_at):
            instant(timestamp)
        if not self.observed_at <= self.received_at <= self.analyzed_at:
            raise ValueError('Observation chronology is inconsistent')
        if self.status not in ('observed', 'unavailable', 'denied', 'truncated', 'contradictory'):
            raise ValueError('Invalid observation status')
        return self


def dependency_binding(components, inputs):
    """Exact reviewed component closure, independent of display/orchestration.

    Callers must supply the complete transitive dependency set from a trusted
    verifier registration, never from the image being checked.
    """
    if not isinstance(components, dict) or not isinstance(inputs, dict):
        raise ValueError('Named component and input bindings required')
    if not components or len(components) > 256 or len(inputs) > 256:
        raise ValueError('Dependency binding budget exceeded')
    for key, digest in (*components.items(), *inputs.items()):
        name(key)
        checksum(digest)
    return {'schema': 1, 'components': dict(sorted(components.items())),
            'inputs': dict(sorted(inputs.items())),
            'sha256': identity({'components': components, 'inputs': inputs})}
