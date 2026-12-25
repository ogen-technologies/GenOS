# Référence virtuelle PC x86-64 UEFI

Ce BSP accepte seulement QEMU q35/OVMF, un CPU et 512 Mio. Il refuse les CPU
physiques avant tout accès aux ressources q35. Le [statut commun](../../docs/pc-bringup.md)
sépare chaque aptitude implémentée de sa preuve virtuelle et des admissions
physiques, toujours absentes pour cette référence.

```sh
source scripts/env.sh
python3 scripts/device.py pc-status
python3 scripts/run_pc.py --no-build
python3 tools/device-lab/main.py pc-bundle inspect --bundle "$PC_BUNDLE"
python3 tools/device-lab/main.py pc-bundle run --bundle "$PC_BUNDLE"
```

Le lancement local `run_pc.py` conserve son disque de développement ; la
consommation d'un bundle crée un disque jetable séparé. Aucun paquet ne contient
de données privées, de varstore OVMF ou d'autorité à approuver automatiquement.
Le [guide de distribution](../../docs/pc-bringup.md#distribuer-une-version-pc-sans-reconstruire-chez-le-consommateur)
décrit export, preuve source, autorités externes et version de déploiement.

Les tests existants sont `smoke_pc.py` (normal, isolation/CPL3, Notes réelle,
entrées et réseau), `smoke_pc_usb.py` (BOT/HID/hub, bornes, retrait et refus),
et `smoke_pc_secure_boot.py` (autorité éphémère OVMF uniquement). Les rapports
de référence vont sous `artifacts/` ; les origines/hashs et le périmètre des
preuves sont vérifiés avant réutilisation. `check_pc_bundle.py --prepared …
--qemu` répète le normal FirstRun à partir du bundle importé et vérifie les
signatures externes avec des clés jetables. Il ne compile pas le kernel et
ne manipule aucun matériel réel.

Une évolution de ces outils ne qualifie pas un PC physique. Aucun adaptateur
d'installation physique, sélecteur externe A/B, IOMMU, reset ACPI qualifié,
watchdog ou autorité de production n'est fourni par ce BSP. Les capacités
encore manquantes restent visibles dans `pc-status`. Aucun essai ne change
Secure Boot, PK/KEK/db ou une partition de l'hôte.
