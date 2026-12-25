# Tablette MT6763 : observations, pas spécification constructeur

Ce document décrit **l'inventaire initial du 2 novembre**, conservé pour traçabilité. Pour l'état actuel, consulter le [portage](../README.md), le [kit dédié](../PORTING.md) et les [essais avec restauration vérifiée du 6 novembre](2026-11-06-native-trials.json). Les limites de l'inventaire ci-dessous ne décrivent pas les opérations effectuées ultérieurement.

Inventaire en lecture seule du 2 novembre 2026. L'utilisateur signale une contrefaçon et demande de ne pas utiliser les caractéristiques annoncées. Le [relevé JSON](evidence.json) conserve les champs effectivement lus, les erreurs d'accès, les propriétés binaires en hexadécimal et les calculs. Il ne contient ni numéro de série ni contenu personnel.

**État : inventaire uniquement. Aucun noyau n'a été lancé sur la tablette ; aucun redémarrage, déverrouillage, accès root ou flash n'a été effectué.** Les lectures passent par le système installé : aucun paramètre n'est présenté comme une attestation du silicium. Les identités `CRELANDER T40_EU`, `Elephone/U2` et `Phh-Treble vanilla` sont conservées comme déclarations contradictoires, pas comme critères de sélection d'un pilote.

## Base de travail recoupée

| Élément | Observations | Conclusion utilisable à ce stade |
| --- | --- | --- |
| Architecture CPU | `uname -m=aarch64`, huit processeurs dans `/proc/cpuinfo`, huit nœuds CPU, implementer `0x41`, part `0xd03`, compatibles `arm,cortex-a53` | ARM64, huit Cortex-A53 probables ; initialiser un seul cœur pour les premières étapes |
| Famille de SoC | Plusieurs identifiants MT6763, compatible `mediatek,mt6763`, GPU courant annoncé par son pilote `Mali-G71` | MT6763 est l'hypothèse technique la mieux recoupée ; sa révision matérielle n'est pas attestée |
| RAM | `/memory/reg` décrit `0x40000000..0x100000000`, et les zones mémoire couvrent 786 432 pages de 4 096 octets | Classe de mémoire de 3 Gio, sous réserve de validation matérielle ; aucun usage des 12 Gio annoncés |
| RAM gérée | 734 777 pages gérées = 3 009 646 592 octets, environ 2,803 Gio | Cohérent avec une machine de 3 Gio et ses réservations, incompatible avec le `MemTotal` de 12 Gio |
| Affichage actif | `wm size=800x1280`, `fb0/modes=U:800x1280p-0`, stride 3 200, 32 bits/pixel | Surface active 800 × 1280, stride de 3 200 octets ; ordre des couleurs et adresse physique à confirmer |
| Tactile actif | `getevent -lp` expose X `0..800`, Y `0..1280` ; seul `0-0040` est lié au pilote `mtk-tpd`, nom `cap_touch_gsl` | Candidat contrôleur GSL sur le bus I²C 0, adresse 7 bits `0x40` ; modèle et firmware inconnus |
| Stockage | eMMC exposée sous `mmcblk0`, partitions nommées accessibles ; capacité du contrôleur et partitions brutes refusées à l'utilisateur shell | Type apparent eMMC ; **capacité physique inconnue** |
| Bootloader | `flash.locked=0`, `verifiedbootstate=orange` depuis le système courant | Se déclare déverrouillé ; réponse directe du bootloader et support d'un démarrage temporaire non vérifiés |

Les plages tactiles sont des valeurs min/max rapportées, pas une justification pour ajouter un pixel à la taille d'affichage. Les bornes devront être normalisées et limitées par le futur pilote.

## Incohérences à traiter explicitement

- `/proc/meminfo` affiche 12 582 912 kB, soit 12 Gio, malgré une plage RAM de 3 Gio et environ 2,8 Gio gérés. Cette valeur est exclue du calcul de la mémoire utilisable.
- Le device tree annonce un tactile 1080 × 1920 et un ancien nom de dalle FHD, alors que framebuffer et tactile actifs indiquent 800 × 1280. Le nom de dalle n'est pas retenu.
- Les champs MediaTek `chosen/atag,videolfb-*` ne forment pas un contrat de framebuffer validé. Les octets `5e605000` pour la partie basse de l'adresse et `017bb000` pour la taille ne concordent pas, si on les interprète comme cellules big-endian, avec la réservation de framebuffer `0x7f140000`, taille `0x00db0000`. Aucun de ces emplacements ne sera utilisé sans clarification du format et de la transmission par le bootloader.
- Le nom `interrupt-controller@40001000` ne correspond pas à son premier registre `0x0c000000`. De même, le nœud `atf-reserved-memory@44610000` contient un `reg` à `0x54600000`. Les suffixes des noms de nœuds ne sont jamais des adresses de référence.
- Plusieurs nœuds de capteurs et de contrôleurs tactiles existent sans pilote associé. Leur simple présence ne prouve pas qu'une puce est montée sur la carte.

