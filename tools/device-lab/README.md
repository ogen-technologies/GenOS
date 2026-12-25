# OGEN Device Lab

Compagnon hôte commun pour inventorier, qualifier, calibrer et préparer le
portage d'OGEN. Il fonctionne sans profil préalable. Les règles et outils communs
sont ici ; les informations, procédures et résultats propres à un périphérique
sont dans son dossier `devices/<identifiant>/`.

L'[index des périphériques](../../devices/README.md) mène à chaque environnement.
Chaque dossier possède son README, son guide `DEVICE_LAB.md`, ses contrats de
portage et son guide d'installation quand un adaptateur existe. Les protocoles
partagés restent dans [`devices/support/`](../../devices/support/),
[`devices/lab-agent/`](../../devices/lab-agent/) et
[`devices/volume-contract/`](../../devices/volume-contract/).

Les [campagnes et la bibliothèque d’images](../../docs/device-campaigns.md)
relient captures, diagnostics et versions dans un dossier par carte et unité.
`campaign --help` expose collecte groupée, préparation hors ligne et reprise
explicite ; `images --help` expose l’archivage dédupliqué. L’atelier affiche leur
progression sans relancer de mesure à l’ouverture de la page.

## Atelier et sélection

```sh
python3 tools/device-lab/main.py list
python3 tools/device-lab/main.py serve
# Pour une carte déjà identifiée :
python3 tools/device-lab/main.py serve --device "$DEVICE_ID" --serial "$DEVICE_SERIAL"
```

Ouvrir **http://127.0.0.1:8766**. Le chargement de la page ne déclenche aucun accès
USB. La sélection reste explicite avec plusieurs appareils. L'atelier affiche les
actions disponibles, leurs prérequis et le journal du travail courant ; une
capacité sans pilote/adaptateur reste indisponible.

Le serveur est limité à la boucle locale, avec contrôle d'origine, jeton de
session et actions typées. Aucun shell ni choix libre de partition n'est exposé.
Les journaux restent privés. Fermer le navigateur ne coupe pas le processus de
restauration ; le verrou USB couvre la même unité à travers ses changements de mode.

### Maintenance d'un système déjà installé

`maintenance` utilise uniquement les actions enregistrées dans l'adaptateur de
la carte. Une sélection inconnue ou une commande OEM libre est refusée. Le
parcours de référence et ses conditions sont documentés dans le guide du
périphérique ; ce n'est pas un autre chemin de flash ou d'admission.

```sh
python3 tools/device-lab/main.py maintenance --device "$DEVICE_ID" \
  --serial "$DEVICE_SERIAL" --journal "$INSTALL_JOURNAL" --action inspect
```

Quand l'adaptateur le prévoit, `reference-recovery` demande une seule transition
vers le secours conservé, après résolution des restaurations en attente. L'intention
est durable avant la commande ; un acquittement ne prouve pas l'arrivée. `finish`
constate le retour réel en maintenance et archive les mesures sans redémarrer.
Un accès ADB non autorisé ou un mode sideload ne sont pas un canal de télémétrie.
La maintenance ne qualifie pas automatiquement la charge et n'autorise aucune
nouvelle installation.

L'action `identify`, lorsqu'elle est enregistrée, conserve une observation de
l'unité et du firmware en lecture seule. Son adaptateur vérifie les valeurs et
la stabilité de la sélection USB. Ce reçu d'identité n'accorde aucun droit de
flash et ne transforme pas les identifiants USB en attestation matérielle.

Quand la carte expose `refresh-fastboot`, cette action redémarre une seule fois
son mode de maintenance pour renouveler les mesures figées au démarrage. Le
collecteur exige une disparition USB, une nouvelle énumération sur le même port
et l'identité attendue. Un acquittement seul ne rend pas les mesures fraîches ;
un retour incertain conserve la demande ouverte sans réessai automatique.
Cette action ne remplace pas une qualification de recharge.

`reference-probe` permet à une carte d'enregistrer un collecteur borné exécuté
dans son environnement de secours conservé. La préparation et l'envoi sont
séparés ; un adaptateur absent refuse la commande. Ce parcours ne reçoit pas
d'image arbitraire et ne remplace pas un firmware. Les contraintes du conteneur,
la procédure physique, les mesures et leur interprétation appartiennent au
guide de chaque périphérique. Une réussite du transport n'accorde aucune
qualification matérielle. Consulter `reference-probe --help` pour les arguments.

## Inventorier un nouvel appareil

