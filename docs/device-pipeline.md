# Découverte, portage et production par appareil

La chaîne hôte fonctionne sans profil préalable. Elle conserve une capture privée et vérifiable, permet de rejouer l'analyse hors ligne, prépare un profil de recherche et vérifie les contraintes connues d'une image avant un essai. Les sources restent dans `devices/support/discovery/` ; ce code n'entre ni dans le noyau, ni dans les applications.

[OGEN Device Lab](../tools/device-lab/README.md) regroupe cette chaîne dans un compagnon hôte : `python3 tools/device-lab/main.py inspect` effectue l'inventaire initial complet et produit un tableau de bord local. Chaque nouvel appareil conserve les treize domaines de couverture et le catalogue entier de tests, même sans profil connu. Les accès indisponibles et adaptateurs à implémenter restent visibles ; les seuls éléments manquants ne définissent jamais le périmètre initial.

```mermaid
flowchart LR
  USB[Transports et descripteurs USB] --> Survey[Capture groupée privée]
  Files[Originaux firmware locaux] --> Analysis[Analyse hors ligne]
  Survey --> Analysis
  Knowledge[Règles liées aux empreintes exactes] --> Analysis
  Analysis --> Research[Profil de recherche et dépendances]
  Research --> Checks[Compilation et contrôles hors ligne]
  Checks --> Admission[Alimentation et secours qualifiés]
  Admission --> Native[Diagnostic natif regroupé avec session]
  Native --> Evidence[Preuves et restauration vérifiée]
  Evidence --> BSP[BSP et pilotes validés]
  BSP --> Safety[Recharge native et reprise qualifiées]
  Safety --> Production[Paquet OS lié à la carte]
```

## Première capture

### Appareil qui exécute déjà Linux

Pour un PC, `python3 tools/device-lab/main.py discover-pc --output
state/device-lab/mon-pc` produit en une passe la capture, le tableau de bord et
le plan spécifique UEFI/ISA/PCI/IOMMU. Le [guide PC](pc-bringup.md) précise les
observations publiques, la relecture et les travaux nécessaires au démarrage.

Depuis la copie du dépôt sur cet appareil, sans élévation de privilèges :

```sh
python3 tools/device-lab/main.py collect-linux --output "$NEW_CAPTURE_DIRECTORY"
```

Importer ensuite ce dossier privé sur le poste du Lab et utiliser
`inspect --bundle "$SURVEY"`, puis `campaign attach --campaign "$CAMPAIGN"
--bundle "$SURVEY"`. La capture fonctionne sur Linux ARM64, x86_64 et RISC-V 64
bits. Cette portabilité concerne le collecteur hôte ; elle ne déclare pas un
noyau OGEN ni des pilotes natifs implémentés pour ces architectures.

Le collecteur lit une liste limitée de `/proc` et `/sys` : CPU/mémoire,
interruptions, DTB/configuration disponibles, PCI, ACPI, SMBIOS, état UEFI,
alimentation, DRM, entrées, blocs, USB, réseau, audio, vidéo, thermique et IIO.
Il ne lit pas `/dev`, ne parcourt pas les fichiers utilisateur et ne lie aucun
pilote. Les tables firmware sont bornées et vérifiées ; les informations de
firmware restent déclaratives. Les UUID, numéros de série et chaînes SMBIOS ne
sont pas projetés dans le rapport public.

Une source refusée, absente, trop grande ou incohérente reste explicite. Les
treize domaines et les dépendances non résolues restent présents. Un pilote
Linux observé n’est jamais marqué comme un pilote OGEN implémenté ou qualifié.
Comparer les identifiants de démarrage avant/après protège la cohérence d’une
capture ; cela n’authentifie pas le matériel.

### Transports USB existants

Les [admissions communes](device-safety.md) imposent l'ordre de qualification
avant tout nouvel essai physique, initialisation de données ou démarrage
permanent. Elles ne sont pas déduites de l'état déclaratif de `porting.json`.
Un blocage conserve l'inventaire, le développement hors ligne et les parcours
de restauration ; il n'entraîne pas un contournement du chargeur.

