# CRELANDER T40 : préparation du port natif OGEN

**État au 8 novembre 2026 : le noyau commun, l'UI OGEN, le tactile calibré et la chaîne de stockage chiffré native sont validés dans l'aperçu expérimental.** Le [volume fichier chiffré](evidence/2026-11-08-native-encrypted-volume.json) a passé deux commits, un remontage et la vérification après reset avec gen-cypher v7 : 513 lectures, 259 écritures et cinq barrières, en 1,53 seconde pour le cycle natif. Les gardes sont intactes, le fichier est supprimé et boot/recovery sont relus conformes. Le volume système permanent et le démarrage autonome restent à intégrer ; le profil reste `research`. Voir les [jalons de portage](PORTING.md).

Le [diagnostic tactile regroupé](evidence/2026-11-07-native-touch-transport-matrix.json) isole le réglage I²C : les deux cas avec les diviseurs d'origine passent ; les deux conservateurs échouent sur le reset. Le microcode exact se charge, le statut devient prêt et des contacts bruts sont lus. La [calibration native](evidence/2026-11-07-native-touch-calibration.json) a passé les cinq cibles sans reprise : écart maximal d’environ 10,6 pixels sur les deux contrôles indépendants. Le [réemploi du profil](evidence/2026-11-07-native-touch-reuse-msdc.json) est aussi confirmé sur la tablette : OGEN apparaît sans mire et les gestes répondent. Chaque essai a terminé la restauration et la relecture complète des originaux. [Device Lab](../../tools/device-lab/README.md) conserve les mesures et les références sans refaire les essais déjà validés.

La [lecture native de la configuration eMMC](evidence/2026-11-07-native-emmc-configuration.json) est validée : 512 octets complets, champs et empreinte recoupés, 61 071 360 secteurs de 512 octets exposés par la carte (29,12 Gio), cache désactivé au handoff. Le [parcours GPT natif](evidence/2026-11-07-native-gpt-layout.json) a ensuite validé 67 lectures CMD17 : MBR, deux en-têtes et deux tableaux complets, 35 partitions disjointes et CRC `ce949110` identiques à la référence du même exemplaire. Les rapports se réexportent depuis le journal sans redémarrer. Ce diagnostic GPT est resté en lecture seule ; aucun volume OGEN n'est revendiqué.