Pour inventorier le PC Linux local et préparer son portage, sans USB ni sudo :

```sh
python3 tools/device-lab/main.py discover-pc --output state/device-lab/mon-pc
```

La même capture alimente le rapport hors ligne, les treize domaines et un plan
PC dédié : CPU/ISA, UEFI/Secure Boot, ACPI/SMBIOS, PCI, IOMMU, GPU, stockage et
périphériques. Rejouer une capture avec `discover-pc --bundle ... --output ...`
évite toute nouvelle lecture physique. Le [contrat PC](../../docs/pc-bringup.md)
décrit les bornes, les champs privés exclus et les étapes natives encore
nécessaires ; cette commande ne constitue pas une installation x86_64.

Sur l'hôte Linux, utiliser Python 3 et les outils ADB/Fastboot déjà installés pour les transports correspondants. Le SDK placé dans `ANDROID_SDK_ROOT`, `ANDROID_HOME` ou `~/Android/Sdk` est reconnu automatiquement.

```sh
python3 tools/device-lab/main.py list
python3 tools/device-lab/main.py inspect
# Plusieurs appareils : sélectionner celui à examiner.
python3 tools/device-lab/main.py inspect --serial "$DEVICE_SERIAL"
```

`make device-lab` et `python3 scripts/device.py lab` appellent le même backend. Sans sélecteur, un seul appareil ADB/Fastboot utilisable doit être présent. `--device` est facultatif : l'inventaire complet est exécuté même sans correspondance dans le catalogue. Un nom commercial ne suffit pas à identifier une carte.

Chaque collecte produit `state/device-lab/<date>/index.html`, `report.json` et une capture privée. Ouvrir `index.html` dans le navigateur : le tableau de bord fonctionne hors ligne, sans JavaScript ni service distant. La collecte ne redémarre pas l'appareil, n'élève pas ses droits et n'écrit pas ses partitions.

Le relevé de stockage inclut les montages visibles depuis le collecteur et jusqu'à huit fichiers de configuration `fstab` lisibles, de 7 680 octets chacun au maximum. Une source absente, trop grande ou incomplète reste un manque explicite. Le rapport distingue volumes montés, formatage/redimensionnement prévus et chiffrement déclaré, sans exporter les lignes brutes. Cela évite de confondre un volume `cache` monté et reformatable avec un espace disponible pour OGEN. Même une collecte complète ne prouve pas la propriété exclusive d'un volume ; aucun démontage, formatage ou droit d'écriture n'en découle.

### Couverture systématique

Les treize domaines restent présents dans chaque rapport, même si aucune source n'est accessible :

| Domaine | Informations et contrats à établir |
| --- | --- |
| Identité | Architecture, CPU, fonctionnalités ISA et SoC déclarés, confirmation native |
| Amorçage | ABI, chargeur, formats, empreintes, retour de contrôle et récupération |
| Mémoire | RAM, réservations, traductions, cache, W^X, gardes, DMA |
| Interruptions | Contrôleurs, parents et specifiers bruts, timer, acquittement |
| Alimentation | PMIC/régulateurs, horloges, batterie, charge, boutons, watchdog, veille |
| Affichage | Dalle, topologie DRM/framebuffer, dimensions, format, synchronisation, GPU |
| Entrées | Pilote lié, bus, broches, GPIO/reset, alimentation, microcode, calibration |
| Stockage | Contrôleurs, géométrie des blocs, partitions, volume possédé et chiffrement |
| USB | Descripteurs, rôles, protocoles, intégrité et reprise après déconnexion |
| Radios | Modem, Wi-Fi, Bluetooth, GNSS, firmware et révocation des accès |
| Multimédia | Caméras, audio, micro, bornes des flux et permissions |
| Capteurs | Contrôleurs, thermique et comportement en charge |
| Sécurité | Source d'entropie, isolation, IOMMU, cycle des clés, première configuration |

ADB groupe les métadonnées dans une transaction encadrée. Le DTB complet et la configuration compressée du noyau d'origine sont conservés séparément ; un identifiant de démarrage comparé au début et à la fin contrôle la cohérence. Les liaisons de pilotes sont recherchées sur tous les bus exposés. Les états des horloges, régulateurs, interruptions, pinmux et pinconf, les topologies et les journaux matériels filtrés sont collectés ensemble. Les valeurs texte de configuration du noyau, les bootargs et les blobs bruts restent privés ; seules les fonctionnalités `CONFIG_*=y/m` sont normalisées pour le rapport.

