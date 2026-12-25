"""Read-only Device Lab survey and dashboard; no native mutation entry point."""
from datetime import datetime, timezone
import argparse
import hashlib
from html import escape
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

from .catalog import ROOT, load
from .operation import exclusive_usb
from .discovery import analysis, bundle, planning, transports
from .discovery.coverage import batches, describe as coverage


def arguments(parser):
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--serial", help="explicit physical USB selector; never saved")
    source.add_argument("--bundle", help="replay an existing private capture without USB")
    source.add_argument("--usb-path", help="passive inventory of an unknown USB mode, e.g. 3-2.1")
    parser.add_argument("--transport", choices=("auto", "adb-usb", "fastboot-usb"), default="auto")
    parser.add_argument("--device", help="optional existing board profile; never inferred from marketing names")
    parser.add_argument("--output", help="new report directory; existing results are never overwritten")


def select(serial=None, adapter="auto"):
    usable = [entry for entry in transports.enumerate_usb()
              if entry["state"] in ("device", "fastboot") and (not serial or entry["serial"] == serial)
              and (adapter == "auto" or entry["adapter"] == adapter)]
    if len(usable) != 1:
        raise ValueError("Sélection USB ambiguë ou absente : préciser --serial et rendre le transport disponible")
    return usable[0]["adapter"], usable[0]["serial"]


def host_tools():
    """Use an installed SDK when its platform-tools are not already on PATH."""
    if shutil.which("adb") and shutil.which("fastboot"):
        return
    roots = [Path(value) for value in (os.environ.get("ANDROID_SDK_ROOT"), os.environ.get("ANDROID_HOME")) if value]
    roots.append(Path.home() / "Android" / "Sdk")
    for root in roots:
        path = root / "platform-tools"
        if (path / "adb").is_file() and os.access(path / "adb", os.X_OK):
            os.environ["PATH"] = str(path) + os.pathsep + os.environ.get("PATH", "")
            return


@exclusive_usb(root=lambda: ROOT)
def capture(adapter, serial):
    return transports.capture(adapter, serial)


