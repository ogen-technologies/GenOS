# Installer et démarrer OGEN OS

[Prérequis](#prerequis) · [Bureau PC](#bureau-pc) · [Mobile et tablette](#mobile-et-tablette) · [Premier démarrage](#premiere-session) · [Android physique](#appareil-android-physique) · [PC physique](#pc-physique) · [Dépannage](#depannage)

**Pour essayer OGEN aujourd’hui, utiliser QEMU.** Le PC hôte continue de fonctionner normalement. Le système invité démarre avec son propre noyau et utilise un disque privé sous `state/`. Les chemins physiques demandent un portage et une qualification propres à la carte. OGEN ne se lance pas sous forme d’APK.

<a id="prerequis"></a>
## Prérequis

Utiliser un hôte Linux x86-64, un terminal Bash ou Zsh et un répertoire local appartenant à votre utilisateur. Éviter les dossiers partagés en écriture. Prévoir plusieurs gigaoctets libres pour Cargo et les compilations des deux architectures. Les commandes de construction et de lancement s’exécutent sans privilèges administrateur.

### 1. Installer les outils hôte

Exemple pour Ubuntu 26.04, avec les paquets des deux architectures. Pour d’autres distributions, vérifier les versions des machines QEMU à l’étape 3. [Paquet QEMU x86 Ubuntu](https://packages.ubuntu.com/resolute/qemu-system-x86)

```sh
sudo apt update
sudo apt install git build-essential make python3 qemu-system-arm qemu-system-x86 \
  qemu-system-gui qemu-system-modules-opengl ovmf-generic python3-gi gir1.2-gtk-3.0
```

Installer [rustup](https://rustup.rs/) si nécessaire et ouvrir un terminal où `rustup --version` fonctionne. Il faut Python 3.11 ou plus récent. La référence QEMU est 10.2.1, avec la machine `pc-q35-10.2` et OVMF 4M pour le bureau, `virt-8.2` et RAMFB pour ARM64.

### 2. Récupérer les sources

Sur la page GitHub du projet, copier l’URL HTTPS proposée sous **Code**. À l’invite de `read`, coller cette URL sans identifiant ni jeton, puis appuyer sur Entrée.

```sh
read -r OGEN_URL
git clone -- "$OGEN_URL" ogen-os
cd ogen-os
```

Avec une archive `ogen-os-source.tar.gz` du projet, **à la place du clonage**, vérifier le fichier de contrôle obtenu depuis une source de confiance, puis extraire dans un nouveau dossier.

```sh
sha256sum -c ogen-os-source.tar.gz.sha256
tar -xzf ogen-os-source.tar.gz
cd ogen-os
```

### 3. Préparer la compilation

Depuis la racine, rustup lit [rust-toolchain.toml](../rust-toolchain.toml) et sélectionne Rust 1.93.0 avec les trois cibles. Le premier téléchargement requiert Internet. Ensuite, le lanceur utilise Cargo en mode verrouillé et hors ligne. [Fonctionnement de cargo fetch](https://doc.rust-lang.org/cargo/commands/cargo-fetch.html)

```sh
source scripts/env.sh
export CARGO_BUILD_JOBS=2
rustup show active-toolchain
cargo fetch --locked
./ogen-qemu list
```

Pour une installation Rust gérée manuellement, fournir les mêmes composants et cibles. Si le diagnostic signale une cible manquante avec rustup, utiliser `rustup target add --toolchain 1.93.0 aarch64-unknown-none-softfloat x86_64-unknown-none x86_64-unknown-uefi`. Nul besoin de npm, de Docker, d’un compte OGEN ou d’un modèle IA pour démarrer en local.

## Bureau PC

```sh
./ogen-qemu doctor pc
./ogen-qemu pc --dry-run
./ogen-qemu pc
```

La première commande contrôle Rust, le cache Cargo, QEMU, GTK et les deux fichiers OVMF. La suivante affiche le format choisi. La dernière construit les applications, le noyau et le chargeur UEFI, puis démarre la machine x86-64 en 1920 × 1080. Pour un écran large, choisir `./ogen-qemu pc-wide` en 3440 × 1440. Fermer la première machine avant tout autre lancement du même bureau.

Le logo OGEN ouvre les contrôles et la supervision. Le dock donne accès aux applications. [Guide du bureau](pc-desktop.md)

- L’accélération par défaut utilise KVM si l’utilisateur y a accès. `./ogen-qemu pc --accel kvm` l’exige. `--accel tcg` permet l’émulation logicielle, plus lente.
- En cas de problème OpenGL avec la fenêtre, choisir `./ogen-qemu pc --frontend gtk`.
- Pour une inspection série sans fenêtre, utiliser `./ogen-qemu doctor pc --headless` puis `./ogen-qemu pc --headless`. La configuration graphique initiale se fait dans la fenêtre.
- Les archives de prévisualisation PC ont leur [propre procédure de vérification](pc-bringup.md). Leur signature de test et le chargeur QEMU sont réservés à la machine virtuelle.

## Mobile et tablette

```sh
./ogen-qemu doctor mobile
./ogen-qemu mobile
```

Choisir un profil à la fois. Les noms de téléphones et tablettes désignent les dimensions du rendu sur la même carte virtuelle ARM64. Ils ne préjugent d’aucune compatibilité avec un appareil commercial.

| Commande | Définition |
| --- | --- |
| `./ogen-qemu mobile` ou `./ogen-qemu galaxy` | 1080 × 2340 |
| `./ogen-qemu iphone` | 1206 × 2622 |
| `./ogen-qemu tablet` | 1600 × 2560 |

Utiliser la souris pour les appuis et les glissements. Le lancement automatique choisit le rendu disponible. En cas d’échec graphique, essayer `./ogen-qemu mobile --graphics ramfb`. [Raccourcis et profils](developpement.md)

<a id="premiere-session"></a>
## Première session

1. Attendre la fin du chargement. Choisir langue, clavier et fuseau horaire.
2. Créer le schéma de déverrouillage et conserver la clé de récupération en lieu sûr, hors du dépôt. Continuer sans compte pour un essai local. [Parcours complet](first-run.md)
3. Utiliser F12 pour le bouton latéral et Ctrl + Alt + G pour libérer le pointeur. Privilégier la commande d’arrêt du système invité avant de fermer QEMU.
4. Relancer avec la même commande. Après une compilation réussie du profil exact, `--no-build` réutilise le noyau existant. Retirer cette option après un changement de sources ou de profil.

Chaque architecture possède son propre disque de 64 Mio. Les définitions d’écran d’une même architecture partagent ce disque. Ne jamais le monter avec deux instances ni le publier. Pour conserver la session, sauvegarder le fichier hors du dépôt lorsque QEMU est arrêté.

| Profil | Fichier à sauvegarder |
| --- | --- |
| Bureau | `state/devices/qemu-x86-64-uefi/suite-0309/system.img` |
| Téléphone et tablette | `state/devices/qemu-virt/suite-0309/system.img` |

## Appareil Android physique

**Risque de perte de données et de blocage du démarrage.** La phase d’inventaire est accessible sans modifier les partitions. L’installation native remplace le système démarré par le chargeur de la carte. Le catalogue courant se vérifie avec `python3 scripts/device.py list`. Seules les deux cartes virtuelles ont le statut `supported`.

### Identifier la carte avec Android démarré

1. Utiliser un appareil dont on est autorisé à administrer le système. Sauvegarder les données, puis installer les [Android SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools) sur le PC Linux. Vérifier `adb version` et `fastboot --version`.
2. Activer les options développeur et le débogage USB dans Android. Brancher en USB, déverrouiller, accepter uniquement l’ordinateur connu. Suivre la [documentation ADB](https://developer.android.com/tools/adb). Ne pas déverrouiller le chargeur de démarrage pour cette collecte.
3. Depuis la racine, exécuter `python3 tools/device-lab/main.py list`. Saisir ensuite le numéro de série localement à la commande `read`. Garder ces informations privées.

```sh
read -r DEVICE_SERIAL
python3 tools/device-lab/main.py inspect --serial "$DEVICE_SERIAL" \
  --transport adb-usb --output state/device-lab/mon-android
python3 scripts/device.py port-plan --bundle state/device-lab/mon-android/capture
```

Ouvrir `state/device-lab/mon-android/index.html` localement. Le rapport, les données JSON et la capture doivent rester privés. Pour rejouer l’analyse sans rebrancher l’appareil, choisir un dossier de sortie neuf.

```sh
python3 tools/device-lab/main.py inspect --bundle state/device-lab/mon-android/capture \
  --output state/device-lab/relecture
```

Révoquer l’autorisation ADB et désactiver le débogage à la fin de l’inventaire si vous n’en avez plus besoin.

### Décider si une installation est possible

- **Autre carte, autre firmware ou identité incertaine**. Arrêter la procédure matérielle après l’inventaire. Suivre le [portage assisté](portage-assiste.md). Aucun fichier universel à flasher n’est fourni.
- **CRELANDER T40, carte observée k63v2_64_bsp / MT6763**. Seul un parcours de recherche existe. Même nom de produit ou même SoC ne garantit ni la géométrie eMMC ni les pilotes. Le dépôt ne contient pas les sauvegardes, firmwares propriétaires et reçus privés nécessaires. Lire le [dossier du laboratoire](../devices/mt6763-tablet/DEVICE_LAB.md), les [conditions de sécurité](device-safety.md) puis la [procédure d’installation T40](../devices/mt6763-tablet/INSTALLATION.md).
- **Appareil déjà sous OGEN**. Conserver son journal et ses images de retour. Utiliser le parcours de mise à jour propre à l’unité. Une nouvelle initialisation risque de détruire le coffre.

Avant la première installation T40, l’opérateur doit avoir sauvegardé et vérifié les originaux, testé le secours indépendant et qualifié l’alimentation, la recharge, le retour et les images de l’exemplaire. Le Lab distingue préparation, essai de conversion avec consentement à la perte des données, écriture permanente et confirmation observée. Ces commandes affichent uniquement les options disponibles.

```sh
python3 scripts/device.py snapshot-boot --help
python3 tools/device-lab/main.py safety --help
python3 tools/device-lab/main.py install --help
```

En cas d’interruption, conserver le journal local et reprendre la restauration réservée. Aucune commande Fastboot directe ou archive de mise à jour improvisée ne remplace le laboratoire.

## PC physique

L’outil disponible sous Linux produit un inventaire et un plan de portage sans redémarrage, sans privilèges élevés et sans installation sur disque.

```sh
python3 tools/device-lab/main.py pc-status
python3 tools/device-lab/main.py discover-pc --output state/device-lab/mon-pc
python3 scripts/device.py port-plan --bundle state/device-lab/mon-pc/capture
```

Consulter le rapport local. Choisir un nouveau répertoire pour toute autre collecte. Le profil ASUS TUF F15 FX506HE est en recherche. **Le dépôt ne fournit aucune clé USB d’installation ni procédure de déploiement sur un disque physique.** Ne pas copier l’ESP de test sur la partition de démarrage du PC. Voir [état du port x86-64](pc-bringup.md), [profil ASUS](../devices/asus-tuf-f15-fx506he/DEVICE_LAB.md) et [portage assisté](portage-assiste.md).

<a id="depannage"></a>
## Dépannage

| Symptôme | Action |
| --- | --- |
| Machine QEMU inconnue, option RAMFB absente | Relancer `doctor` pour la cible. Vérifier les versions. Les variables `QEMU_X86` et `QEMU` peuvent désigner les exécutables x86-64 et ARM64. |
| OVMF absent | Définir `OVMF_DIR` sur le répertoire contenant ensemble `OVMF_CODE_4M.secboot.fd` et `OVMF_VARS_4M.fd`. |
| Cargo échoue en mode hors ligne | Dans le même terminal, vérifier `rustc --version`, `CARGO_HOME` et refaire `cargo fetch --locked` avec accès au registre. Conserver les fichiers de verrouillage. |
| Image incompatible ou obsolète | Relancer le profil sans `--no-build`. Conserver les disques existants et la version des sources qui les a créés. |
| « Stockage indisponible » | Fermer toute autre instance, vérifier les permissions et l’espace disponible. Sauvegarder le disque VM arrêté. Relever uniquement les codes des lignes `SYSTEM_BOOT` ou `PCI_BLOCK_FAILURE`. Ne pas reformater. |
| Appareil non autorisé ou plusieurs transports | Vérifier le câble de données, l’autorisation ADB et le sélecteur. Revenir au rapport hors ligne si la connexion est instable. |
| Preuve manquante ou restauration en attente | S’arrêter à l’étape indiquée et suivre le journal du Lab. Une installation réussie sur un autre appareil ne lève aucun blocage. |
