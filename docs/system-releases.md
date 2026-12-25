# Versions système et référence de mise à jour

Le Device Lab prépare des versions globales de l’OS sans publier les informations
d’une unité. Cette version introduit la bibliothèque locale, le domaine serveur
de publication, le vérificateur partagé et une référence OTA native QEMU. Elle
ne rend pas automatiquement les BSP physiques compatibles OTA. GPU20 et les
preuves de la tablette restent conservés ; cette évolution ne les réinstalle pas.

## Propriétaires et frontières

```mermaid
flowchart LR
  Build[OS commun + BSP + configuration] --> Library[Version immuable et provenance]
  Library --> Sign[Signature hors ligne]
  Sign --> Store[Catalogue OS et objets publics]
  Store --> Client[Vérificateur partagé et téléchargement]
  Client --> Stage[Image inactive vérifiée]
  Stage --> Consent[Consentement explicite]
  Consent --> Boot[Sélecteur indépendant du système essayé]
  Boot --> Health[Confirmation ou retour à la version confirmée]
  Unit[Identité, calibration, données privées] --> Lab[Admissions du Device Lab]
  Lab --> USB[Propriétaire USB du BSP]
```

| Couche | Propriétaire | Responsabilité |
| --- | --- | --- |
| Compilation | `devices/support/release_build.py` | Empreinte des sources, BSP, configuration, entrées publiques de confiance et chaîne Rust ; refus si ces entrées changent pendant la compilation |
| Bibliothèque hôte | `devices/support/lab_releases.py` | Octets dédupliqués, provenance archivée, versions immuables et historique de promotion signé |
| Contrat commun | `crates/update` | Version, compatibilité, signatures, fraîcheur, journal et consentement |
| Transport | `crates/network` | TLS existant, réponses HTTP bornées, plages vérifiées, aucune propriété du stockage |
| Stockage | `gen_hal::update::UpdateStorage` | Écriture inactive, durabilité, sélection et confirmation ; implémentation propre au BSP |
| Référence | `devices/qemu-virt/update-store` | Disque de test A/B et sélecteur hôte indépendant ; aucune écriture sur un disque physique |
| Publication | `server/store/src/core/system` | Domaine gen-node séparé des applications, droits et historique propres |

Les numéros de série, calibrations, originaux, observations électriques, journaux
de secours et secrets restent dans les dossiers privés du Lab. Une publication
ne crée pas une admission matérielle. Un firmware commercial identique n’est pas
une preuve d’identité de l’unité.

## Format d’une version

Une version lie SemVer, séquence monotone, cible/variante, architecture, révision
BSP, empreintes des sources/configuration/chaîne Rust, firmware compatible,
schéma des données et ABI de provisionnement. Les octets sont identifiés par
SHA-256 et taille. Le même triplet cible/variante/SemVer ne peut pas recevoir
une autre image. Un changement de configuration publié exige donc une version
distincte ou une variante explicitement définie dans le catalogue BSP.

La v1 accepte des images complètes, au maximum 128 Mio, avec schémas de données
identiques avant et après retour. Les migrations irréversibles et mises à jour
différentielles sont refusées. La référence QEMU réserve deux slots de 24 Mio sur
un disque régulier de 64 Mio ; cette capacité plus petite est vérifiée par le BSP.

La bibliothèque accepte les compilations normales `qemu-virt` et
`qemu-x86-64-uefi`. Pour un PC, `releases register --pc-bundle … --sequence …`
archive le payload EFI autonome entier ; sa signature TUF lie aussi le chargeur,
les contrats et la provenance. La provenance kernel originale est conservée.
`--provenance …` reste le parcours des ELF globaux ARM/PC. L'ISA et le format
déclarés sont recoupés avec les octets ELF avant enregistrement.
Elle refuse les images d’essai et les images historiques propres à une unité.
L’extraction du provisionnement de chaque futur BSP physique est une condition
de son enregistrement comme cible globale, pas une conversion implicite de ses
anciennes images BOOT. Les installations USB existantes restent possédées par
`lab_install` et leur adaptateur ; aucun nouveau chemin direct Fastboot n’est ajouté.