Les refus, limites de taille et sources absentes restent explicites. Un échec de métadonnées ne supprime pas le DTB indépendant. Une donnée tronquée n'est pas comptée comme complète. Certains appareils exposent leurs caméras ou leurs capteurs par des interfaces propriétaires ; l'absence de V4L2/IIO indique alors une source indisponible, pas l'absence du matériel.

Pour un mode USB inconnu, effectuer une lecture passive des descripteurs :

```sh
python3 tools/device-lab/main.py inspect --usb-path "$USB_PATH"
```

Le chemin vient de `list`. Les descripteurs ne permettent pas de déduire l'architecture ou d'exécuter un protocole constructeur inconnu. Les accès manquants apparaissent dans les treize domaines et demandent un adaptateur de lecture approprié.

## Analyser sans reconnecter

```sh
python3 tools/device-lab/main.py inspect --bundle "$SURVEY"
python3 scripts/device.py prepare-device --bundle "$SURVEY" --id nouvelle-carte
```

`SURVEY` désigne le dossier `capture/` contenant `manifest.json`. L'analyse est locale et ne touche pas USB. Les blobs vérifiés sont dédupliqués par SHA-256 ; les captures et rapports existants ne sont jamais remplacés. Le profil généré reste en recherche, sans autorisation d'installation. L'empreinte de description matérielle n'est pas une attestation d'identité physique.

## Vérifications, calibration et mesures

Le catalogue de couverture décrit les contrats à établir, leurs dépendances et
les ressources nécessaires. Il distingue tests implémentés et mesures réellement
réussies sur l'unité sélectionnée. Les contrôles compatibles peuvent partager une
session native ; aucune règle commune n'impose un redémarrage par test.

```sh
python3 tools/device-lab/main.py verify --device "$DEVICE_ID" \
  --image "$FRESH_NATIVE_IMAGE" --snapshot "$ORIGINAL_SNAPSHOT" \
  --bootloader-image "$EXACT_BOOTLOADER_IMAGE"
python3 tools/device-lab/main.py calibrate --device "$DEVICE_ID" \
  --serial "$DEVICE_SERIAL" --kind touch
python3 tools/device-lab/main.py probe --device "$DEVICE_ID" \
  --serial "$DEVICE_SERIAL" --kind "$REGISTERED_MEASUREMENT" \
  --calibration-profile "$CALIBRATION_PROFILE"
```

Les méthodes, durées, gestes, partitions autorisées et commandes de reprise
sont documentés dans `devices/<identifiant>/DEVICE_LAB.md`. Une procédure propre
à une carte n'est jamais appliquée à une autre par ressemblance commerciale.

Les rapports de vérification lient image, originaux, sources des outils et contexte
d'exécution. Une modification invalide leur réutilisation. Une calibration exportée
contient ses mesures et ses liaisons matérielles ; elle ne contient aucune adresse
MMIO, commande de flash ou permission de stockage. Le réemploi vérifie ces liaisons
et reste distinct d'une nouvelle mesure.

Les résultats capturés se réinterprètent sans nouvel essai physique :

```sh
python3 tools/device-lab/main.py results --device "$DEVICE_ID" --journal "$TRIAL_JOURNAL"
python3 tools/device-lab/main.py probe-results --device "$DEVICE_ID" \
  --kind "$REGISTERED_MEASUREMENT" --journal "$TRIAL_JOURNAL"
```

Fraîcheur de session, exécution native, relecture de l'image et restauration sont
des résultats distincts. Un acquittement USB ne prouve pas qu'OGEN a démarré.
Les preuves réussies sont conservées par unité et par mesure, avec l'empreinte de
leur propre image. Les données d'une autre unité ne sont pas fusionnées.

## Installation et reprise

La [qualification de sécurité](../../docs/device-safety.md) est obligatoire :
alimentation et secours sous le système de référence, essai borné, restauration
exercée, puis recharge/maintenance natives avant conversion des données et
installation permanente. Trois admissions cumulatives protègent les fonctions
d'exécution, même appelées sans ce compagnon. Aucun vérificateur physique actuel
n'a encore qualifié l'ensemble ; les nouveaux essais restent bloqués jusqu'à
l'implémentation et aux mesures du BSP. Les reprises nécessaires restent accessibles.

```sh
python3 tools/device-lab/main.py safety --device "$DEVICE_ID"
```

