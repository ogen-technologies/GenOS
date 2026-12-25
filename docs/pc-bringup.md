# Inventaire PC et préparation d'un port OGEN

Le mode fenêtré partage les services et les scènes applicatives du système.
Le démarrage sur un PC physique exige aussi une architecture CPU, un contrat
firmware et des pilotes propres au matériel. Le BSP `qemu-x86-64-uefi` ajoute
un noyau x86-64 natif sous QEMU q35/OVMF. Un relevé Linux ne qualifie toujours
aucun contrôleur physique et ne rend aucun volume installable.

## Collecter une fois, travailler hors ligne

Sur le PC à inventorier, depuis son Linux existant :

```sh
python3 tools/device-lab/main.py discover-pc --output state/device-lab/mon-pc
```

`python3 scripts/device.py discover-pc` expose la même opération. Le répertoire
doit être nouveau. La commande conserve la capture privée, son manifeste et les
blobs hachés, un tableau de bord `index.html`, `report.json` et `port-plan.json`.
Elle réutilise le collecteur Linux, le vérificateur de capture et le rapport
Device Lab communs. Aucun programme externe, accès USB, élévation, montage ou
accès à `/dev` n'est lancé.

Le relevé se rejoue ensuite sans reconnecter ni relire le PC :

```sh
python3 tools/device-lab/main.py discover-pc \
  --bundle state/device-lab/mon-pc/capture \
  --output state/device-lab/mon-pc-relecture
python3 scripts/device.py port-plan --bundle state/device-lab/mon-pc/capture
python3 scripts/device.py prepare-device \
  --bundle state/device-lab/mon-pc/capture --id pc-modele-revision
```

Le profil généré reste `research`, sans noyau sélectionné ni adaptateur
d'installation. Son identité doit désigner le modèle et sa révision vérifiés.
Le rapport propose un identifiant à partir d'une empreinte de configuration
non secrète ; cette empreinte n'est pas une identité d'unité ou une attestation.

## Observations structurées

Les treize domaines et les contrats de tests du Lab restent présents. Le
rapport PC complète la projection technique par les informations suivantes :

| Domaine | Observations et limites |
| --- | --- |
| CPU | ISA déclarée, compte logique/présent/en ligne, famille et révision, intersection des fonctionnalités des cœurs décrits ; pas de numéro de série CPU |
| Mémoire | Capacité déclarée par Linux, régions et zones disponibles dans la capture ; propriété firmware/DMA non validée |
| Firmware | Présence UEFI, Secure Boot et Setup Mode décodés depuis efivarfs, tables ACPI vérifiées en longueur/somme de contrôle, structures SMBIOS sans chaînes ni UUID |
| PCI | Adresses topologiques, VID/PID, classe/révision/sous-système, plages de ressources déclarées, IRQ Linux, pilote lié et groupe IOMMU ; distinction stockage/GPU/réseau/audio/USB |
| DMA | Groupes IOMMU observés ; leur présence ne prouve ni activation ni isolation OGEN |
| Affichage | Connecteurs et modes DRM, pilote lié, contrôleur GPU PCI ; aucune supposition de backend natif à partir du nom Linux |
| Stockage | Nœuds, taille en octets depuis secteurs de 512 octets, secteur logique, lecture seule et média amovible ; aucune propriété de volume accordée |
| Périphériques | USB, entrées, réseau, son, vidéo, thermique, alimentation et IIO dans leurs listes de champs autorisées |

Les valeurs `SecureBoot` et `SetupMode` comportent quatre octets d'attributs
efivarfs suivis d'un booléen. Une source refusée reste `unknown`, jamais `false`.
Un booléen malformé est rejeté ; Secure Boot et Setup Mode tous deux actifs
restent une contradiction visible. Les plages CPU qui se chevauchent ou
dépassent 4 096 CPU sont rejetées sans expansion d'une liste arbitraire.

L'empreinte technique couvre CPU/ISA, déclaration mémoire, contrôleurs PCI et
tables ACPI. Elle distingue deux PC sans DTB, contrairement à une empreinte
fondée uniquement sur leur architecture. Elle exclut les dates de collecte,
l'identifiant de démarrage et le nombre de CPU momentanément en ligne. Les
identifiants privés de disque, adresses réseau, UUID et chaînes SMBIOS ne sont
jamais publiés. Les captures brutes restent privées et peuvent contenir des
identifiants du firmware ; partager seulement la projection normalisée.