```sh
source scripts/env.sh
cargo build --locked --offline -p gen-update-tool
python3 tools/device-lab/main.py releases register \
  --provenance "$BUILD_PROVENANCE" --sequence 1
python3 tools/device-lab/main.py releases inspect --release "$RELEASE_RECORD"
python3 tools/device-lab/main.py releases channels --device qemu-virt --variant gic2
python3 tools/device-lab/main.py releases promote --release "$RELEASE_RECORD" \
  --channel experimental --bundle "$SIGNED_BUNDLE" --root "$PUBLIC_ROOT" \
  --pin "$PUBLIC_ROOT_SHA256"
```

`experimental → candidate → stable` conserve les mêmes octets et le même
descripteur de version. Chaque canal exige ses propres métadonnées signées ;
une promotion exige le canal précédent. La provenance et la racine signée sont
archivées, avec leurs octets exacts, indépendamment des caches de compilation.
Les plafonds locaux sont 256 versions et 64 promotions par version.

Le checkpoint appartient au triplet canal/cible/variante, même lors du passage
à une nouvelle version. Une séquence ne peut pas désigner deux versions de la
même cible/variante ; un canal ne peut pas revenir à une séquence inférieure,
même avec des métadonnées plus récentes et correctement signées. Une promotion
vers un autre canal conserve la racine de confiance de la cible. Le PC reste
limité au canal expérimental tant que la politique de production EFI,
les admissions matérielles et le boot/mise à jour de production manquent.
Un bundle authentifié pour QEMU ne supprime pas ce blocage. La rotation de cette racine
reste une opération distincte, non exposée par cette bibliothèque.

Un verrou de publication commun sérialise les changements entre versions.
L’écriture atomique du reçu constitue le seul point de validation : les archives
préparées seules ne publient rien, et une réponse perdue après ce point se reprend
sans second reçu. Les têtes des canaux sont recalculées depuis les reçus immuables,
sans index obligatoire ni lecture des images complètes. Le parcours est borné
par le catalogue et les 64 reçus de chaque version sélectionnée ; les références
des métadonnées et racines sont vérifiées. La commande `channels` expose ces
têtes pour les outils de publication et d’audit. Un catalogue incohérent est
refusé plutôt que réparé en choisissant arbitrairement une version.

## Profil de confiance

