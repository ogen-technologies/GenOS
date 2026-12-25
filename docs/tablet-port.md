# Première tablette · notes d’inventaire historiques

Pour une nouvelle unité, consulter le [guide actuel](installation.md#appareil-android-physique) et le [dossier du laboratoire](../devices/mt6763-tablet/INSTALLATION.md). Les constats ci-dessous décrivent les premières étapes du portage.

L'état du portage et les observations récentes sont conservés dans [le dossier MT6763](../devices/mt6763-tablet/README.md). Les identités commerciales et les propriétés système ne sont pas des preuves : l'utilisateur signale une contrefaçon, et plusieurs contradictions ont été observées, jusque dans le device tree. Le portage utilisera uniquement des paramètres recoupés, puis vérifiés lors de l'amorçage. La cible exécutable actuelle reste l'ARM64 virtuel.

Sa fiche de portage est désormais enregistrée dans `devices/mt6763-tablet/device.json`, en état `research`. `make device-info DEVICE=mt6763-tablet` affiche ses éléments manquants. La chaîne commune refuse compilation et déploiement avant tout appel matériel tant que le port n’est pas implémenté ; voir [l’organisation des BSP](../devices/README.md).

Un [diagnostic natif distinct](../devices/boot-probe/README.md) a maintenant confirmé l'entrée ARM64 réelle : motif Rust stable, traces CPU EL2/EL1, DTB et timer 13 MHz relevés sur la carte. La [preuve matérielle](../devices/mt6763-tablet/evidence/2026-11-06-native-cpu-state.json) conserve ses limites et les empreintes complètes après restauration de recovery. L'outil hôte propose des essais RAM et des essais recovery avec journal durable et restauration de l'original. Le noyau complet et ses pilotes restent à porter ; le profil de l'OS conserve donc son état de recherche.

## Inventaire en lecture seule

Si le système actuellement installé expose ADB, brancher la tablette, activer le débogage USB et autoriser cet ordinateur, puis lancer depuis le projet :

```sh
python3 scripts/device.py inspect --device mt6763-tablet
```

Le script lit une liste explicite de propriétés, les compteurs mémoire, les identifiants CPU exposés, des métadonnées de framebuffer et de tactile, ainsi qu'un sous-ensemble du device tree. Il n'enregistre pas les événements tactiles, les fichiers personnels, les identifiants téléphoniques, le numéro de série, le CID eMMC ou les arguments de démarrage complets. Il ne redémarre pas, ne déverrouille pas et ne flashe rien. Les refus d'accès sont conservés, sans demande de root ni tentative de contournement.

Le rapport est local : `artifacts/devices/mt6763-tablet/inspection.json`, accompagné de son résumé `.txt`. Avec plusieurs appareils, `--serial` permet d'en sélectionner un ; la collecte reste attachée à son transport USB. Un appareil réseau ne sera pas choisi automatiquement. Les erreurs du serveur ADB hôte sont distinguées d'une tablette absente. L'ancienne commande `scripts/inspect_tablet.py` reste disponible pour l'inventaire générique, sans sélection de BSP, dans `artifacts/tablet-report.*`.

La commande `snapshot-boot` du même outil conserve uniquement les partitions d'amorçage avec leurs empreintes dans `state/devices/mt6763-tablet/recovery/`. Elle requiert un accès root déjà disponible ; elle ne l'active pas. Le guide fourni et ses empreintes d'origine sont conservés dans `devices/mt6763-tablet/reference/crelander-t40/`. Ce contexte concerne la maintenance du système préexistant et ne fournit aucun pilote natif OGEN.

ADB est uniquement un outil de diagnostic de l'ordinateur pour le système déjà présent sur la tablette. Il n'est pas embarqué dans Gen OS et ne devient pas une dépendance du noyau. Toute observation transite par le noyau installé, qui peut mentir. Les recoupements augmentent la confiance mais ne remplacent pas une lecture directe des registres et une validation mémoire dans notre futur code d'amorçage. L'inventaire ne produit jamais automatiquement un profil marqué démarrable.

## Décisions après identification

1. Identifier l'architecture réelle, le SoC, la carte, la RAM et les documents disponibles.
2. Confirmer le mécanisme de démarrage, le verrouillage et une méthode de récupération spécifique à cet appareil.
3. Déterminer si une image peut être chargée temporairement sans écrire de partition, avec un format accepté par le bootloader. Ne pas présumer de l'existence de `fastboot boot`.
4. Définir une couche `board` dédiée : entrée CPU, mémoire, horloge, UART, interruptions.
5. Porter l'alimentation, l'écran, le tactile, le stockage, puis les capteurs et radios, séparément.
6. Définir pour chaque périphérique la coupure matérielle réelle, les droits DMA et les contraintes de firmware.
7. Ajouter les garanties d'isolation et de chaîne de confiance avant toute utilisation confidentielle.

La ROM de démarrage gravée dans le SoC et certains firmwares de contrôleurs ne peuvent pas être remplacés par un projet Rust générique. Il faut déterminer lesquels peuvent être évités, remplacés ou isolés. Le projet vise une pile OS propre ; il ne prétend pas remplacer le silicium et toutes ses ROM.

**Ne pas flasher l'ELF QEMU sur la tablette.** Ses adresses, son contrôleur d'interruptions, son écran et son format de chargement correspondent uniquement à la carte virtuelle documentée.
