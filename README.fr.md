<p align="center">
  <img src="crates/ui/assets/brand/ogen-technologies.png" width="84" height="84" alt="">
</p>

<h1 align="center">GenOS</h1>

<p align="center">
  <strong>Un système d’exploitation libre écrit en Rust pour les écrans tactiles et le bureau.</strong>
</p>

<p align="center">
  🇫🇷 <strong>Made in France</strong> &nbsp;·&nbsp; ARM64 &amp; x86-64 &nbsp;·&nbsp; <a href="LICENSE">GPL-3.0-only</a>
</p>

<p align="center">
  <a href="#démarrage-rapide">Démarrage rapide</a> &nbsp;·&nbsp;
  <a href="#architecture">Architecture</a> &nbsp;·&nbsp;
  <a href="#matériel-compatible">Matériel compatible</a> &nbsp;·&nbsp;
  <a href="CONTRIBUTING.md">Contribuer</a> &nbsp;·&nbsp;
  <a href="README.md" lang="en">English</a>
</p>

<p align="center">
  <a href="docs/images/pc-supervision.png"><img src="docs/images/pc-supervision.png" width="73.5%" alt="Bureau GenOS avec les widgets de supervision à gauche, les commandes rapides à droite et le dock en bas"></a>
  <a href="docs/images/mobile-apps.png"><img src="docs/images/mobile-apps.png" width="24.8%" alt="Lanceur mobile de GenOS avec sa grille d’applications tactiles, le Terminal et Studio"></a>
</p>

GenOS démarre sur son propre noyau. Sur téléphone, un glissement suffit pour passer de l’accueil aux applications, aux widgets ou aux outils de communication. Sur PC, les mêmes applications s’ouvrent dans des fenêtres redimensionnables accessibles depuis le dock. Les deux interfaces partagent le compositeur, le coffre local chiffré et les contrôles de permissions.

**GenOS est expérimental.** Pour l’essayer aujourd’hui, utilisez QEMU sous Linux. Vous pouvez compiler et démarrer le système local sans compte, sans service cloud et sans modèle d’IA.

## Démarrage rapide

