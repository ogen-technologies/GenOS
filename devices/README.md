# Paquets de support d’appareil (BSP)

Un BSP décrit une carte et un contrat de démarrage précis. Ce n’est ni une copie de l’OS ni un nom commercial détecté à l’exécution. Le noyau, les services, la sécurité et l’UI restent communs ; Rust sélectionne et lie une seule composition matérielle à la compilation.

Le compagnon [OGEN Device Lab](../tools/device-lab/README.md) prépare ces paquets à partir d'un inventaire initial complet, même pour une carte inconnue. `python3 tools/device-lab/main.py inspect` produit un tableau de bord privé des treize domaines matériels, de leurs dépendances et des tests disponibles ou à implémenter. Le registre de diagnostics hôte `support/lab_adapters.py` reste séparé du registre de déploiement de production.

| Dossier | État | Rôle |
| --- | --- | --- |
| `qemu-virt/` | Testable | Composition ARM64, GICv2/GICv3, mémoire, pilotes, liaison et diagnostic VirGL |
| `qemu-x86-64-uefi/` | Référence virtuelle | x86-64 natif, q35/OVMF, chargeur Rust signé, GOP CPU et pilotes PCI ; aucune installation physique admise |
| [`asus-tuf-f15-fx506he/`](asus-tuf-f15-fx506he/DEVICE_LAB.md) | Recherche | Portable Intel/NVIDIA, topologie réelle, portage préparé et essais virtuels |
| [`mt6763-tablet/`](mt6763-tablet/README.md) | Expérimental | Démarrage normal, tactile et stockage chiffré de qualification validés ; [laboratoire](mt6763-tablet/DEVICE_LAB.md), [installation](mt6763-tablet/INSTALLATION.md) |
| `boot-probe/` | Diagnostic | Entrée ARM64 minimale, exceptions et tests de transfert firmware |
| `_template/` | Modèle exclu du catalogue | Point de départ pour une carte précisément identifiée |
| `support/` | Bibliothèque hôte | Compilation, paquets, adaptateurs et inspection USB ; jamais embarquée |
| `lab-agent/`, `lab-volume/`, `volume-contract/` | Contrats partagés | Mesures et calibration, qualification chiffrée, propriété d'un volume ; aucune identité de carte |
| [`lab-protocol/`](lab-protocol/README.md) | Diagnostic, transport à qualifier | Rapport USB natif public, borné et sans écritures ; contrôleur fourni par chaque BSP |

Chaque périphérique conserve ses procédures dans son propre `DEVICE_LAB.md`,
son installation dans `INSTALLATION.md`, ses preuves dans `evidence/` et ses
références dans `reference/`. Le README du compagnon explique seulement le
fonctionnement commun. Les sauvegardes et journaux restent privés sous
`state/devices/<identifiant>/` ; les captures de session gardent leur liaison
à l'unité et au journal. Le [modèle de guide](_template/DEVICE_LAB.md) fixe
cette organisation pour les prochains périphériques.

`device.json` versionne l’identité, les variantes, les sources Rust, le script de liaison, l’entrée CPU, la fenêtre de chargement ELF, la politique d’affichage et l’adaptateur de déploiement. Les preuves restent dans `devices/<appareil>/evidence/` : une observation du système installé ne devient jamais automatiquement une adresse ou un pilote fiable.

```sh
source scripts/env.sh
make devices
make device-info DEVICE="$DEVICE_ID"
make device-plan DEVICE=qemu-virt VARIANT=gic3 SCREEN=phone-qhd
make run DEVICE=qemu-virt VARIANT=gic3 SCREEN=phone-qhd
make package DEVICE=qemu-virt VARIANT=gic3 SCREEN=phone-qhd
```

Les commandes existantes `make run GIC=3 SCREEN=phone-qhd`, `scripts/build_kernel.py` et `scripts/run_qemu.py` restent compatibles. `VARIANT` est prioritaire sur l’ancien `GIC`. `make deploy` utilise le même adaptateur que `make run`. Pour inspecter le déploiement sans compiler ni lancer :

```sh
python3 scripts/device.py deploy --device qemu-virt --variant gic3 --screen phone-qhd --dry-run
```

L’adaptateur disponible lance QEMU. Il ne choisit aucun périphérique USB. Demander une compilation, un paquet ou un déploiement pour la tablette produit les raisons du blocage avant tout appel à Cargo ou à un outil matériel. Aucun protocole de flash n’est présumé pour un téléphone futur.

## Préparation d'un périphérique physique

