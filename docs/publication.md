# Publier les sources sur GitHub

La distribution proposée est une archive de sources GPL-3.0-only. Elle contient les deux cibles QEMU, le laboratoire, les guides et les services facultatifs. Les firmwares, données utilisateur et exécutables compilés localement restent sur le poste. [Référence SPDX](https://spdx.org/licenses/GPL-3.0-only.html) · [Licences sur GitHub](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/licensing-a-repository)

## Avant la première ouverture

1. Vérifier les droits sur les contributions, le logo, les polices et les composants importés. Confirmer en particulier la notice ISC originale de Gen-Cypher auprès du détenteur des droits. Les métadonnées indiquent ISC, mais la copie amont ne comportait pas de fichier de licence autonome. Voir les [notices](../THIRD_PARTY_NOTICES.md).
2. Vérifier les liens du [README](../README.md) et les parcours du [guide](installation.md). Relire les métadonnées des documents, captures, fichiers de configuration et preuves de carte retenues.
3. Vérifier toutes les branches et tous les tags à publier, y compris les auteurs, adresses, messages, anciennes versions et objets Git LFS. Une suppression dans le dernier commit et `.gitignore` ne retirent rien du passé. Compléter les contrôles par un outil de détection de secrets et révoquer tout secret exposé.
4. Garder les anciennes copies privées à l’écart. Une réécriture locale laisse les anciens dépôts distants, caches, forks et clones intacts. Créer une destination GitHub **vide** pour la première publication. Ne pas rendre public un dépôt qui a reçu un historique privé. [Recommandations de GitHub](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/removing-sensitive-data-from-a-repository)

## Contrôler et exporter

Dans le dépôt de travail, utiliser Python 3.11+ et Git avec prise en charge de `git archive --mtime`. Depuis la racine, `make check-public` inclut les sources suivies et les nouveaux fichiers non ignorés. Relire le diff et sélectionner explicitement les changements à intégrer à la révision candidate.

```sh
git status --short
git diff --check
make check-public
```

Effectuer les [validations de contribution](../CONTRIBUTING.md) puis, dans une copie Git propre de la révision retenue, fabriquer l’archive.

```sh
make source-archive
(
  cd artifacts/public
  sha256sum -c ogen-os-source.tar.gz.sha256
  tar -tzf ogen-os-source.tar.gz | less
)
```

L’export prend l’arbre de `HEAD`, sans la base Git, sans identifiant de commit privé ni configuration locale `.codex/`. Chaque entrée régulière est comparée aux octets contrôlés et le lanceur doit rester exécutable. Le contrôle vérifie les licences déclarées, les liens locaux des guides et quelques familles de secrets et chemins sensibles. Il ne garantit pas l’absence de données privées, ne vérifie pas les droits et n’authentifie pas l’auteur de l’archive. Les empreintes servent à vérifier l’intégrité.

## Préparer le premier dépôt public

### Conserver la branche principale relue

Pour transmettre uniquement l’historique relu de `main`, depuis un dépôt complet dont la révision courante est la tête de cette branche, contrôler les références puis créer un paquet Git local. Le paquet contient aussi les anciennes versions des fichiers de cette branche. Le contrôle de l’archive de sources ne les vérifie pas.

```sh
git fsck --full --strict
git for-each-ref --format='%(refname)'
git log main --format='%h %an <%ae> %cn <%ce> %s'
mkdir -p artifacts/public
git bundle create artifacts/public/ogen-os-history.bundle refs/heads/main
git bundle verify artifacts/public/ogen-os-history.bundle
```

Pour repartir de ce paquet, exécuter `git clone --branch main ogen-os-history.bundle ogen-os` depuis le répertoire qui le contient. Ce clone pointe d’abord vers le fichier local. Définir une identité de contribution publique avant tout nouveau commit. Les réglages Git locaux du poste ne sont pas transférés par le paquet.

### Démarrer avec une seule version des sources

Extraire l’archive dans un dossier vide, à l’écart du dépôt de travail. Inspecter les sources avant d’exécuter leurs scripts. Pour une première révision indépendante, exécuter dans le dossier contenant l’archive et son fichier de contrôle.

```sh
sha256sum -c ogen-os-source.tar.gz.sha256
mkdir premiere-publication
tar -xzf ogen-os-source.tar.gz -C premiere-publication
cd premiere-publication/ogen-os
git init -b main
git add --all
git diff --cached --stat
make check-public
```

Vérifier l’identité Git et l’adresse d’auteur qui apparaîtront publiquement. Après revue, créer le premier commit dans ce nouveau dépôt.

### Publier après validation

Tester les [parcours PC et mobile](installation.md). Pour publier depuis la branche contrôlée, créer un dépôt GitHub vide, sans initialisation automatique. Exécuter les commandes suivantes uniquement pour la publication effective. Saisir l’URL du nouveau dépôt à l’invite de `read`, sans jeton dans l’URL.

```sh
read -r PUBLIC_URL
git remote add publication "$PUBLIC_URL"
git push --dry-run --no-follow-tags publication refs/heads/main:refs/heads/main
```

Après vérification de la destination et de la branche affichées, envoyer uniquement `main`.

```sh
git push --no-follow-tags -u publication refs/heads/main:refs/heads/main
```

Si le dépôt distant contient déjà des commits, interrompre cette procédure et vérifier la destination. Ne pas fusionner l’ancien historique privé ni forcer son remplacement.

## Configuration GitHub et versions

- Décrire le projet, par exemple « Système expérimental en Rust pour ARM64 et x86-64, bureau et mobile sous QEMU, laboratoire de portage ». Les sujets GitHub pertinents sont `rust`, `operating-system`, `aarch64`, `x86-64`, `uefi`, `qemu`.
- Activer le [signalement privé des vulnérabilités](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/report-privately) et vérifier que le bouton est disponible. Relire [SECURITY.md](../SECURITY.md).
- Protéger `main`, demander la revue des changements et le succès de la [CI](../.github/workflows/ci.yml). La CI utilise un jeton en lecture seule et ne demande aucun secret npm, privilège de virtualisation ou accès à un appareil. Réserver les secrets de signature à une procédure de publication distincte.
- Pour chaque version, choisir un tag sur la révision validée, reconstruire l’archive à partir du dépôt public propre et publier ensemble l’archive, son empreinte et les notes de version. Indiquer versions de Rust et QEMU, profils exécutés, limites connues, changements de stockage et procédure de retour. Distinguer une validation QEMU d’une qualification sur matériel.
- Avant de publier des binaires, vérifier les obligations de chaque licence, les sources correspondantes, les scripts nécessaires à la reconstruction et les éventuelles informations d’installation requises. Voir les [sections 4 à 6 de la GPL](../LICENSE) et le [processus de version système](system-releases.md). Un binaire de test signé avec une identité jetable ne doit pas servir de version de production.