Le collecteur borne les sources, les énumérations et la lecture totale à
8 Mio et 8 192 lectures. La fenêtre coopérative de 30 secondes est vérifiée
avant et après chaque lecture ; ce n'est pas une garantie de délai dur face
à un noyau ou fichier sysfs bloqué. Les fichiers spéciaux et les liens qui
sortent de la racine de collecte sont refusés. Les tests injectent une racine
de fichiers synthétiques, sans remplacer le contexte matériel réel.

## Passer de l'observation au port

Le plan PC conserve chaque travail matériel en état non implémenté pour la
machine. Pour x86_64, il nomme explicitement entrée UEFI et sortie des services
du firmware, pagination, GDT/TSS/IDT, APIC/IOAPIC, horloge monotone et isolation
utilisateur/syscalls. Les tables ACPI et les BAR/IRQ devront être vérifiées dans
le contrat du futur BSP avant tout accès. Aucun balayage de registres n'est
généré à partir du relevé.

Les autres travaux dépendent des contrôleurs observés : stockage NVMe/AHCI,
USB hôte, entrées, scanout/GPU, son et réseau, avec propriété DMA, interruptions,
arrêt et révocation. UEFI/GOP peut fournir le premier affichage ; il ne constitue
pas une accélération GPU. Un pilote Linux lié demeure une observation utile,
jamais une implémentation Rust OGEN automatiquement sélectionnée.

L'essai initial devra utiliser un média de démarrage jetable et préserver le
menu firmware et le secours indépendant. Une installation sur un volume
interne passe ensuite par les [admissions Device Lab](device-safety.md), la
propriété explicite de ce volume, une image signée liée à l'architecture/carte
et une restauration vérifiée. `discover-pc`, `port-plan` et `prepare-device`
n'accordent aucun droit d'écriture et ne produisent pas d'installateur.

## Vérifications

`scripts/test_discovery_pc.py` couvre captures anciennes, CPU hétérogènes,
bornes, contradictions, sources UEFI refusées, PCI malformé, intégrité des
captures, description distincte des PC, relecture sans transport, tableau de
bord et refus de compiler/déployer le profil de recherche. Les tests existants
de découverte Linux, de chaîne de portage et du rapport Device Lab restent
applicables. Une collecte de l'hôte valide la lecture réelle ; elle ne valide
aucun pilote OGEN ni un démarrage natif PC.

## Référence exécutable x86-64

```sh
source scripts/env.sh
cargo build --locked --offline -p gen-pc-image -p gen-pc-bundle
python3 scripts/run_pc.py
```

`./ogen-qemu pc` charge l’environnement et construit aussi le signataire de
fixture nécessaire au premier démarrage. Le raccourci et `run_pc.py` utilisent
maintenant Full HD **1920×1080**, avec une interface logique **1280×720 à 150 %**.
`python3 scripts/run_pc.py --screen 1280x800` conserve le mode natif précédent.
`--no-build` réutilise l’image vérifiée de la résolution choisie ; `--dry-run`
affiche la géométrie sans démarrer de VM. Le coffre PC existant est conservé.

La première cible est `pc-q35-10.2`, un cœur, 512 Mio, UEFI/OVMF et GOP CPU
1280×800. Le code Rust du chargeur vérifie le noyau ELF x86-64 avec ML-DSA-65
avant chargement, contrôle les segments W^X et l'entrée, réserve la mémoire
puis quitte les services firmware. Le noyau installe ses propres tables de
pages, GDT/TSS/IDT, APIC et horloge. Les applications ELF utilisent CPL3 et une
porte `int 0x80` contrôlée ; les ELF ARM et x86 sont admis explicitement.

Le chargeur ne récupère pas de mémoire ACPI : la fenêtre BSP est réservée à
32–312 Mio et l'amorçage échoue si le firmware ne peut pas la céder entière.
Elle sépare noyau/BootInfo (32–96 Mio), heap (96–208 Mio), DMA (208–272 Mio),
compositeur CPU (32 Mio) et heap de présentation UI (8 Mio). Les piles gardent
leurs pages de garde. Les BAR PCI utilisent des adresses 64 bits et des
apertures contrôlées ; aucun BAR ne peut remplacer un mapping RAM privé.
Les domaines Linux étendus, notamment ceux de VMD, restent des observations,
sans équivalence implicite avec les segments PCI natifs.

