"""Fail-closed qualification policy shared by physical device workflows.

No USB, firmware thresholds, commands or device names. Evidence comes from a
reviewed board verifier, not a CLI checkbox or a successful build. This policy
does not govern restoration of an already reserved, known recovery image.
"""
from dataclasses import dataclass
import re
from typing import Callable

STAGES = ('ram-trial', 'write-trial', 'permanent')
POLICY = 'ogen-device-safety-v1'


@dataclass(frozen=True)
class Requirement:
    id: str
    title: str
    stage: int
    scope: str
    source: str
    max_age: int


# Durations concern evidence freshness, never a voltage/current/thermal limit.
# Those limits and the measured acceptance criteria belong to each board.
REQUIREMENTS = (
    Requirement('identity.bound', 'Unité, carte et firmware identifiés', 0, 'unit', 'host', 7*86400),
    Requirement('originals.readable', 'Sauvegardes exactes lisibles et complètes pour la reprise', 0, 'unit', 'host', 7*86400),
    Requirement('power.baseline', 'Recharge effective et alimentation stable sous le système de référence', 0, 'unit', 'hardware', 86400),
    Requirement('rescue.physical', 'Accès physique au mode de secours, avec et sans câble', 0, 'unit', 'hardware', 7*86400),
    Requirement('probe.contained', 'Image bornée, ressources possédées et arrêt du diagnostic', 0, 'image', 'host', 7*86400),
    Requirement('operation.clear', 'Aucune opération incertaine ; réserve électrique mesurée récemment', 0, 'unit', 'hardware', 120),
    Requirement('rescue.independent', 'Secours accessible sans démarrage ni interface du candidat', 1, 'unit', 'hardware', 7*86400),
    # Rehearse the known rollback before testing a new candidate, not after:
    # including the candidate here would create a circular prerequisite.
    Requirement('restore.rehearsed', 'Restauration réellement exercée et relue', 1, 'rollback', 'hardware', 7*86400),
    Requirement('rollback.compatible', 'Image de retour conservée, compatible avec les données et le firmware', 1, 'transition', 'host', 7*86400),
    Requirement('storage.boundaries', 'Partitions autorisées, emplacement de secours préservé', 1, 'image', 'host', 7*86400),
    Requirement('host.interruption', 'Reprise du journal après déconnexion, arrêt hôte et réponse perdue', 1, 'transition', 'host', 7*86400),
    Requirement('power.native-charge', 'Recharge OGEN mesurée en fonctionnement, veille et mode charge', 2, 'image', 'hardware', 7*86400),
    Requirement('power.protection', 'Protections de tension, température et charge conservées', 2, 'image', 'hardware', 7*86400),
    Requirement('power.lifecycle', 'Arrêt réel, réveil et redémarrage vérifiés', 2, 'image', 'hardware', 7*86400),
    Requirement('rescue.from-ogen', 'Accès de maintenance depuis OGEN et en cas de blocage de son UI', 2, 'image', 'hardware', 7*86400),
    Requirement('storage.power-loss', 'Transactions et migrations éprouvées par injection de coupures', 2, 'image', 'host', 7*86400),
    Requirement('boot.fallback', 'Échec de démarrage récupérable sans le candidat ni le PC de test', 2, 'transition', 'hardware', 7*86400),
    Requirement('security.recovery', 'Maintenance bornée, coffre fermé et secrets inaccessibles', 2, 'image', 'host', 7*86400),
    Requirement('native.soak', 'Essai prolongé avec suivi de charge, température et stabilité', 2, 'image', 'hardware', 86400),
)


def checksum(value):
    return isinstance(value, str) and re.fullmatch('[0-9a-f]{64}', value) is not None