`qualify-local --device … --serial … --journal … --plan …` est disponible
lorsqu'un collecteur revu existe pour la carte. Il vérifie les fichiers du
candidat et de retour, puis produit un reçu local sans contacter USB.
`safety --image … --rollback …` relit ces preuves et conserve les exigences
matérielles encore manquantes. Un vérificateur partiel ne déverrouille pas les
outils physiques des autres parcours.

Le rapport en lecture seule distingue les preuves manquantes, périmées ou
incompatibles. L'atelier expose ces exigences ; aucun bouton ni drapeau ne les
transforme en succès matériel. La préparation d'images reste possible hors ligne.

L'inventaire graphique possède aussi un [plan GPU dédié](../../docs/native-graphics.md#device-lab),
avec dépendances d'alimentation, identité, isolation mémoire et douze étapes de
qualification. `python3 tools/device-lab/main.py graphics --help` décrit son
analyse hors ligne ; les particularités d'un matériel restent dans son dossier
`devices/<identifiant>/GPU.md`. Une déclaration GLES ou DTB ne valide pas un GPU.

```sh
python3 tools/device-lab/main.py install --help
```

Le registre d'installation est séparé des diagnostics et du déploiement de
production. Il peut exposer préparation, initialisation, démarrage permanent et
reprise seulement lorsqu'une implémentation existe pour le périphérique.
Consulter son `INSTALLATION.md` pour les prérequis et les commandes exactes.
L'inventaire ou le nom commercial ne donnent aucun droit d'écriture.

Dès qu'une installation engage la propriété d'un volume natif, les anciens
parcours de diagnostic/restauration sont bloqués pour cette unité. Seul le
parcours d'installation lié à son journal peut poursuivre. Une interruption ne
déclenche ni nouveau flash automatique ni retour implicite à un ancien système.

## Ajouter un appareil ou une famille de puces

1. Étendre les adaptateurs de lecture nommés dans `devices/support/discovery/transports.py` si le transport n'existe pas. Conserver données, provenance, erreurs et bornes ; ne pas fournir de commandes par JSON.
2. Préparer le profil de recherche et les contrats de ressources dans `devices/<carte>/`. Séparer les protocoles réutilisables par famille de SoC des adresses, variantes, dalles et contrôleurs de la carte.
3. Implémenter les diagnostics Rust et leur workflow natif, avec traces liées à une session, contrôles d'original et restauration. Réutiliser l'agent démarré pour les contrôles compatibles ; ne sonder aucun registre sans contrat établi.
4. Enregistrer uniquement le code de confiance dans `devices/support/lab_adapters.py`, avec ses tests effectivement implémentés. Ajouter les contrats propres au matériel au catalogue de couverture si nécessaire.
5. Valider séparément le BSP et l'adaptateur de production. Le registre de déploiement OS reste indépendant de Device Lab.

Ce pipeline réduit les interrogations dispersées et conserve les résultats réutilisables. Un SoC connu avec des pilotes réutilisables demandera moins de portage. Un matériel non documenté, un nouveau contrôleur ou un chargeur verrouillé peut toujours exiger du développement ; aucun outil hôte ne peut déduire toutes ces interfaces de simples descripteurs USB.


## Organisation attendue

| Emplacement | Responsabilité |
| --- | --- |
| `kernel/`, `crates/`, `user/` | OS, services, UI et sécurité communs |
| `tools/device-lab/` | Entrée du compagnon et interface générique |
| `devices/support/` | Pipeline hôte, contrats et registres typés |
| `devices/<identifiant>/` | BSP, configuration, procédures, tests et installation du périphérique |
| `devices/<identifiant>/evidence/` | Preuves publiables de ce périphérique |
| `devices/<identifiant>/reference/` | Références et ressources propres au port |
| `state/devices/<identifiant>/` | Sauvegardes et état privé de ses unités |
| `state/device-lab/<session>/` | Captures de sessions, avec liaison d'unité et journal d'origine |

Le [modèle de guide par périphérique](../../devices/_template/DEVICE_LAB.md)
sert de point de départ. Le README global ne doit pas contenir d'adresse
matérielle, de procédure de boutons, de géométrie de partition ou de limite
spécifique à une carte. Une capacité réellement partagée peut être extraite dans
une bibliothèque commune ; les exceptions restent dans l'adaptateur du périphérique.

## Diagnostics sur un OGEN déjà installé