```sh
PATH="$ANDROID_SDK_ROOT/platform-tools:$PATH" python3 scripts/device.py discover --list
python3 scripts/device.py discover --transport adb-usb --serial "$DEVICE_SERIAL"
```

`--list` expose les sélecteurs ADB/Fastboot utilisables et les descripteurs USB, y compris pour un mode inconnu. Il ne lit pas les chaînes de numéro de série dans sysfs. Le sélecteur de transport affiché sert à la sélection explicite ; il n'est pas un identifiant de profil. Un mode USB non pris en charge exige un nouvel adaptateur nommé. Aucune commande de BootROM, DFU, Odin, déverrouillage ou redémarrage n'est essayée à partir d'un VID/PID.

L'adaptateur ADB observe le système préexistant, sans demander root. Il groupe les métadonnées dans une transaction, lit le DTB complet et la configuration compressée du noyau, puis compare un identifiant de démarrage avant/après. Les quatre transactions sélectionnées remplacent la collecte propriété par propriété après énumération. Les permissions déjà disponibles déterminent les lectures possibles ; une lecture refusée reste une lacune explicite. Les en-têtes et empreintes boot/recovery/LK sont des métadonnées ; les sauvegardes restaurables restent dans le workflow distinct `snapshot-boot`.

Le DTB brut peut contenir des arguments et identifiants du firmware : les captures vont sous `state/discovery/<date>/`, avec dossier privé et fichiers en lecture seule. Les blobs sont nommés par SHA-256 ; des liens physiques vers `state/discovery-blobs/` évitent de dupliquer les captures inchangées. Aucun dossier existant n'est remplacé. Les lecteurs bornent taille, durée, profondeur et nombre d'éléments, vérifient les empreintes et refusent les liens symboliques de blobs. Il n'y a ni extraction d'archive, ni commande shell fournie par un manifeste.

## Rejouer et préparer une carte

```sh
python3 scripts/device.py analyze-device --bundle "$SURVEY"
python3 scripts/device.py analyze-device --bundle "$SURVEY" --boot-image "$STOCK_BOOT" --firmware-image "$FIRMWARE"
python3 scripts/device.py prepare-device --bundle "$SURVEY" --id nouvelle-carte
python3 scripts/device.py port-plan --bundle "$SURVEY" --device nouvelle-carte
python3 scripts/device.py check-device-image --bundle "$SURVEY" --image "$CANDIDATE_IMAGE"
```

Ces opérations sont locales. `prepare-device` génère `device.json`, des observations normalisées et `porting.json`, toujours en état `research`, sans kernel ni adaptateur d'installation. Il préserve les profils existants. Les données exportées ne contiennent pas le DTB brut ni ses bootargs. Une architecture non reconnue, un boot moderne sans parseur, des tables ACPI manquantes ou un protocole inconnu produisent un travail d'adaptation ; aucun composant ARM64 n'est sélectionné par défaut.

Le lecteur DTB parcourt les nœuds sans liste MediaTek de chemins attendus. Il distingue `reg`, réservations fixes et demandes d'allocation. Une fenêtre `alloc-ranges` ne devient jamais une allocation. Les traductions de bus absentes ou non implémentées restent inconnues. Les noms de nœuds, caractéristiques commerciales et valeurs du noyau installé sont des déclarations ; les contradictions restent visibles. Les candidats de pilotes indiquent du code existant à examiner, jamais une validation de contrôleur.

`devices/knowledge/` conserve les particularités de firmware avec une empreinte exacte et des liens vers leurs preuves. Le chargeur T40 connu expose notamment sa fenêtre minimale de lecture DTB : l'outil rejette hors ligne l'ancien petit diagnostic qui débordait la partition. Une autre empreinte de firmware n'hérite pas de cette règle. Une réutilisation des jalons matériels d'une carte exige également les empreintes d'origine liées dans son plan. Aucun de ces résultats n'active le déploiement ; le catalogue BSP et les contrôles des paquets restent indépendants.