La [chaîne de découverte et de production](../docs/device-pipeline.md) permet aussi de commencer sans profil : `discover`, `analyze-device`, `prepare-device`, `port-plan` et `check-device-image`. Elle groupe les lectures, conserve les captures privées pour l'analyse hors ligne et réutilise les règles de firmware liées à leurs empreintes. Les profils générés restent non exécutables jusqu'aux validations du BSP.

Les sources communes de l'OS restent dans `kernel/`, `crates/` et `user/`. Tout le support spécifique est regroupé ici : `devices/<appareil>/device.json`, sources BSP, `evidence/` pour les observations et `reference/` pour les guides fournis. `scripts/device.py` et le paquet Python `scripts/device_support` sont des points d'entrée compatibles vers `devices/support/` ; les commandes existantes ne changent pas. Les références propres à une carte restent dans son dossier et ne deviennent pas automatiquement des dépendances de l’OS.

```sh
python3 scripts/device.py inspect --device "$DEVICE_ID"
python3 scripts/device.py snapshot-boot --device "$DEVICE_ID"
python3 scripts/device.py inspect-boot CHEMIN_LOCAL/boot.img
```

`inspect` sélectionne un unique transport USB autorisé et vérifie les déclarations board/hardware du profil avant l'inventaire. Ajouter `--serial` en présence de plusieurs appareils. Le modèle commercial n'est jamais un sélecteur. Ces déclarations servent à éviter un mauvais appareil, sans authentifier son silicium. Le rapport distingue observation, contradictions et état de portage ; il ne promeut jamais un BSP en cible démarrable.

`snapshot-boot` exige un accès root déjà disponible, sans le demander lui-même. Il lit uniquement `boot`, `recovery` et `dtbo` : au plus 64 Mio par partition et 128 Mio au total. Il vérifie taille et SHA-256 distant avant/après la copie ; une interruption ou une divergence ne publie pas de manifeste de réussite. Les originaux restent privés et en lecture seule sous `state/devices/<appareil>/recovery/<date>/`, hors Git ; une nouvelle sauvegarde ne remplace jamais la précédente. Ce n'est pas une sauvegarde complète de l'appareil ni une preuve de restauration. Les commandes d'inspection ne redémarrent, ne déverrouillent et n'écrivent aucune partition.

`inspect-boot` décrit les conteneurs historiques v0/v1/v2 de la copie locale sans charger leur noyau. Les adresses déclarées ne deviennent pas une carte mémoire OGEN. Un `device.json` ne peut contenir ni commande shell ni adaptateur de flash arbitraire.

Les essais physiques passent par des [commandes de diagnostic distinctes](boot-probe/README.md) : `probe-package`, `probe-run` pour le RAM boot, `probe-trial` pour un essai sur la seule partition recovery suivi de sa restauration, et `probe-restore` pour reprendre une restauration interrompue. Leur contrat est `probe.json`, indépendant du catalogue des versions déployables. Les réponses USB `FAILED` restent des échecs même quand l'exécutable hôte retourne le code zéro. Les réponses `OKAY` n'attestent jamais l'exécution de Rust.

## Contrat Rust

`gen_hal::Platform` fournit les types console, affichage, entrées, interruptions, bloc, entropie et réseau, leurs initialisations privilégiées et les observations facultatives. Le timer CPU délègue les interruptions de périphérique à ce contrat. L’adressage réseau appartient au BSP ; l’adresse du service distant et sa politique d’accès restent dans le service. L’affichage fournit son adresse de capture de diagnostic lorsqu’elle existe.

`kernel/src/platform/mod.rs` ne contient que des alias génériques. Le script de construction lit le manifeste, vérifie l’architecture et les fonctionnalités Cargo, sélectionne `Board` dans le fichier Rust déclaré, puis le linker et l’entrée CPU. Cette seconde validation s’applique aussi lors d’un appel direct à Cargo. Le JSON et son parseur ne sont pas embarqués dans l’OS.

Les protocoles de contrôleur réutilisables restent dans `kernel/src/drivers/`, sélectionnés par les fonctionnalités `driver-*`. La carte assemble les adresses, IRQ, horloges et réservations DMA. Le code réellement commun à plusieurs cartes d’un même SoC pourra être partagé par leurs BSP ; les particularités de dalle, tactile et alimentation restent dans chaque carte. Les vues et les services ne doivent pas importer un BSP.

## Images et paquets