`owned-probe` est le point d'entrée des essais bornés après installation. Chaque
adaptateur déclare ses types d'essai et sa restauration vers l'OGEN de l'unité.
La préparation est hors ligne ; `start`, `restore`, `observe` et `status`
suivent le journal d'installation. Aucun périphérique inconnu ne reçoit une
recette générique de flash et aucune collecte ne peut ajouter une commande.
Les observations visuelles restent identifiées comme telles, sans attestation
ni succès matériel déduit. Les procédures et résultats propres à chaque carte
restent dans son dossier `devices/<identifiant>/`.

Un adaptateur disposant du transport natif peut préparer `--usb-results`, puis
exécuter une tentative bornée avec `--step run`. Le protocole commun
[`lab-protocol`](../../devices/lab-protocol/README.md) exporte un rapport public
figé, limité à 16 Kio. Le lecteur vérifie le port physique, la session complète,
les bornes et l'intégrité ; aucune commande entrante ne donne accès à l'OS.
Un rapport absent reste un résultat non vérifié. La restauration et les réglages
temporaires propres au chargeur restent sous la responsabilité de l'adaptateur,
dans son journal durable. Une tentative incertaine ne provoque jamais un nouveau
flash ou redémarrage automatique. La disponibilité matérielle de ce transport
doit être qualifiée séparément pour chaque carte.

## Diagnostiquer la connexion avant un transfert

```sh
python3 tools/device-lab/main.py connection --serial "$DEVICE_SERIAL"
```

Cette lecture observe uniquement le sélecteur demandé : énumération sysfs, visibilité du bus USB dans l'environnement hôte, présence du nœud caractère et interfaces déclarées. Elle ne démarre pas ADB et ne demande aucune commande au périphérique. L'absence de `/dev/bus/usb` est distinguée d'un appareil non énuméré : une session isolée peut masquer le matériel. Une interface ADB ou Fastboot est reconnue par classe/sous-classe/protocole ; le libellé commercial d'une base USB ne suffit pas.

`--usb-port` limite l'observation à un port physique. Pour un diagnostic public qui remplace son numéro de série par un nonce, `--session` exige aussi ce port et vérifie l'identité descriptive du transport OGEN. Ces observations n'accordent aucune admission, ne prouvent pas la disponibilité d'une commande et ne changent jamais les permissions, le serveur global ou le contrôleur USB du PC.

Plusieurs outils hôtes peuvent utiliser des serveurs ADB différents. Une interface déjà prise par l'un d'eux peut être absente de la liste du serveur habituel. On peut interroger un serveur **déjà ouvert et explicitement choisi**, uniquement pour le numéro de série demandé :

```sh
python3 tools/device-lab/main.py connection --serial "$DEVICE_SERIAL" \
  --adb-server tcp:localhost:5037 --adb-server tcp:localhost:5041
```

Cette option n'exécute pas `adb`, ne lance aucun serveur, ne prend pas d'interface et ne parcourt pas les ports. Quatre sockets locaux au maximum, réponses de 4 Kio et délai total borné par requête. L'état `sideload` est distinct d'une simple interface déclarée. Si le bon serveur est identifié, les commandes de collecte existantes respectent `ADB_SERVER_SOCKET` ; ne pas arrêter un serveur utilisé par un autre travail pour déplacer la tablette vers le port par défaut.

## Évolutions de l’orchestration et des versions

Le Lab dispose d’une capture Linux locale multiarchitecture, de workflows
durables à dépendances, d’un cache de contrôles lié aux sources utilisées et d’une
bibliothèque de versions système indépendante des images propres à une unité.

- [Collecte et préparation des prochains appareils](../../docs/device-pipeline.md).
- [Ordonnancement, reprise et limites de concurrence](../../docs/device-campaigns.md).
- [Versions signées, serveur de publication et référence OTA QEMU](../../docs/system-releases.md).

Les sous-commandes `collect-linux`, `workflow` et `releases` sont documentées
par `python3 tools/device-lab/main.py <commande> --help`. Elles ne remplacent
pas les admissions ni les restaurations des BSP existants.

`pc-bundle export|inspect|run` fournit une distribution PC autonome/versionnée
pour la référence QEMU. La consommation vérifie le chargeur EFI, le kernel et
les contrats sans reconstruire ni signer, avec un disque preview neuf.
Les autorités éditeur TUF/EFI viennent de paramètres externes, jamais de
l'archive. Voir [le parcours PC](../../docs/pc-bringup.md#distribuer-une-version-pc-sans-reconstruire-chez-le-consommateur).
Le [raccord de workflow build/export/release restant](../../docs/device-lab-build-release.md)
est séparé explicitement des actions de campagne déjà exécutables.