Le protocole applique les mécanismes des rôles de premier niveau de
[TUF 1.0.37](https://theupdateframework.github.io/specification/latest/), avec
un profil OGEN ML-DSA-65 fourni par Gen-Cypher 7. Il ne revendique pas une
compatibilité universelle avec tous les clients TUF.

- Racine épinglée, seuil hors ligne de deux clés sur trois ; clés `targets`
  séparées des clés en ligne `snapshot`/`timestamp`.
- Métadonnées JSON canoniques ASCII, entiers exacts, profondeur et nombres
  d’éléments bornés ; 128 Kio par rôle et huit clés au maximum.
- Chaîne timestamp/snapshot/targets liée par taille, version et empreinte.
  Refus des signatures insuffisantes, retours de version, dates expirées,
  horloges qui reculent et contenus différents sous une même version.
- Rotation de racine vérifiée par les seuils ancien et nouveau, version suivante
  exacte. La v1 reste plus restrictive sur les racines intermédiaires expirées.
  Les délégations et la remise à zéro coordonnée des checkpoints après rotation
  des clés en ligne ne sont pas exposées : leur ajout demande une évolution
  explicite du profil et des tests de migration.

`gen-update-tool` utilise exactement ce vérificateur. `keygen` produit une clé
ML-DSA scellée dans un coffre Gen-Cypher, son secret d’enveloppement et sa clé
publique dans des fichiers privés créés exclusivement. `sign` ajoute une
signature contextuelle. Les clés générées par les tests sont jetables ; aucune
racine de production n’est créée ni déployée par cette modification.

## Téléchargement, consentement et secours

Le transport demande des plages de 4 Mio au maximum et vérifie exactement
`Content-Range`, la taille et le type. Il refuse les redirections, compressions,
framing ambigu et octets excédentaires. La limite de 150 secondes par connexion
TCP reste inchangée. Une connexion perdue ne rajeunit pas les métadonnées : la
reprise repart du journal durable après une nouvelle validation.

Le service réutilise un tampon de 64 Kio ; seuls les octets synchronisés puis
journalisés avancent le curseur. La fin du transfert impose une relecture complète
et le SHA-256 signé. Elle ne change pas le démarrage. Une action de consentement
typée et liée à l’image exacte est nécessaire pour armer le slot d’essai.

Le sélecteur QEMU consomme l’essai avant de démarrer le candidat. Sans confirmation,
le démarrage suivant sélectionne la version confirmée. Les deux copies du contrôle
portent génération et checksum ; les écritures déchirées conservent une copie
exploitable ou provoquent un refus. Ce checksum protège la cohérence après coupure,
pas contre un administrateur capable de remplacer le disque et le sélecteur.

Cette référence tourne sur la pile des services, hors rendu/gestes. Son consentement
automatisé n’existe que dans la fixture explicitement nommée
`disposable-qemu-fixture`. Il n’y a pas encore de commande de mise à jour dans les
Réglages de l’OS normal : le raccordement produit exige un propriétaire de service,
une projection UI et un consentement persistant adaptés au BSP choisi.

## Publication serveur

Les routes du module `/system` exposent `POST /v1/chunks`, `POST /v1/publish`,
`POST /v1/promote`, `POST /v1/withdraw`, `GET /v1/metadata` et
`GET /v1/artifact`. Le serveur conserve des blocs publics dédupliqués de 1 Mio,
vérifie l’image complète et sert les plages par blocs de 64 Kio.

La collection `system_releases_v1` est séparée du catalogue applicatif et exclue
des écritures Admin génériques. Les capacités `system.releases.publish`,
`system.releases.promote` et `system.releases.withdraw` sont désactivées par
défaut. La tête de publication utilise une révision atomique : une publication
concurrente ne peut pas écraser un checkpoint plus récent. Un retrait conserve
les preuves ; sa réactivation exige de nouvelles métadonnées.

Configurer explicitement `OGEN_UPDATE_VALIDATOR` (chemin absolu de l’exécutable),
`OGEN_UPDATE_ROOT` et `OGEN_UPDATE_ROOT_SHA256`. `STORE_SYSTEM_OBJECTS_DIR`
choisit le stockage privé des objets publics. Le serveur n’accède jamais à l’USB
ni aux dossiers de preuves locales. Le déploiement distant, la gestion réelle des
clés et l’exploitation multi-serveur restent des opérations distinctes.

## Validation et adoption d’un BSP

```sh
source scripts/env.sh
cargo test --locked --offline -p gen-update -p ogen-qemu-update -p gen-network
cargo build --locked --offline -p gen-update-tool
python3 scripts/check_release_library.py
python3 scripts/smoke_update.py
npm --prefix server/store run build
npm --prefix server/store test
```

Le smoke utilise TLS local, des signatures réelles, un disque jetable et le vrai
noyau ARM64 sous QEMU. Il vérifie téléchargement sans activation, reprise sans
retéléchargement, consentement, sélection du candidat, retour après interruption
et confirmation par le candidat démarré. Son rapport est conservé dans
`artifacts/device-lab-refactor/update-qemu.json`. Les tests de stockage injectent
des coupures et écritures partielles ; les tests serveur couvrent droits, objets,
plages, signatures et concurrence des têtes.

Le contrôle `check_release_library.py` utilise des clés ML-DSA jetables et le
vérificateur Rust réel pour publier deux versions, promouvoir le même artefact
dans les trois canaux, reprendre un acquittement et refuser un ancien artefact
ou des métadonnées altérées. Sa bibliothèque et ses images non démarrables sont
temporaires ; aucun serveur ou périphérique n’est utilisé. Les tests hôte
complètent ce parcours avec interruptions avant/après le reçu et concurrence
entre deux versions.

Un BSP physique doit fournir un réseau OGEN, une heure fiable, un stockage de
mise à jour qualifié, un secours indépendant et un provisionnement séparé avant
de proposer l’OTA. La tablette actuelle ne déclare pas ces capacités : son chemin
reste l’USB qualifié. La référence native x86-64 QEMU dispose maintenant d'un
chargeur EFI et d'un bundle autonome vérifié ; elle n'a pas de sélecteur A/B
ou de service OTA produit. La découverte d'un PC physique ou d'un RISC-V
ne produit pas ses pilotes, son chargeur A/B ni une admission d'installation.