@dataclass(frozen=True)
class Binding:
    device: str
    unit_sha256: str
    firmware_sha256: str
    contract_sha256: str
    image_sha256: str
    rollback_sha256: str | None = None
    policy: str = POLICY

    def valid(self):
        return (self.policy == POLICY and isinstance(self.device, str)
                and re.fullmatch('[a-z0-9]+(?:-[a-z0-9]+)*', self.device) is not None
                and all(checksum(v) for v in (self.unit_sha256, self.firmware_sha256,
                                             self.contract_sha256, self.image_sha256))
                and (self.rollback_sha256 is None or checksum(self.rollback_sha256)))

    def matches(self, other, scope):
        if not isinstance(other, Binding) or not self.valid() or not other.valid():
            return False
        fields = ('device', 'unit_sha256', 'firmware_sha256', 'contract_sha256')
        if scope in ('image', 'transition'):
            fields += ('image_sha256',)
        if scope in ('rollback', 'transition'):
            if self.rollback_sha256 is None or other.rollback_sha256 is None:
                return False
            fields += ('rollback_sha256',)
        return all(getattr(self, f) == getattr(other, f) for f in fields)


@dataclass(frozen=True)
class Evidence:
    requirement: str
    binding: Binding
    passed: bool
    source: str
    observed_at: int
    session: str
    artifact: str
    artifact_sha256: str


@dataclass(frozen=True)
class Qualification:
    binding: Binding
    evidence: tuple[Evidence, ...]
    # A fresh failure or unresolved journal must not be hidden by older passes.
    blockers: tuple[str, ...] = ()
    # Informational uncertainty is not a failed measurement or a permission.
    # Only the reviewed evaluator can classify it; evidence remains required.
    advisories: tuple[str, ...] = ()


def assess(binding, evidence, *, now, verify_artifact: Callable[[Evidence], bool], blockers=(), advisories=()):
    """Pure, bounded decision. Caller owns artifact verification and collection.

    An ambiguous/failed/newer observation cannot be replaced by an old success.
    Provider code must validate raw measurements, not copy report success flags.
    """
    if type(now) is not int or now < 0:
        raise ValueError('An explicit UTC evaluation time is required')
    if not isinstance(evidence, tuple) or len(evidence) > 128:
        raise ValueError('Qualification evidence exceeds its bound')
    if (not isinstance(blockers, tuple) or len(blockers) > 32
            or any(not isinstance(b, str) or not re.fullmatch('[a-z0-9.-]{1,96}', b) for b in blockers)):
        raise ValueError('Invalid qualification blockers')
    if (not isinstance(advisories, tuple) or len(advisories) > 32
            or any(not isinstance(a, str) or not re.fullmatch('[a-z0-9.-]{1,96}', a) for a in advisories)):
        raise ValueError('Invalid qualification advisories')
    valid_ids = {r.id for r in REQUIREMENTS}
    if any(not isinstance(e, Evidence) or e.requirement not in valid_ids for e in evidence):
        raise ValueError('Unknown qualification evidence')
    items = []
    for requirement in REQUIREMENTS:
        found = [e for e in evidence if e.requirement == requirement.id]
        status = 'missing'
        if len(found) > 1:
            status = 'ambiguous'
        elif found:
            e = found[0]
            if e.passed is not True:
                status = 'failed'
            elif not isinstance(binding, Binding) or not binding.matches(e.binding, requirement.scope):
                status = 'wrong-binding'
            elif e.source != requirement.source:
                status = 'wrong-source'
            elif (type(e.observed_at) is not int or not 0 <= now-e.observed_at <= requirement.max_age):
                status = 'stale-or-future'
            elif (not isinstance(e.session, str) or not re.fullmatch('[a-f0-9]{32}', e.session)
                    or not checksum(e.artifact_sha256) or not isinstance(e.artifact, str)):
                status = 'invalid-evidence'
            elif verify_artifact(e) is not True:
                status = 'artifact-unavailable-or-changed'
            else:
                status = 'passed'
        items.append({'id': requirement.id, 'title': requirement.title,
                      'required_from': STAGES[requirement.stage], 'status': status,
                      'scope': requirement.scope, 'source': requirement.source})
    stages = []
    for index, stage in enumerate(STAGES):
        missing = [i['id'] for i in items
                   if STAGES.index(i['required_from']) <= index and i['status'] != 'passed']
        stages.append({'id': stage, 'admitted': not missing and not blockers,
                       'blockers': [*blockers, *missing]})
    return {'schema': 1, 'policy': POLICY, 'kind': 'ogen-device-safety',
            'device_mutations': False, 'stages': stages, 'requirements': items,
            'advisories': list(advisories),
            'installation_ready': stages[-1]['admitted']}