## Registres candidats pour le portage

Les valeurs ci-dessous proviennent de `reg` décodé avec les largeurs `#address-cells=2`, `#size-cells=2` lues dans le parent. Elles constituent des candidats documentés, pas des adresses à écrire depuis la session ADB.

| Contrôleur | Contrat observé | Différence avec le noyau QEMU |
| --- | --- | --- |
| Interruptions | Compatible GICv3, distributeur `0x0c000000`, redistributors `0x0c100000` | GICv3 est testé dans QEMU avec un seul état de sécurité ; le firmware de la tablette impose un contrat distinct à vérifier |
| UART0 | Compatible `mediatek,mt6735-uart`, premier bloc `0x11002000` | Ce n'est pas le PL011 de QEMU ; protocole de registres, horloge et brochage à porter |
| Timer | Compatible `arm,armv8-timer`, fréquence DT déclarée 13 MHz | Lire et vérifier `CNTFRQ_EL0` dans notre amorçage ; ne pas imposer la fréquence du DT |
| PSCI | `arm,psci-0.2`, méthode `smc` | Services du firmware à valider avant d'activer d'autres cœurs ou d'éteindre l'appareil |
| Écran | Chemin MediaTek/DSI, framebuffer `mtkfb` | RAMFB/fw_cfg de QEMU n'existent pas sur la tablette |
| Tactile | Liaison I²C runtime `0-0040` | virtio-input de QEMU n'existe pas sur la tablette |

Les zones réservées statiques sont intégralement conservées dans le JSON. Cinq réservations actives ne donnent qu'une taille et une fenêtre d'allocation : connectivité, lectures DRAM, partage SSPM et CMA. Leurs emplacements réellement alloués ne sont pas connus. Le script refuse donc d'en déduire une adresse de chargement « sûre ».

## Travail nécessaire avant un premier démarrage physique

1. Établir le format et les paramètres d'entrée réellement acceptés par le bootloader, ainsi qu'une méthode de récupération connue pour cette carte. La présence d'une ROM générique installée ne prouve pas que `fastboot boot` fonctionne.
2. Obtenir les informations manquantes sur la mémoire réservée et la transmission du framebuffer ; ne pas recycler les adresses de QEMU ou celles d'un autre téléphone.
3. Écrire les pilotes Rust GICv3, UART MediaTek et la couche de démarrage de cette carte ; contrôler à l'exécution les registres d'identification accessibles.
4. Valider la dalle, son initialisation et le contrôleur tactile exact. Les noms génériques et les déclarations de capteurs ne suffisent pas.
5. Effectuer ensuite un essai temporaire préparé et récupérable, avant toute modification persistante.

Les contrôles directs de capacité RAM/flash et la confirmation d'un démarrage temporaire restent à faire. L'inspection actuelle préserve le système existant et ne contient aucun script de déploiement vers la tablette.

## Références de décodage

Le numéro de partie Cortex-A53 `0xD03` est documenté par [Arm](https://developer.arm.com/community/arm-community-blogs/b/soc-design-and-simulation-blog/posts/comparing-arm-cortex-a72-and-arm-cortex-a57). Le décodage des cellules `reg` suit la [spécification Devicetree](https://devicetree-specification.readthedocs.io/en/stable/devicetree-basics.html#reg). La signification déclarative de l'état orange est décrite dans le [protocole de démarrage existant](https://source.android.com/docs/security/features/verifiedboot/boot-flow#communicating-verified-boot-state-to-android) ; elle n'authentifie pas la réponse d'un système modifié.

La fiche commerciale du vendeur ne sert pas de référence de capacité. Les informations MediaTek sur la famille de processeurs peuvent orienter une recherche de documentation, mais ne prouvent ni le modèle du silicium monté ni les composants de cette unité.