Le disque virtuel normal est un fichier OGEN privé de 64 Mio, distinct du média
EFI en lecture seule. Le lanceur refuse les liens symboliques et les fichiers
hors bornes ; il n'accepte aucun périphérique bloc. Les variables OVMF sont une
copie privée jetable. La clé de signature du noyau de cette recette est une
clé **de fixture QEMU** ; elle ne représente aucune autorité de production.
La vérification ML-DSA dans le chargeur et l'authentification PE de ce chargeur
par Secure Boot sont deux maillons distincts. Seules les preuves enregistrées
peuvent indiquer qu'un maillon a réellement été exercé.

Les pilotes de référence PCI VirtIO couvrent bloc, entrées, réseau et entropie.
Les variantes `pc-e1000e`, `pc-rdseed` et `pc-external-selftest` sont des essais
explicites, pas des profils installables. Elles préparent respectivement
l'Ethernet Intel 82574L, l'instruction RDSEED et l'USB xHCI/hubs/HID/BOT/SCSI.
Le stockage USB exige une route, un VID/PID, une capacité et une sentinelle
exactes ; il expose seulement les secteurs après cette sentinelle, ne réessaie
pas les écritures incertaines et retire le contrôleur en cas d'échec. UAS et
les protocoles propriétaires restent refusés.

Le code CPU GOP présente une surface conservée, avec les mêmes dommages et
contrats UI que les BSP ARM. Il ne fournit aucune accélération GPU native.
Le réseau VirtIO n'est pas un pilote Ethernet de PC physique. La source RDSEED
est sélectionnée explicitement et refuse une fonctionnalité absente ou épuisée ;
il n'existe aucun repli vers l'heure, un identifiant ou un générateur non sûr.

## Distribuer une version PC sans reconstruire chez le consommateur

Le producteur dispose du compilateur et des outils de vérification installés
depuis le dépôt de confiance :

```sh
source scripts/env.sh
cargo build --locked --offline -p gen-pc-image -p gen-pc-bundle -p gen-update-tool
python3 scripts/device.py package --device qemu-x86-64-uefi --no-build
```

Le paquet `.pc.tar.gz` v2 contient le chargeur `BOOTX64.EFI`, l’ELF complet
`kernel.elf` pour GDB, le payload `kernel.boot.elf`, sa signature ML-DSA et sa clé
publique, les contrats et la provenance du build original. La borne EFI reste
32 Mio. Le producteur retire seulement les données non chargées en fin d’ELF
et les références de table de sections hors `PT_LOAD` ; il conserve entrée,
flags, adresses, alignements, tailles fichier/mémoire et tous les octets chargés.
`kernel-payload.json` lie les deux fichiers et chaque segment par SHA-256.
Le vérificateur Rust réutilise exactement la même transformation canonique
avant d’admettre la signature du payload et sa présence dans le PE. Il refuse
une modification de code, de données ou de droits, même si les hashes externes
du paquet ont été recalculés. Un en-tête lui-même chargé ne peut être réécrit.
Les paquets v1 sans transformation restent lisibles ; ils ne peuvent se
déclarer v2 sans fournir les deux fichiers supplémentaires et leur contrat.

Son manifeste lie chaque fichier, la version embarquée, l'ISA, le BSP et
l'affichage. Le contenu est immuable ; une nouvelle exportation des mêmes
entrées gelées produit les mêmes octets. Il ne contient aucun coffre, variable
OVMF, certificat à approuver, exécutable hôte ou clé privée.

Le consommateur utilise les outils Device Lab/verificateurs de confiance et
QEMU/OVMF déjà installés. Il n'a besoin ni de Cargo ni d'un signataire :

```sh
python3 tools/device-lab/main.py pc-bundle inspect --bundle "$PC_BUNDLE"
python3 tools/device-lab/main.py pc-bundle run --bundle "$PC_BUNDLE"
# Même propriétaire de déploiement :
python3 scripts/device.py deploy --device qemu-x86-64-uefi --package "$PC_BUNDLE"
```