Sur un **PC Linux x86-64**, installez Python 3.11+, Rust via rustup, un compilateur C, Make et QEMU 10.2+. Le bureau nécessite aussi OVMF. Le [guide d’installation](docs/installation.md#prerequis) détaille les paquets et les cibles Rust.

Depuis la racine du dépôt, lancez le bureau avec Bash ou Zsh.

```sh
source scripts/env.sh
cargo fetch --locked
./ogen-qemu doctor pc
./ogen-qemu pc
```

Le premier lancement compile le système et crée un disque virtuel privé. Définissez votre schéma de déverrouillage et conservez la clé de récupération **hors du dépôt**. Vous pouvez ensuite continuer avec un profil local. [Première session et récupération](docs/first-run.md)

### Choisir un écran

| Profil | Définition | Commande de lancement |
| --- | ---: | --- |
| [Bureau](docs/installation.md#bureau-pc) | 1920 × 1080 | `./ogen-qemu pc` |
| Bureau ultralarge | 3440 × 1440 | `./ogen-qemu pc-wide` |
| [Téléphone](docs/installation.md#mobile-et-tablette) | 1080 × 2340 | `./ogen-qemu mobile` |
| Tablette | 1600 × 2560 | `./ogen-qemu tablet` |

Utilisez `./ogen-qemu doctor mobile` pour vérifier les prérequis ARM64 et `./ogen-qemu list` pour afficher tous les profils. Le bureau utilise KVM lorsqu’il est disponible. Les profils d’une même architecture partagent un disque virtuel. Arrêtez la machine virtuelle avant de changer de profil et gardez le dossier `state/` privé.

### Premiers gestes dans GenOS

- **Bureau** — cliquez sur le logo en haut à gauche pour retrouver les widgets et les commandes rapides de la capture. Ouvrez une application depuis le dock.
- **Téléphone et tablette** — en mode droitier par défaut, glissez vers la gauche pour les applications, vers la droite pour les widgets et vers le haut pour la communication. Dans QEMU, maintenez le bouton de la souris enfoncé pour simuler un glissement.
- **Terminal** — après déverrouillage, ouvrez **Applications → Terminal** ou appuyez sur <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>T</kbd>. Essayez `status`, `display` ou `apps | sort`. Le [shell natif](docs/terminal.md) prend aussi en charge les scripts, les redirections et l’autorisation administrative par commande.

## Architecture

Chaque port de carte regroupe le code propre à son matériel. L’interface reçoit les données à afficher et transmet des requêtes typées aux services système. Le stockage, le réseau et la cryptographie restent ainsi hors de la boucle de rendu.

| Domaine | Fonctionnement | Pour approfondir |
| --- | --- | --- |
| Noyau et pilotes | Le noyau isole les applications en espace utilisateur. Les ports de cartes implémentent les interfaces matérielles communes. | [Architecture](docs/architecture.md) · [HAL et cartes](docs/platforms.md) |
| Graphismes | Le compositeur redessine les zones modifiées. Le rendu utilise le CPU ou le GPU selon la cible. | [Interface](docs/ui.md) · [Bureau](docs/pc-desktop.md) · [CPU](docs/cpu-graphics.md) · [GPU](docs/display.md) |
| Applications | Développez des applications natives en Rust ou créez des projets directement sur l’appareil avec Studio. | [SDK](crates/app-sdk/) · [Paquets signés](docs/applications.md) · [Studio](docs/native-studio.md) · [Notifications](docs/global-notifications.md) |
| Permissions et stockage | Le système vérifie les droits à chaque utilisation d’une ressource. Une application peut recevoir un document sans obtenir l’accès au reste du dossier personnel. | [Modèle de sécurité](docs/security.md) · [Coffre local](docs/gen-cypher.md) |

Les serveurs facultatifs [Cloud](server/cloud/README.md) et [Store](server/store/README.md) utilisent des paquets du registre privé OGEN. L’[assistant local](docs/assistant-native.md) est expérimental et nécessite un modèle fourni séparément et un matériel compatible.

## Matériel compatible

Les deux cibles prises en charge sont **QEMU virt sur ARM64** et **QEMU q35 avec UEFI sur x86-64**. Les profils téléphone et tablette déterminent les dimensions de l’écran virtuel. Chaque appareil physique nécessite ses propres pilotes et procédures de récupération.

- **Appareils Android** — le portage expérimental de la CRELANDER T40 a été testé sur un seul exemplaire. Commencez par l’[inventaire en lecture seule](docs/installation.md#appareil-android-physique) et consultez les [conditions de récupération](docs/device-safety.md) avant toute écriture.
- **PC physiques** — [Device Lab](tools/device-lab/README.md) peut [inventorier un PC sous Linux](docs/installation.md#pc-physique) et préparer un plan de portage. L’installation sur disque physique est indisponible. Consultez l’[état du portage x86-64](docs/pc-bringup.md).

Exécutez `python3 scripts/device.py list` pour consulter le [catalogue des cartes](devices/README.md). Pour une nouvelle cible, suivez le [guide de portage assisté](docs/portage-assiste.md).

## Contribuer

Commencez par une modification reproductible dans QEMU. Le [guide de contribution](CONTRIBUTING.md) précise où intervenir et quels contrôles exécuter. Consultez également les [outils de développement](docs/developpement.md), les [contrats de performance](docs/performance-contracts.md), les [consignes du dépôt](AGENTS.md) et la [procédure de publication](docs/publication.md).

Merci de [signaler les problèmes de sécurité en privé](SECURITY.md). Gardez les clés de récupération, les disques virtuels et les rapports matériels bruts hors des discussions publiques.

GenOS est distribué sous la [licence publique générale GNU, version 3 uniquement](LICENSE), sans garantie. Les composants tiers conservent leurs [licences et attributions](THIRD_PARTY_NOTICES.md).