## Regrouper les mesures natives

Device Lab répartit tous les contrats de tests entre huit groupes dépendants, avec leurs ressources nécessaires et leur disponibilité réelle par adaptateur. `verify` agrège les contrôles hors matériel ; `trial` transmet explicitement au workflow natif de confiance après leur réussite. L'inventaire ne peut pas lancer un essai ou un déploiement. Les détails et commandes figurent dans le [guide du compagnon](../tools/device-lab/README.md).

Les workflows USB de mutation prennent un verrou exclusif sur le numéro de série physique sélectionné, commun à ADB/Fastboot et aux profils. Deux processus OGEN ne peuvent donc pas entrelacer essai et restauration. Le fichier de verrou est privé, ne contient pas le numéro de série et reste en place pour éviter les courses sur les inodes ; le noyau hôte libère le verrou après une interruption de processus. Les outils externes invoqués directement restent hors de ce protocole.

`probe-restore --wait-seconds 900` peut attendre le retour physique de la tablette. La reprise accepte un journal d'essai ou de restauration interrompue ; une relecture complète vérifiée résout uniquement les journaux de la même chaîne et du même original. Si ADB montre que boot et recovery correspondent déjà aux originaux, la reprise termine la vérification sans nouveau flash ni redémarrage. Une partition boot différente arrête la reprise avant toute nouvelle écriture.

Les capacités d'un diagnostic sont choisies avant de démarrer, à partir de ressources établies pour la carte. Un programme n'explore pas arbitrairement le MMIO pour identifier du matériel inconnu. Le contrôle mémoire T40 groupe l'entrée CPU, le timer, l'inventaire réservé et dix sondes de traduction dans une seule exécution. Il utilise le constructeur de tables de 4 Kio testé sous QEMU ; ses accès restent dans la fenêtre du diagnostic et les ressources firmware déjà observées. Les allocations générales non résolues ne deviennent pas de la RAM libre.

Chaque préparation de ce contrôle incorpore un nouveau contexte de 128 bits dans le binaire. L'emballeur en extrait l'identifiant et le lie aux empreintes de l'image. Le collecteur refuse une session déjà présente et délimite ses enregistrements avant d'interpréter les jalons. Ce mécanisme évite de confondre une vieille trace avec le nouvel essai ; il ne constitue pas une attestation cryptographique du matériel.

```sh
python3 devices/mt6763-tablet/port.py package-memory \
  --snapshot "$TABLET_SNAPSHOT" --output target/device-probe-trace/memory-check.img
python3 devices/mt6763-tablet/port.py verify-memory \
  --image target/device-probe-trace/memory-check.img --dtb "$TABLET_SNAPSHOT/runtime.dtb"
```

La préparation vérifie formatage/Clippy, ELF réel, segments W^X, garde de pile, bornes et session. Le modèle `memory_qemu.py` exécute le binaire préparé en EL1 puis EL2 avec les données de la carte comme entrées de modèle ; il ne simule pas ses contrôleurs physiques et conserve explicitement ce statut dans son rapport. Le lancement USB reste un essai recovery distinct, avec intention durable avant écriture, signal de manipulation avant le journal postérieur au redémarrage, restauration obligatoire et relecture complète.

La production complète nécessite ensuite les pilotes, l'isolation et leurs preuves matérielles, puis une image versionnée propre à la carte. La capture et la préparation rendent ces étapes reproductibles ; elles ne génèrent pas automatiquement les pilotes d'une puce inconnue.

Le registre `devices/support/deployment_adapters.py` sélectionne uniquement des implémentations hôte de confiance. Les adaptateurs de découverte ne deviennent pas des installateurs. QEMU conserve son adaptateur de production actuel ; un futur adaptateur physique doit fournir validation, staging et récupération avant d'être enregistré. Un nom ou une commande ajoutée au JSON d'une carte n'ajoute aucune implémentation.