Les noms, types, tailles, décompression, doublons, JSON, empreintes et liaisons
de cible sont contrôlés avant de préparer des fichiers privés connus. Le
vérificateur Rust contrôle le PE x86-64 EFI, ses sections, l'ELF W^X et la
signature ML-DSA, puis la présence exacte des entrées signées dans le PE.
Aucun chemin ni outil issu de l'archive n'est exécuté. Une version explicite
plus ancienne reste utilisable après changement de version du checkout si le
BSP, l'ISA et l'affichage sélectionnés restent compatibles ; les autres
liaisons ne sont pas relâchées. Le lancement crée un disque de preview neuf,
effacé à la fermeture, et ne touche pas au coffre de développement existant.

Le mode par défaut est **preview QEMU**, sans authentification d'un éditeur.
La signature kernel incluse ne s'accorde pas sa propre autorité physique.
Pour une distribution authentifiée, le producteur fournit un PE déjà signé
hors de l'exporteur : `pc-bundle export --signed-loader … --efi-certificate …
--efi-pin …`. L'outil ne reçoit jamais la clé privée EFI. L'enregistrement
`releases register --pc-bundle … --sequence …` archive le **bundle entier**
avec la provenance séparée du kernel ; les métadonnées TUF existantes doivent
signer ce hash et cette taille, et non seulement l'ELF.

L'inspection/lancement authentifié exige `--attestation`, `--publisher-root`,
`--publisher-pin`, `--efi-certificate` et `--efi-pin`, fournis par une politique
externe. Le vérificateur TUF partagé et `sbverify` appliquent ces autorités.
Un certificat ou une racine ajoutés à l'archive ne peuvent établir la confiance.
Cette inspection est une vérification explicite de preview ; elle ne remplace
pas le checkpoint durable d'un futur service de mise à jour.
Les promotions PC `candidate`/`stable`, les accès aux disques physiques et les
écritures firmware restent fermés. Un paquet authentifié n'est pas une admission
matérielle ni un installateur USB.

Les détails de qualification restent dans
[`devices/qemu-x86-64-uefi/DEVICE_LAB.md`](../devices/qemu-x86-64-uefi/DEVICE_LAB.md).

## Portage du PC physique identifié

Le [dossier ASUS TUF Gaming F15 FX506HE](../devices/asus-tuf-f15-fx506he/DEVICE_LAB.md) détaille les contrôleurs réellement observés, le câblage des deux écrans, le parcours VMD/NVMe et les étapes nécessaires au portage natif. Le profil de recherche se consulte avec `python3 scripts/device.py info --device asus-tuf-f15-fx506he`.

La sonde EFI autonome et le lecteur NVMe du noyau ont des chemins distincts. La première décrit la plateforme avec les services du firmware. Le second exploite ses propres files PCIe après la sortie des services UEFI. Les deux s’exercent avec des appareils virtuels dans le dossier du portage.

Le scanner affiche les besoins de chaque contrôleur ; il ne fabrique ni pilote
ni attestation. Les preuves sous `artifacts/ecosystem-next/pc-proofs/` lient le
BSP, le binaire exact et un essai QEMU. La projection
`devices.support.pc_qualification.status()` distingue code implémenté, essai
virtuel qualifié et installation physique ; les deux dernières colonnes
physiques restent fausses tant qu'un vrai matériel et ses admissions manquent.
La présence de groupes IOMMU sous Linux et la désactivation du bus mastering
ne constituent pas une isolation DMA OGEN. Aucun profil physique ne sera
qualifié sans cet élément et sans secours indépendant vérifié.

Une première installation physique doit rester sur un support externe dédié,
avec images A/B signées, compteur de version/anti-retour, essai candidat et
retour vérifié. Les disques internes, PK/KEK/db et réglages Secure Boot sont
préservés. Un éventuel enrôlement manuel de confiance est une opération
firmware distincte ; aucun collecteur, test générique ou lanceur ne le réalise.

Références matérielles : [Intel82574 rev3.3](https://www.mouser.com/pdfdocs/82574datasheet.pdf),
[QEMU e1000e](https://github.com/qemu/qemu/blob/v10.2.1/hw/net/e1000e_core.c),
[VirtIO1.2](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html),
[UEFI2.11](https://uefi.org/specs/UEFI/2.11/).