def assemble(directory, device_id=None):
    report = analysis.analyze(directory)
    facts = report["observations"]
    candidates = report["candidate_profiles"]
    if device_id is None and len(candidates) == 1:
        device_id = candidates[0]["device"]
    work = planning.plan_from_report(report, device_id)
    device = load(device_id) if device_id else None
    stages = work["milestones"]
    blockers = [stage for stage in stages if stage["state"] != "hardware-verified"]
    # A deterministic hardware *description* fingerprint, not an attestation.
    tree = facts.get("device_tree", {})
    material = {"architecture": facts.get("architecture"), "board": facts.get("declared_board"),
                "hardware": facts.get("declared_hardware"), "partitions": facts.get("partition_hashes", {}),
                "compatible": tree.get("root_compatible", []), "memory": tree.get("memory_ranges", []),
                "controllers": tree.get("controllers", [])}
    if facts.get('pc'):
        material['pc_description_sha256'] = facts['pc']['description_sha256']
    fingerprint = hashlib.sha256(json.dumps(material, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    bindings = {entry["device_tree_node"]: entry["driver"] for entry in facts.get("bound_drivers", [])
                if entry["device_tree_node"]}
    controllers = []
    for controller in tree.get("controllers", []):
        controllers.append({**controller, "installed_driver": bindings.get(controller["node"])})
    context = facts.get("runtime_context", {})
    dependency_checks = [key for key in ("regulator_state", "clock_state", "pinmux_state", "pinconf_state", "gpio_state")
                         if not context.get(key, {}).get("available")]
    domains = coverage(facts, device_id)
    consumers = {}
    for item in controllers:
        for reference in item.get('dependencies',{}).get('references',[]):
            consumers.setdefault(reference['provider'],[]).append(
                {'node':item['node'],'property':reference['property']})
    return {"schema": 1, "kind": "ogen-device-lab", "generated_at_utc": datetime.now(timezone.utc).isoformat(),
            "hardware_description_sha256": fingerprint, "hardware_authenticated": False,
            "device_mutations": False, "installation_ready": False,
            "initial_scope": "full", "coverage": domains,
            "device": {"id": device_id, "name": device.name if device else "Périphérique à porter",
                       "status": device.status if device else "unknown",
                       "deployment_adapter": device.deployment.adapter if device else "unavailable"},
            "observations": facts, "issues": work["issues"], "controllers": controllers,
            "resource_consumers":consumers,
            "milestones": stages, "next_work": work["next_work"],
            "blockers": [{"id": item["id"], "acceptance": item["acceptance"], "state": item["state"]} for item in blockers],
            "missing_runtime_context": dependency_checks,
            "diagnostic_batches": batches(domains),
            "survey_manifest_sha256": report["survey_manifest_sha256"],
            "matched_firmware_rules": report["matched_firmware_rules"]}


STATES = {"missing": "À développer", "observed": "Observé", "host-tested": "Testé sur hôte",
          "hardware-verified": "Validé sur matériel"}


def html(report):
    def e(value):
        return escape(str(value), quote=True)
    facts = report["observations"]
    completed = sum(stage["state"] == "hardware-verified" for stage in report["milestones"])
    cards = "".join(f'<article><span>{e(key)}</span><strong>{e(value)}</strong></article>' for key, value in (
        ("Architecture déclarée", facts.get("architecture", "Inconnue")),
        ("Carte / SoC déclarés", f'{facts.get("declared_board", "?")} / {facts.get("declared_hardware", "?")}'),
        ("Jalons matériels du profil", f'{completed} / {len(report["milestones"])}'),
        ("Installation", "BSP requis")))
    stages = "".join(f'<li><div><b>{e(stage["id"])}</b><span class="{e(stage["state"])}">{e(STATES[stage["state"]])}</span></div>'
                     f'<p>{e(stage["acceptance"])}</p></li>' for stage in report["milestones"])
    controllers = []
    for item in report["controllers"]:
        dependencies = item.get("dependencies", {})
        refs = "".join(f'<li>{e(ref["property"])} → {e(ref["provider"])} {e(ref["arguments"])}</li>'
                       for ref in dependencies.get("references", []))
        gaps = "".join(f'<li>{e(gap["property"])} : {e(gap["reason"])}</li>' for gap in dependencies.get("decoding_gaps", []))
        controllers.append(f'<details><summary>{e(item["node"])}<small>{e(item.get("installed_driver") or "Pilote runtime non identifié")}</small></summary>'
                           f'<p>{e(", ".join(item["compatible"]))}</p><ul>{refs}{gaps}</ul></details>')
    issues = "".join(f'<li>{e(issue.get("code"))} — {e(issue.get("action", issue.get("reason", "À examiner")))}</li>'
                     for issue in report["issues"])
    missing = ", ".join(report["missing_runtime_context"]) or "Capture disponible"
    domains = "".join(
        f'<details><summary>{e(item["title"])}<small>{len(item["collected_probes"])} lectures complètes · {len(item["native_tests"])} tests natifs prévus</small></summary>'
        f'<p>À collecter ou compléter : {e(", ".join(item["missing_probes"]) or "Sources collectées")}</p><ul>'
        + "".join(f'<li>{e(test["id"])} · {"adaptateur à implémenter" if test["status"] == "not-implemented" else "implémenté, non exécuté par cette collecte"}</li>'
                  for test in item["native_tests"]) + "</ul></details>"
        for item in report.get("coverage", []))
    groups = "".join(
        f'<details><summary>{e(item["id"])}<small>{len(item["tests"])} tests · {len(item["implemented_tests"])} implémentés pour ce profil</small></summary>'
        f'<p>Dépendances : {e(", ".join(item["depends_on"]) or "Entrée du diagnostic")}<br>'
        f'Ressources à établir : {e(", ".join(item["required_resources"]))}</p><ul>'
        + "".join(f'<li>{e(test)}</li>' for test in item["tests"]) + "</ul></details>"
        for item in report.get("diagnostic_batches", []))
    shared = "".join(
        f'<details><summary>{e(provider)}<small>{len({c["node"] for c in consumers})} consommateurs déclarés</small></summary><ul>'
        + "".join(f'<li>{e(c["node"])} · {e(c["property"])}</li>' for c in consumers) + '</ul></details>'
        for provider, consumers in report.get('resource_consumers',{}).items()
        if len({c['node'] for c in consumers})>1 and any(c['property'].endswith('-supply') or c['property']=='power-domains' for c in consumers))
    usage = facts.get('storage_usage', {})
    mounted = "".join(f'<li>{e(item["mountpoint"])} · {e(item["filesystem"])} · '
                      f'{"lecture seule" if item["read_only"] else "monté en écriture"}</li>'
                      for item in usage.get('mounted_block_filesystems', []))
    configured_operations = "".join(f'<li>{e(item["mountpoint"])} · '
                          f'{e(", ".join(label for key, label in (("may_format", "formatage"), ("may_resize", "redimensionnement"), ("encryption_declared", "chiffrement")) if item[key]))}</li>'
                          for item in usage.get('configured_filesystems', [])
                          if any(item[key] for key in ('may_format', 'may_resize', 'encryption_declared')))
    storage = ('<details><summary>Utilisation des volumes par le système installé</summary>'
               f'<ul>{mounted or "<li>Montages non collectés.</li>"}</ul>'
               f'<p>Opérations prévues par sa configuration :</p><ul>{configured_operations or "<li>Non établies.</li>"}</ul>'
               f'<p>Sources à compléter : {e(", ".join(usage.get("gaps", [])) or "aucune dans cette capture")}. '
               'Cette observation couvre le contexte du collecteur et les fichiers lisibles ; elle ne donne pas la propriété d’un volume à OGEN.</p></details>') if usage else ''
    pc = facts.get('pc')
    pc_section = ''
    if pc:
        firmware = pc['firmware']
        rows = ''.join(f'<li>{e(item["role"])} · {e(item["address"])} · '
                       f'{e(item.get("installed_driver") or "pilote Linux indisponible")} '
                       '· pilote OGEN à intégrer</li>' for item in pc['pci'])
        work = ''.join(f'<li><b>{e(item["id"])}</b> : {e("; ".join(item["requires"]))}</li>'
                       for item in pc['port_plan']['work'])
        pc_section = ('<h2>Plateforme PC</h2><details open><summary>Firmware et contrôleurs observés</summary>'
                      f'<p>UEFI : {e(firmware["present"])} · Secure Boot : {e(firmware["secure_boot"])} · '
                      f'Setup Mode : {e(firmware["setup_mode"])}. Groupes IOMMU : {e(pc["dma"]["groups_observed"])} '
                      '(isolation native non validée).</p>'
                      f'<p>Proposition de profil de recherche : {e(pc["suggested_profile_id"])}. '
                      'Cette empreinte décrit la configuration et ne constitue pas une identité physique.</p>'
                      f'<ul>{rows or "<li>Aucun contrôleur PCI collecté.</li>"}</ul></details>'
                      f'<details><summary>Travaux de portage PC</summary><ul>{work}</ul></details>')
    graphics = facts.get("graphics", {})
    graphics_rows = "".join(f'<li>{e(g["node"])} · {e(g["family_claim"])} · déclaration DTB</li>' for g in graphics.get("gpus", []))
    graphics_claims = "".join(f'<li>{e(c.get("model", "Identifiant GPU déclaré"))} · système installé</li>' for c in graphics.get("claims", []))
    graphics_section = f'<h2>GPU et présentation</h2><div class="panel"><ul>{graphics_rows}{graphics_claims}</ul><p>Identité native : à mesurer. Accélération : non qualifiée.</p></div>'
    return f'''<!doctype html><html lang="fr"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>OGEN Device Lab</title><style>
:root{{color-scheme:dark;font:15px system-ui,sans-serif;color:#e5efee;background:#101718}}
body{{max-width:1100px;margin:48px auto;padding:0 24px}}header{{display:flex;align-items:center;gap:18px}}.mark{{border:2px solid #8cddc9;border-radius:50%;width:38px;height:38px;display:grid;place-items:center;color:#8cddc9}}
h1{{font-size:27px;margin:0}}h2{{font-size:20px;margin-top:40px}}p,small{{color:#a3b7b5;line-height:1.6}}.cards{{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:12px;margin-top:30px}}
article,details,.panel{{background:#d8fff205;border:1px solid #d8fff216;border-radius:18px;padding:20px}}article span,article strong{{display:block}}article span{{color:#a3b7b5;font-size:12px;margin-bottom:10px}}article strong{{font-size:17px}}ul{{padding-left:20px}}.stages{{list-style:none;padding:0}}.stages li{{padding:16px 0;border-bottom:1px solid #d8fff216}}.stages li div{{display:flex;justify-content:space-between;gap:14px}}.stages p{{margin:6px 0}}.hardware-verified{{color:#8cddc9}}.missing{{color:#e4b98b}}details{{margin:8px 0}}summary{{cursor:pointer;overflow-wrap:anywhere}}summary small{{display:block;margin-top:4px}}a{{color:#8cddc9}}footer{{margin:36px 0;color:#a3b7b5;font-size:12px}}@media(max-width:600px){{body{{margin-top:24px}}.stages li div{{display:block}}}}
</style><header><div class="mark">O</div><div><h1>OGEN Device Lab</h1><small>{e(report["device"]["name"])}</small></div></header>
<p>Collecte locale et analyse de portage. Les déclarations du système et du firmware restent distinctes des preuves matérielles.</p>
<section class="cards">{cards}</section><h2>Points à examiner</h2><div class="panel"><ul>{issues or '<li>Aucune contradiction supplémentaire détectée par ces contrôles.</li>'}</ul><p>Contexte manquant : {e(missing)}</p></div>
<h2>Inventaire initial complet</h2>{domains}{storage}{graphics_section}{pc_section}<h2>Essais regroupés par dépendances</h2><p>Les contrôles prêts sont regroupés dans une même session native. Une collecte ou une simulation ne valide aucun test matériel.</p>{groups}<h2>Alimentations et domaines partagés</h2>{shared or '<p>Aucun partage supplémentaire identifié dans les dépendances décodées.</p>'}<h2>Validation du portage</h2><ul class="stages">{stages}</ul><h2>Contrôleurs et dépendances</h2>{''.join(controllers)}
<footer><a href="report.json">Rapport JSON</a> · {e(report["generated_at_utc"])}<p>La détection ne valide pas automatiquement un pilote et ne modifie pas le téléphone.</p></footer></html>'''


def write(path, data):
    with Path(path).open("x", encoding="utf-8") as output:
        os.chmod(path, 0o600)
        output.write(data)


def run(args):
    started = time.monotonic()
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S.%fZ")
    directory = Path(args.output) if args.output else ROOT / "state" / "device-lab" / stamp
    directory.mkdir(mode=0o700, parents=True, exist_ok=False)
    selected = None
    try:
        if args.bundle:
            survey = Path(args.bundle)
        elif getattr(args,"usb_path",None):
            survey=bundle.create("usb-descriptors",transports.capture_usb(args.usb_path),directory/"capture")
        else:
            host_tools()
            adapter, selected = select(args.serial, args.transport)
            print("OGEN Device Lab · collecte groupée en lecture seule", flush=True)
            survey = bundle.create(adapter, capture(adapter, selected), directory / "capture")
        report = assemble(survey, args.device)
        report["elapsed_seconds"] = round(time.monotonic() - started, 3)
        report["survey"] = os.path.relpath(survey, directory)
        write(directory / "report.json", json.dumps(report, indent=2, ensure_ascii=False) + "\n")
        write(directory / "index.html", html(report))
        print("Rapport : " + str((directory / "index.html").resolve()))
        print("Installation : BSP à compléter · collecte et analyse terminées")
        return directory
    except Exception as error:
        detail = str(error).replace(selected, "[selected-device]") if selected else str(error)
        write(directory / "failure.json", json.dumps({"schema":1,"device_mutations":False,"error":detail}, indent=2)+"\n")
        raise


def main(argv=None):
    parser = argparse.ArgumentParser(description="OGEN Device Lab — collecter, analyser et préparer le portage")
    arguments(parser)
    args = parser.parse_args(argv)
    try:
        run(args)
        return 0
    except (ValueError, OSError, RuntimeError, subprocess.SubprocessError) as error:
        parser.exit(2, str(error).replace(args.serial, "[selected-device]") + "\n" if args.serial else str(error)+"\n")