La [bibliothèque Device Lab](../docs/device-campaigns.md#bibliothèque-dimages)
archive les images dans un stockage commun dédupliqué, avec des manifestes
séparés par carte et variante. Les diagnostics et retours réservés restent liés
à leur unité ; l’archivage ne les promeut pas en versions déployables.

`devices/support/` est la bibliothèque hôte : catalogue typé, recette résolue, construction, intégrité des artefacts et adaptateur QEMU. Les profils ne contiennent aucune commande shell. Chaque compilation vérifie les segments du véritable ELF contre la fenêtre de chargement de la carte, notamment l’absence de segment à la fois inscriptible et exécutable et la garde de pile.

Le manifeste d’image lie version de l’OS (version du workspace Cargo), appareil, variante, architecture, tests activés, définition, disposition, empreinte du BSP et SHA-256 du binaire. Un lancement refuse un manifeste absent, ancien ou incompatible. Après cette migration, recompiler les anciennes images. Les caches QEMU existants sont conservés ; les définitions partagent leurs dépendances compilées. Les variantes de carte et les tests de fautes restent séparés.

Pour ARM, `make package` produit une archive compressée dans `target/packages/<appareil>/<variante>/`, contenant `gen-kernel` et `manifest.json`. Pour la référence PC, il produit le [bundle EFI autonome](../docs/pc-bringup.md#distribuer-une-version-pc-sans-reconstruire-chez-le-consommateur), avec kernel, signature, contrats et provenance ; sa consommation ne compile et ne signe rien. Le nom dépend du contenu et le paquet est revérifié avant réutilisation. Ce sont des paquets de développement transportables, sans permission d'écrire une partition ou de désactiver Secure Boot. Une somme de contrôle détecte un mélange de builds ; l'authentification d'un éditeur demande les autorités externes décrites dans le guide. Les images de diagnostic/fautes sont exclues de `package` et `deploy`.

Pour lancer cette version précisément, utiliser `python3 scripts/device.py deploy --device qemu-virt --variant gic3 --screen phone-qhd --package CHEMIN_DU_PAQUET` ou sélectionner `qemu-x86-64-uefi` pour un bundle PC. La version appartient à l'archive sélectionnée ; un changement de version du checkout ne la remplace pas. L’outil conserve les contrôles indépendants ISA/BSP/affichage, prépare seulement des noms de fichiers connus et les conserve jusqu’à l’arrêt de QEMU. Une compilation concurrente ne peut pas remplacer cette version. Aucun chemin contenu dans l’archive n’est extrait directement ; les fichiers temporaires sont supprimés à la fermeture. Le bundle PC ouvre un disque preview neuf, distinct du coffre de développement.

## Ajouter une carte physique

Suivre d'abord les [admissions de sécurité](../docs/device-safety.md). Les
sauvegardes, une UI visible et un retour ponctuel au chargeur ne suffisent pas :
recharge réelle, secours indépendant, restauration et reprise doivent être
qualifiés dans cet ordre avant toute installation permanente. Un nouveau BSP
enregistre son vérificateur de preuves dans le code de Device Lab ; le profil
JSON ne peut ni autoriser des écritures ni importer une qualification étrangère.

1. Copier `_template/` vers un identifiant de carte stable ; conserver `status: research`. Documenter modèle exact, révision, SoC et éléments encore incertains. Un nom commercial sans variante de carte ne suffit pas.
2. Confirmer le contrat d’entrée CPU, les réservations firmware, le format accepté par le chargeur et la récupération. Préparer console, IRQ/timer, mémoire, entropie, affichage, tactile et stockage à partir des composants réellement présents.
3. Ajouter la composition `Board`, son linker et, si nécessaire, une entrée spécifique. Enregistrer sa fonctionnalité `platform-*` et les seuls `driver-*` requis dans Cargo. Les limites actuelles de la HAL/MMU doivent être satisfaites ou explicitement étendues.
4. Implémenter et tester un adaptateur hôte nommé pour le mécanisme réellement accepté. Ajouter sa validation au catalogue et sa sélection au déploiement. Une commande USB arbitraire dans le JSON n’est jamais exécutée.
5. Valider les contrats et une récupération sur l’appareil avant de déclarer le port supporté. Ajouter les tests de démarrage, mémoire, droits et révocation propres à ce BSP. Le support QEMU ne constitue pas une validation matérielle.

`make fmt` contrôle aussi les sources BSP ; `make test-tools` couvre les profils non démarrables, chemins, variantes, images incompatibles, archives et fenêtres ELF. Les tests QEMU existants passent par la nouvelle chaîne de compilation et ses adaptateurs.