Le [premier parcours d'écriture](evidence/2026-11-08-native-file-write.json) est également validé : trois CMD24 limités à deux secteurs d'un fichier de 16 Kio, statut carte prêt et contrôleur restitué à chaque fois. La première donnée a été restaurée et le marqueur de la seconde a été relu après redémarrage, avec tous les octets de garde intacts. Le fichier a ensuite été supprimé. Un délai USB lors du redémarrage de restauration a été résolu après réidentification Fastboot, sans nouveau flash ni second essai natif. Cette preuve ne donne pas encore de volume système à OGEN et ne teste pas une coupure d'alimentation.

## Organisation

Le [retour automatique Fastboot](evidence/2026-11-08-native-fastboot-return.json) et le [démarrage normal](evidence/2026-11-08-native-normal-boot.json) sont qualifiés. Les procédures de diagnostic et de calibration propres à cette tablette sont dans [DEVICE_LAB.md](DEVICE_LAB.md). Le transfert du volume et le démarrage permanent sont décrits séparément dans [INSTALLATION.md](INSTALLATION.md).

- [Kit de portage isolé](PORTING.md) : bibliothèque Rust `no_std`, tests de ressources/mémoire/pilotes, workflow local et étapes matérielles explicites ; aucune intégration automatique au noyau commun.
- `port/src/paging.rs`, `mmu-test/` : tables de pages de 4 Kio et vérification des protections CPU en EL1/EL2 sous QEMU ; les voisins firmware du framebuffer restent non mappés.
- `port/src/watchdog.rs`, `port/src/interrupts.rs`, `firmware_rng.rs` : protocoles natifs vérifiés par les diagnostics ; la qualité de l'entropie et l'intégration de production restent à établir.
- `development.json`, `core-preview/`, `core_preview.py` : composition expérimentale du noyau commun, distincte du profil de production ; entrée tactile calibrée ; écritures possibles seulement avec un bail de fichier de laboratoire explicitement embarqué.
- `core_check.py` : rejoue l'entrée et les validations DTB/mémoire de l'image exacte en EL1/EL2 avant son essai USB ; les contrôleurs MediaTek ne sont pas émulés.
- `lk_memory_check.py` : exécution hors ligne des demandes de réservation du LK exact ; les 200 Mio destinés au noyau sont recoupés avec ses journaux, sans accorder de mémoire libre au noyau commun.
- `ram_image.py`, `ram_trial.py` : diagnostic expérimental du passage du DTB par le LK exact de cette carte, en RAM uniquement, avec empreintes contrôlées avant et après.
- `device.json` : profil déclaratif et blocages, sans adresse matérielle déduite d'un nom commercial.
- `probe.json`, `probe.rs`, `handoff.rs` : contrat du diagnostic, primitives de carte et décodage des réservations firmware ; distincts des pilotes de production.
- `evidence/` : observations datées, format du boot sauvegardé, réponses directes du bootloader ; aucun numéro de série ni fichier personnel.
- `reference/crelander-t40/` : paquet fourni, conservé à l'identique avec ses manifests vérifiés. Il décrit le système LineageOS préexistant, ses caméras et son audio ; il ne constitue pas un BSP OGEN. Ses binaires de maintenance restent locaux et ignorés par Git, sans lien avec Cargo.
- `state/devices/mt6763-tablet/` à la racine du dépôt : sauvegardes privées exclues de Git ; aucune copie de partitions utilisateur ou de calibration.

Le dossier temporaire `crelander-t40-skills` à la racine a été supprimé après déplacement et vérification intégrale des SHA-256. Les guides historiques ne sont pas réécrits : leurs affirmations sont distinguées des lectures actuelles ci-dessous.

## Matériel observé

| Source | Observation | Portée |
| --- | --- | --- |
| USB, propriétés recoupées, DT | `k63v2_64_bsp`, `mt6763`, ARM64, huit CPU de partie `0xd03` | Cohérent avec MT6763 / Cortex-A53 ; révision du silicium non attestée |
| DT et zones mémoire | Plage RAM de 3 Gio ; environ 2,803 Gio gérés | Les 12 Gio de `MemTotal` sont exclus du dimensionnement |
| Contrôleur eMMC via le noyau courant | 61 071 360 secteurs × 512 = 31 268 536 320 octets, environ 29,12 Gio | Cohérent avec une eMMC nominale 32 GB ; pas de test destructif de capacité |
| Framebuffer et traces du chargeur | 800 × 1280, stride 3 200, trois buffers ; format LK `eBGRA8888` | Motif Rust stable observé ; présentation et pilote de production à intégrer |
| Tag vidéo complet et réservation FDT | `0x7f140000`, `0xdb0000` octets, dalle `jd9365da_h3_hd_dsi_vdo_boe_n91` | Cohérents entre le tag empaqueté et `mblock-5-framebuffer` ; les propriétés annexes de `videolfb` donnent une autre adresse et sont rejetées |
| Journaux RAM du noyau installé | Réservation `0x54410000..0x544f0000`, console `0x5449f000` de 256 Kio, ECC désactivé | Voie de diagnostic bornée ; sa conservation après reset n'est pas garantie |
| Tactile lié au pilote | `cap_touch_gsl`, I²C `0-0040` | Microcode, alimentation, transport et calibration native validés ; intégration de production et veille à terminer |
| Guide fourni, maintenance fonctionnelle observée | Caméras S5K3L2 / GC5025, provider courant à deux caméras | Informations de portage ; les HAL Android ne sont pas des pilotes Rust réutilisables |
| Bootloader interrogé directement | `unlocked: yes`, `secure: no`, version `k63v2_64_bsp-12d4dc0-20251226153316-20251226160911` | Réponse du chargeur ; ne constitue pas une chaîne de confiance vérifiée |
| Bootloader, tailles interprétées en hexadécimal | boot/recovery 32 Mio, dtbo 8 Mio, system 4 Gio, téléchargement max 128 Mio | Recoupées avec les tailles des blocs du système installé |

Le chargeur n'a pas fourni `product`, `has-slot:boot` ou `is-userspace` lors de la première interrogation. Une variable absente n'est jamais interprétée comme un booléen négatif. Voir les réponses exactes dans [le relevé du bootloader](evidence/2026-11-06-bootloader.json) et [l'inventaire USB](evidence/2026-11-06-usb.json).

## Sauvegardes et format d'amorçage

Les partitions `boot`, `recovery` et `dtbo` ont été copiées sous `state/devices/mt6763-tablet/recovery/20261106T193211.502866Z/`, soit 72 Mio. Le dossier est privé ; les images sont en lecture seule et leurs SHA-256 correspondent à la partition avant et après transfert. Un DTB runtime de 152 763 octets et le plan `/proc/iomem` restent également dans ce dossier privé, car les arguments du firmware peuvent contenir des identifiants. Les [empreintes publiables](evidence/2026-11-06-boot.json) ne contiennent pas ces données.

Le SHA-256 de `boot.img` est `f9940de6849bd97317a08d307aede51afdade2cee6f1bd16e0eb7e87038efbd8`, identique à la référence du guide fourni. Le conteneur actuel est v1, pages de 2 048 octets, noyau gzip de 8 991 033 octets, sans ramdisk ni second étage. Il déclare un chargement à `0x40080000` et les tags à `0x54000000`. Ces valeurs décrivent l'image existante ; elles n'autorisent pas à déplacer arbitrairement l'ELF QEMU.

Le parseur hôte vérifie le [format du conteneur](https://android.googlesource.com/platform/system/tools/mkbootimg/+/refs/heads/main/include/bootimg/bootimg.h). Le [contrat d'entrée ARM64](https://docs.kernel.org/arch/arm64/booting.html) aide à identifier les exigences de transfert du firmware. Aucun noyau Linux, composant Android ou blob du guide n'est lié à OGEN.

L'aller-retour ADB → bootloader → système installé fonctionne. La première lecture `getvar` après énumération peut répondre `FAILED` avec un code de sortie hôte zéro ; les lectures sont répétées au plus trois fois et leur réponse réelle est vérifiée. Une mutation n'est jamais réessayée aveuglément.

Le chargeur acquitte `fastboot boot` pour l'original et pour les diagnostics natifs. Les essais visuels sont revenus au système habituel sans motif Rust observé. Le premier essai par `recovery` a été relu exactement sur la tablette, puis retiré : les 32 Mio de recovery restaurés correspondent à la sauvegarde et l'empreinte de boot est inchangée. L'utilisateur a dû rallumer l'appareil après son passage en mode charge. Aucun `erase`, déverrouillage ou remplacement de `boot`, `preloader`, `lk`, `vendor`, données ou calibrations n'a été réalisé.

Un second essai recovery utilise uniquement les traces CPU/DTB, sans accès à l'écran ni à l'UART. Les deux essais recovery présentent un retour intermédiaire au BootROM après environ trente secondes, puis au système en mode charge. Cela est compatible avec un reset de surveillance, mais ne localise pas la faute et ne prouve pas que Rust ait été exécuté. Les essais RAM n'ont fourni aucune ligne native récupérable. Les journaux de session privés dans `state/devices/mt6763-tablet/trials/` portent l'état de chaque restauration : **`restore_pending: true` exige une reprise, même si le système habituel redémarre**.

La seconde restauration a été terminée le 6 novembre à 21:40 UTC après sélection physique de Fastboot : empreintes complètes de `recovery` et `boot` conformes aux originaux, démarrage normal terminé, SELinux `Enforcing`. Les journaux de cet essai et de sa reprise sont résolus. Le [bilan des essais](evidence/2026-11-06-native-trials.json) conserve les résultats et leurs limites sans identifiant privé.

Un [essai ultérieur uniquement en RAM](evidence/2026-11-06-ram-handoff.json) a fourni le DTB à l'adresse attendue par le LK inspecté. Le retour normal et les empreintes boot/recovery/LK ont été vérifiés à 22:26:53 UTC. L'instant du diagnostic n'a pas été observé visuellement et aucune trace Rust n'a été récupérée ; le démarrage natif reste non confirmé. Les détails de cette hypothèse, ses limites et son outillage restent dans le [kit de portage](PORTING.md).

L'[essai de trace SRAM suivant](evidence/2026-11-06-retained-recovery.json) a retrouvé le mode charge sans marqueur natif observé. La reprise par Fastboot physique a restauré puis relu intégralement recovery et boot ; aucun journal de restauration ne reste en attente. L'analyse exécutée hors ligne a ensuite reproduit deux blocages du LK exact : [précondition d'en-tête absente sur la voie Fastboot](evidence/2026-11-06-lk-cached-header.json) et [lecture hors partition avec les petits noyaux sur la voie recovery](evidence/2026-11-06-lk-dtb-window.json). L'emballage corrige cette seconde contrainte par un remplissage neutre avant le DTB. La recherche du DTB et la décompression passent avec les instructions originales du chargeur. Cela prépare un nouvel essai matériel ; ce n'est pas encore une preuve de démarrage sur la tablette.

Cet emballage corrigé a ensuite permis le [premier affichage Rust réel](evidence/2026-11-06-native-first-success.json) : l'utilisateur a vu l'anneau avec sa croix, stable après les repères colorés initiaux. La console réservée contient `stage=00000031`, correspondant à la première image terminée, avec une entrée firmware en EL2. Les octets de recovery d'essai ont été relus exactement avant restauration, puis les empreintes complètes de recovery et boot vérifiées. Le mot SRAM n'a pas été retrouvé ; la preuve repose sur le motif visuel spécifique et la trace RAM. La fréquence timer, le SCTLR et l'achèvement des 45 secondes restent à mesurer, car cette version ne conservait que son dernier enregistrement.

Le [second diagnostic natif](evidence/2026-11-06-native-cpu-state.json) a conservé les jalons CPU et les a comparés à l'état précédent : SCTLR EL2 `0x30c50830`, puis SCTLR EL1 `0x30d00800`, avec MMU et cache de données désactivés, DTB de 151 962 octets à `0x54000000` et timer mesuré à 13 MHz. L'entrée native est désormais vérifiée dans le plan de portage. La première image non cachée des trois surfaces prend environ 4,1 secondes ; la fin chronométrée et le comportement du watchdog restent à vérifier. Le noyau complet, ses protections et ses pilotes ne sont pas validés par ce diagnostic. Recovery et boot ont de nouveau été relus conformes aux originaux.

Les [commandes de diagnostic et de reprise](../boot-probe/README.md) vérifient le profil, le conteneur, les octets décompressés, le DTB et les originaux avant USB. Elles conservent le sélecteur firmware 64 bits, alignent le DTB, calculent l'identifiant du conteneur v1 et préservent l'overlay recovery. Le code Rust reste distinct du noyau et du ramdisk d'origine. Les sauvegardes brutes ne sont jamais réécrites.

## Validation locale du diagnostic

Le parseur FDT, les réservations, le tag vidéo empaqueté et l'encodage des traces sont testés sans matériel. Les tests hôte couvrent notamment les faux succès USB, les images corrompues, le mauvais appareil, l'écriture incertaine, la restauration et sa reprise après interruption. Clippy est exécuté avec avertissements interdits. Les deux démarrages du diagnostic sous QEMU passent par l'en-tête ARM64 réel, respectivement en EL1/HVC et EL2/SMC ; ils ne valident pas le firmware MediaTek.

## Travaux nécessaires pour produire une image native

| Étape | Contrat à réaliser et vérifier |
| --- | --- |
| Entrée ARM64 | Exécutable de diagnostic écrit et testé sur QEMU ; observer effectivement EL, MMU/cache, DTB et retour de contrôle sur la carte |
| Mémoire | Dix sondes de traduction réussies sur la carte avec MMU et caches actifs ; délimiter noyau/heap/DMA et traiter les réservations avant intégration à la HAL |
| Console et interruptions | Implémenter UART MediaTek, valider horloge/brochage ; adapter le GICv3 générique à l'état de sécurité du firmware |
| Présentation | Identifier la dalle réelle et son chemin DSI/scanout ; valider format, adresse et durée de vie du framebuffer, puis synchronisation |
| Interaction et alimentation | Pilote GSL exact avec firmware si nécessaire, I²C, IRQ et alimentation ; produire les événements neutres `gen_hal` |
| Coffre | Pilote eMMC, entropie matérielle fiable, partition dédiée et propriété explicite du volume avant toute initialisation chiffrée |
| Essai et déploiement | Image native distincte du paquet ELF QEMU, validation des segments et du conteneur, récupération prouvée puis démarrage natif observé |

Une capacité absente reste indisponible ; aucune source d'entropie simulée ni image de stockage Android n'est utilisée pour débloquer artificiellement la première configuration. La carte n'est marquée `supported` qu'après implémentation et essais de ces contrats.
