# Kit de portage T40

Le kit prépare exclusivement `k63v2_64_bsp` / MT6763. **Le premier passage du firmware vers Rust est confirmé sur la carte**, avec motif stable et trace de première image en EL2 ; [preuve datée](evidence/2026-11-06-native-first-success.json). Le système habituel et les partitions d'amorçage ont été vérifiés après restauration. Les pilotes et protections de production restent à intégrer ; ce dossier ne fournit pas encore une image complète d'OGEN utilisable sur la tablette.

## Frontière avec l'OS

`port/` possède son propre workspace Cargo et son verrou de dépendances. Sa bibliothèque de protocoles utilise `gen-boot` pour le décodage générique et `zeroize` pour effacer l'historique RNG. Le noyau ne la sélectionne que dans la composition expérimentale explicite `core-preview/` décrite plus bas ; QEMU et les applications n'en dépendent pas. Le profil `device.json` reste en recherche avec déploiement indisponible. Une compilation du kit ne peut pas le promouvoir en cible supportée.

| Élément | Responsabilité actuelle |
| --- | --- |
| `port/src/boot.rs` | Vérifier les ressources déclarées de cette carte ; contrôler un relevé EL/SCTLR/DTB/timer avant initialisation |
| `port/src/memory.rs` | Inventorier toutes les réservations FDT, y compris inconnues et celles de l'en-tête ; vérifier les collisions et la granularité des futurs mappings |
| `port/src/paging.rs` | Construire hors ligne des tables EL1 à pages de 4 Kio, sans élargir les fenêtres physiques ni accorder d'accès EL0 |
| `handoff.rs` | Recouper tag vidéo empaqueté, framebuffer et console RAM réservée |
| `port/src/scanout.rs` | Calculer des lignes visibles bornées ; exclure padding, autres surfaces et queue DAL |
| `port/src/uart.rs` | Protocole UART sur registres abstraits, attente bornée, protection de l'alias THR/diviseur DLAB |
| `probe.rs` | Adaptateur du petit diagnostic de carte ; réutilise le protocole UART testé |
| `porting.json` | Étapes ordonnées, dépendances et critères de validation matérielle ; observations et tests hôte restent distincts |
| `port.py` | Vérifications locales, inspection d'un DTB privé, construction et emballage du diagnostic ; aucune commande USB |
| `mmu-test/`, `mmu_check.py` | Exécutable QEMU isolé : activation MMU, accès réels et fautes de protection ; aucun conteneur flashable |
| `ram_image.py`, `ram_trial.py` | Expérience de passage du DTB propre au LK vérifié de cette carte ; préparation locale distincte du lancement USB en RAM |
| `lk_check.py`, `lk_dtb_check.py` | Exécution ARM hors ligne du LK privé exact : préconditions Fastboot, découverte du DTB et décompression ; aucun transfert USB |
| `port/src/retained.rs`, `retained_trial.py` | Progression dans un unique mot SRAM réservé au noyau, collecte avant restauration et contrôle de fraîcheur |
| `port/src/diagnostic.rs`, `observations.py` | Journal borné préservant les jalons CPU et la progression récente ; comparaison avant/après et contrôle cohérent des relevés |
| `memory-probe/`, `memory_check.py`, `memory_qemu.py` | Contrôle natif de traductions à session unique, ELF vérifié et exécution du même binaire dans un modèle QEMU avant essai physique |

La bibliothèque Rust est `no_std`, sans allocation et interdit `unsafe`. Les accès MMIO et SMC restent dans les diagnostics et dans la composition expérimentale propres à la carte. Les lecteurs et les calculs peuvent ainsi être testés sur l'ordinateur, puis compilés pour ARM64 sans remplacer les interfaces du système.

Les protocoles matériels ne deviennent communs à plusieurs appareils qu'après preuve de compatibilité. Une future carte Samsung aura son propre dossier, ses réservations, ses séquences d'alimentation et ses pilotes ; elle ne dépendra pas des paramètres T40.

## Commandes locales

Depuis la racine du projet :

```sh
python3 devices/mt6763-tablet/port.py status
python3 devices/mt6763-tablet/port.py verify
python3 devices/mt6763-tablet/port.py verify-mmu
python3 devices/mt6763-tablet/port.py inspect --dtb "$TABLET_SNAPSHOT/runtime.dtb"
python3 devices/mt6763-tablet/port.py build-probe --mode trace
```

`verify` exécute les tests Rust, les vérifications de configuration, le formatage, Clippy hôte et ARM64. `inspect` lit seulement le fichier local, avec une taille bornée, et n'affiche ni arguments de démarrage, ni numéro de série. Il rapporte séparément les contrats reconnus et les allocations encore bloquées. Une inspection réussie n'autorise pas le mapping physique.

`verify-mmu` compile un workspace autonome, puis démarre le même ELF immuable sur Cortex-A53 émulé, en EL1 puis EL2. Il vérifie les syndromes des fautes, pas seulement un message de fin. Son rapport reste explicitement `qemu-only-mmu-selftest` ; [résultat daté](evidence/2026-11-06-mmu-selftest.json). Le binaire n'a pas l'en-tête ARM64 accepté par les outils d'emballage de la tablette.

Les caches restent dans `target/device-probe/port-contracts` et les petits caches de diagnostic existants. Aucun cache du noyau ou de l'UI n'est dupliqué. Les dépendances sont verrouillées et les constructions se font hors ligne. Les binaires bruts du diagnostic sont nommés par leur contenu ; un verrou couvre compilation et conversion pour éviter de publier le résultat d'une autre variante concurrente.

Pour emballer un diagnostic à partir des originaux privés exacts :

```sh
python3 devices/mt6763-tablet/port.py package-probe --mode trace \
  --snapshot "$TABLET_SNAPSHOT" --output target/device-probe-trace/prepared-trace.img
```

L'option `--recovery` ajoute l'overlay original à l'emballage. Elle ne flashe rien. Les sorties existantes ne sont pas écrasées. Le résultat conserve le format du chargeur et le DTB de la carte, mais remplace intégralement l'exécutable par Rust. Les [commandes USB distinctes](../boot-probe/README.md) restent des essais de diagnostic avec restauration, pas un déploiement de l'OS.

## Mémoire : points établis et décisions restantes

Le DTB runtime sauvegardé contient 18 entrées retenues : 13 régions fixes et 5 demandes dynamiques non résolues. `alloc-ranges` décrit une fenêtre de placement possible, pas l'allocation effective ni une preuve de propriété. Il faut établir, pour chaque demande, si elle appartient déjà au firmware ou si elle était uniquement destinée à un pilote du système précédent. Le kit interdit un plan de production tant que cette distinction n'est pas faite. Il découvre également les nouvelles réservations : une liste de chemins connue à l'avance ne suffit pas.

La réservation de framebuffer est `0x7f140000..0x7fef0000`. Son arrondi à des blocs de 2 Mio donnerait `0x7f000000..0x80000000`, recouvrant notamment SPM, SSPM et le journal du chargeur. `check_owned_mapping` détecte ce conflit ; un test reproduit ces limites exactes. Le constructeur `paging` représente maintenant la fenêtre exacte par des pages de 4 Kio. Les pages voisines restent invalides. La propriété des réservations doit toujours être établie avant activation sur le matériel ; la MMU commune conserve son contrat actuel.

Le constructeur borne les plans à 32 régions et 96 tables. Il vérifie alignement, débordements, chevauchements, gardes, arène et budget avant toute modification. Un échec laisse les tables intactes. Il n'offre ni changement de mapping actif, ni alias, ni allocation implicite ; le résultat reste emprunté en lecture seule. Les mappings sont identitaires, limités aux 4 premiers Gio, avec code RO/exécutable, données RW/NX, constantes RO/NX, framebuffer non caché et MMIO Device-nGnRnE. EL0 n'a aucun accès. Les bits suivent le format architectural ARM64 ; [référence des descripteurs](https://raw.githubusercontent.com/torvalds/linux/v6.12/arch/arm64/include/asm/pgtable-hwdef.h).

Le test CPU utilise 13 pages de tables, soit 52 Kio, dans une arène réservée de 128 Kio. Il lit/écrit les extrémités exactes du framebuffer simulé, vérifie les traductions privilégiées et l'interdiction EL0, puis provoque trois exceptions : écriture du code, lecture d'une garde et exécution de données. Les six exceptions attendues passent sur les deux démarrages EL1/EL2. Ce résultat valide les descripteurs et le contrat d'activation en émulation, pas les réservations, caches ou contrôleurs du firmware MediaTek.

L'entrée firmware `0x40080000` et la petite fenêtre du diagnostic ne sont pas le placement du noyau complet. Le noyau actuel attend une fenêtre de pages privilégiées d'au plus 32 Mio, des mappings de 2 Mio et une région EL0 à `0x50000000`. L'intégration devra fournir un linker de tablette, préserver les gardes et vérifier ensemble image, DTB, heap, EL0, framebuffer et DMA. Ces contraintes restent explicites dans ce port ; aucun adressage QEMU n'est réutilisé comme adresse physique de la tablette.

## Ordre d'intégration

1. **Entrée observable** : capturer une trace native fraîche, l'état CPU et le DTB ; localiser précisément le blocage. Les codes USB `OKAY` et les essais QEMU ne suffisent pas.
2. **Mémoire et console** : résoudre les allocations, établir les réservations du noyau, confirmer UART/pins/horloge. Le protocole UART fourni préserve la configuration du firmware ; il ne l'initialise pas.
3. **Interruptions et affichage** : vérifier GICv3, timer et acquittements, puis le scanout hérité. La géométrie testée ne remplace ni le pilote DSI, ni la synchronisation, ni la gestion des overlays.
4. **Tactile et alimentation** : identifier précisément le GSL, son firmware et ses séquences I²C/reset/IRQ ; intégrer bouton, batterie, charge, watchdog et veille. Aucun firmware d'un autre appareil ne sert de substitution.
5. **Stockage et confidentialité** : développer MSDC/eMMC et une source d'entropie établie ; délimiter un volume OGEN. La propriété du volume reste fausse avant cette délimitation. Les partitions de calibration et du firmware ne sont jamais un coffre par défaut. Le chiffrement gen-cypher reste dans la couche commune, sans variante MediaTek.
6. **Composition du BSP** : créer `bsp.rs` et le linker complet, implémenter les contrats `gen_hal::Platform`, puis rejouer les essais d'isolation, de configuration initiale et d'UI. Les applications reçoivent les événements et capacités neutres du système, jamais des registres ou particularités de cette tablette.
7. **Installation complète** : produire et vérifier l'image propre à la carte, éprouver interruption et restauration, puis déclarer la plateforme supportée. L'état d'un fichier de suivi ne réalise aucune de ces validations automatiquement.

Chaque capacité manquante reste indisponible : pas de pilotes virtio substitués, pas de faux stockage, pas d'entropie issue du timer, pas de droits accordés parce qu'un capteur figure dans le DTB.

## Diagnostic du passage du DTB en RAM

L'[analyse statique du LK privé exact](evidence/2026-11-06-lk-handoff.json) montre que son gestionnaire Fastboot copie le noyau compressé à `0x56900000` et le composant ramdisk à l'adresse indiquée dans l'en-tête. Il transmet ensuite `tags_addr` à la routine qui lit le magic FDT à cette adresse. Aucune préparation du buffer FDT n'a été identifiée dans ce gestionnaire. D'autres éléments, notamment les métadonnées de noyau mises en cache par LK, restent à vérifier à l'exécution : **c'est une hypothèse de blocage, pas une preuve de sa cause**.

`prepare-ram-handoff` fournit le DTB exact de la carte dans un buffer de 512 Kio à `0x54000000`, emplacement réservé par les journaux du chargeur. Le champ ramdisk sert seulement au transport de ce buffer : il ne contient ni noyau installé ni programme Android. Le payload exécutable reste le diagnostic Rust. Les deux copies du DTB, les adresses fixes, le gzip borné, les zéros, l'identifiant v1 et l'intégralité de l'en-tête sont revérifiés par reconstruction canonique. Le contrat exige la version et le SHA-256 du LK inspecté. Cet emballage est volontairement refusé par les commandes de diagnostic/recovery standard.

```sh
python3 devices/mt6763-tablet/port.py prepare-ram-handoff --mode visual \
  --snapshot "$TABLET_SNAPSHOT" --lk "$TABLET_LK" \
  --output target/device-probe/t40-ram-dtb.img
```

La commande USB séparée, à utiliser avec l'appareil observé, est :

```sh
python3 devices/mt6763-tablet/ram_trial.py \
  --image target/device-probe/t40-ram-dtb.img --serial "$TABLET_SERIAL"
```

Elle refuse une restauration encore en attente, vérifie l'identité, la batterie, les empreintes originales boot/recovery/LK et la version Fastboot. Elle transmet une copie privée immuable des octets validés, sans exposer `flash`, `erase` ou un redémarrage recovery. Après l'essai, elle attend le système habituel et relit les empreintes. Un acquittement USB et une trace RAM différente ne suffisent pas à marquer l'exécution Rust comme confirmée. En cas de retour non vérifié, le journal le conserve explicitement ; aucune mutation n'est réessayée automatiquement.

Le [premier essai de cet emballage](evidence/2026-11-06-ram-handoff.json) a été accepté en RAM le 6 novembre à 22:25 UTC. Le retour normal a été vérifié à 22:26:53 UTC, avec boot/recovery/LK inchangés et SELinux Enforcing. L'écran n'a pas été observé au moment utile et aucune trace Rust n'a été récupérée. Le résultat reste donc non confirmé, sans déduire une réussite ou une faute précise de l'absence de trace. Aucune partition n'a été écrite pendant cet essai.

### Résultats de l'exécution du chargeur hors ligne

L'[émulation du gestionnaire Fastboot exact](evidence/2026-11-06-lk-cached-header.json) reproduit une assertion avant décompression lorsque l'en-tête mis en cache n'a pas été initialisé. L'acquittement USB précède cet arrêt. Initialiser explicitement ces métadonnées dans le test permet d'atteindre la décompression. Les services de plateforme sont simulés : cela établit la précondition du code, pas l'état de toute la carte physique. Le transport du DTB seul ne résout pas cette précondition ; répéter cet essai en RAM sans changement pertinent n'est donc pas une stratégie de portage.

Un second défaut est reproduit dans la voie de lecture des partitions : pour rechercher le DTB ARM64, LK lit toujours 512 Kio à partir de `(kernel_size + 2 * page_size - 512 Kio - 1) & -page_size`, en arithmétique 32 bits. Avec l'ancien diagnostic de 109 297 octets, l'offset devient 4 294 555 648, hors de la partition de 32 Mio. Le [test avant/après](evidence/2026-11-06-lk-dtb-window.json) exécute le calcul et la recherche avec les instructions originales. L'emballage corrigé donne un noyau de 524 289 octets, un offset de 4 096 et retrouve les 101 457 octets exacts du DTB, alignés sur 8 octets.

Le paramètre `minimum_kernel_bytes` appartient au `probe.json` de la carte. L'emballeur commun place exclusivement des zéros entre la fin du gzip natif et le DTB, puis recalcule tailles, emplacement de l'overlay et identifiant v1. Les plateformes sans ce paramètre conservent leur emballage minimal. Le vérificateur décompresse avec une borne, contrôle le DTB exact et reconstruit les octets canoniques ; un remplissage supplémentaire ou altéré est rejeté. Le noyau et son adressage ne changent pas. Le test exécute aussi le vrai décompresseur gzip/inflate de LK : il retourne le diagnostic Rust exact, malgré le remplissage qui suit le flux.

```sh
python3 devices/mt6763-tablet/lk_dtb_check.py --lk "$TABLET_LK" \
  --before "$SMALL_DIAGNOSTIC" --after "$PADDED_DIAGNOSTIC" \
  --output artifacts/devices/mt6763-tablet/lk-dtb-comparison.json
```

Ces outils hôte nécessitent Unicorn 2.1.4 et le dump privé exact, conservé hors versionnement. Aucun code LK n'est incorporé à l'OS et aucune modification de firmware n'est produite. Un résultat incomplet, un DTB incorrect ou une décompression différente fait échouer la comparaison.

### Observation conservée et restauration

`retained_trial.py` ajoute au diagnostic visuel ou silencieux une lecture du mot de progression conservé dans la SRAM du firmware. Le code Rust vérifie l'en-tête et les bornes de la zone de 2 Kio à `0x11d000` avant d'écrire uniquement le mot appartenant au noyau. Il ne modifie ni les enregistrements du preloader/LK, ni les contrôles de reset. Le marqueur encode étape et niveau d'exception. Un marqueur déjà présent avant l'essai ne peut pas confirmer une nouvelle exécution.

Le retour doit atteindre le système habituel avant la collecte : un passage intermédiaire en mode charge peut consommer la trace. Le mode silencieux attend 12 secondes avant PSCI, laissant le temps de débrancher l'USB ; le mode visuel garde ses 45 secondes. Ces délais ne garantissent pas que le firmware maintienne la RAM. L'absence de marqueur reste un résultat non concluant. La restauration de recovery a toujours priorité sur la collecte, et son empreinte complète doit être relue avant de lever `restore_pending`.

Le signal de retrait USB est émis dès l'acquittement de la commande de redémarrage, avant la synchronisation du journal postérieure à cette commande. Un ralentissement du disque hôte ne doit pas masquer toute la fenêtre d'observation. L'intention d'écriture et l'indicateur de restauration restent, eux, synchronisés avant toute écriture USB. Les tests couvrent une synchronisation postérieure lente ou en échec et un redémarrage refusé.

Le [second essai matériel](evidence/2026-11-06-native-cpu-state.json) conserve des jalons frais et cohérents : SCTLR EL2 `0x30c50830`, SCTLR EL1 `0x30d00800`, timer lu à 13 MHz et DTB à `0x54000000` de 151 962 octets. MMU et cache de données sont désactivés dans ces deux relevés. L'état d'entrée du kit est ainsi vérifié sur carte. Les protections MMU, l'initialisation GIC, le tactile et les autres pilotes de production ne sont pas promus par cette preuve.

Le rendu complet non caché des trois surfaces a pris 53 316 893 ticks, soit environ 4,1 secondes. Cette mesure appartient au diagnostic avec écritures volatiles pixel par pixel ; elle ne mesure pas le compositeur OGEN. Aucune ligne de fin chronométrée n'a été récupérée. Le redémarrage observé ne prouve donc pas encore la fin du délai de 45 secondes ni l'usage effectif de PSCI ; le watchdog et la chaîne de présentation restent à maîtriser avant un essai de noyau durable.

## Validation sans régression

La [chaîne commune de découverte](../../docs/device-pipeline.md) a été éprouvée sans redémarrer la tablette : trois transactions ADB sélectionnées, DTB complet, formats boot/recovery et empreintes du firmware. Elle repère les cinq réservations non résolues et la mémoire annoncée incohérente, puis rejette l'ancien petit diagnostic hors ligne. [Bilan de cette préparation](evidence/2026-11-07-discovery-pipeline.json). Les profils inconnus générés restent en recherche et ne disposent d'aucun installateur.

Le contrôle `package-memory` regroupe identité CPU à l'entrée, état EL/SCTLR, timer, inventaire réservé et dix sondes AT dans un seul programme. Son descripteur de session de 128 bits est vérifié contre les octets natifs ; la collecte refuse sa réutilisation. Il n'écrit ni sur l'écran, ni dans le stockage ou les contrôleurs d'alimentation. Il active des tables identitaires à pages de 4 Kio uniquement pour la fenêtre du diagnostic et des ressources déjà observées, sans résoudre arbitrairement les réservations générales. La SRAM de secours n'est plus consultée une fois la console RAM validée, ce qui évite de mapper les zones firmware voisines.

Le binaire préparé a passé son modèle QEMU en EL1 et en EL2 : 13 pages de tables, code non inscriptible, garde et voisins du framebuffer absents, accès EL0 refusés et DTB non inscriptible. Ce modèle utilise les données DTB comme entrées ; il ne simule pas les contrôleurs MediaTek et ne valide pas le reset PSCI.

Le [contrôle natif du 7 novembre](evidence/2026-11-07-native-memory.json) a réussi les dix sondes AT sur la tablette, avec une session fraîche, `SCTLR_EL1=0x30d81805`, 13 pages de tables et `MIDR_EL1=0x410fd034` (Cortex-A53). Le recovery a été restauré puis boot et recovery relus intégralement. Le jalon distinct `paging-checkpoint` est vérifié sur matériel. Le jalon `paging` du noyau complet conserve son état `host-tested` : allocations générales, protections réelles des applications et intégration HAL restent à établir.

### Réservation du noyau et prochain diagnostic regroupé

Le [contrat du LK exact](evidence/2026-11-07-lk-kernel-window.json) réserve `0x40080000..0x4c880000` pour le noyau (200 Mio), `0x54000000..0x54080000` pour le DTB et `0x55000000..0x56000000` pour le ramdisk. `lk_memory_check.py` exécute la routine originale de demande de réservation et ses assertions ; seul l'allocateur est simulé. Un refus simulé de la réservation du noyau déclenche bien son assertion. Les journaux capturés corroborent ces trois allocations. Cela fournit un placement à examiner pour le noyau et son heap, sans transformer les cinq demandes dynamiques FDT en mémoire libre.

```sh
python3 devices/mt6763-tablet/lk_memory_check.py --lk "$TABLET_LK" \
  --boot-image "$TABLET_SNAPSHOT/boot.img" --lk-log "$TABLET_LK_LOG" \
  --output artifacts/devices/mt6763-tablet/lk-memory-contract.json
python3 devices/mt6763-tablet/port.py package-memory --hardware-survey \
  --snapshot "$TABLET_SNAPSHOT" --output target/device-probe-trace/t40-hardware.img
```

L'option explicite `--hardware-survey` ajoute un relevé GICv3 en lecture seule et 15 secondes de progression sous le watchdog hérité, puis son service pendant le délai PSCI de 12 secondes. Le watchdog reste activé s'il l'était ; aucun registre mode, longueur, reset, PMIC ou horloge n'est modifié. Les seules écritures du protocole sont `0x1971` à `0x10007008`, instruction confirmée dans le LK exact. Le pilote arrête définitivement de nourrir le watchdog si sa configuration change ou si le transport échoue. Le protocole est également recoupé avec la [documentation du pilote MediaTek](https://raw.githubusercontent.com/torvalds/linux/v6.12/drivers/watchdog/mtk_wdt.c). Aucun code Linux n'est lié au diagnostic.

Les fenêtres MMIO sont vérifiées contre le DTB courant puis mappées en Device avant tout accès. Le relevé GIC capture CTLR, TYPER, IIDR, PIDR2 et le premier redistributor sans configurer IRQ ou ICC ; les offsets sont recoupés avec les [définitions GICv3](https://raw.githubusercontent.com/torvalds/linux/v6.12/include/linux/irqchip/arm-gic-v3.h). Les tests QEMU du binaire étendu s'arrêtent au succès mémoire (16 pages de tables) et ne prétendent pas émuler ces contrôleurs. Les traces du vrai essai sont nécessaires pour valider watchdog et GIC.

Les tests dédiés couvrent identité et adresses erronées, EL/MMU/cache incompatibles, débordements, DTB tronqués, réservations nouvelles/dynamiques/dupliquées, conflits de mapping, limites de scanout et UART bloquée ou en mode DLAB. Ils vérifient aussi que le kit reste hors du workspace de l'OS.

Les tests fonctionnels existants ont été rejoués avec les noyaux QEMU GICv2 et GICv3 : démarrage, framebuffer, clavier, timer/UART, permissions, applications EL0, échange de données et arrêt d'urgence. Ils couvrent la compatibilité du projet commun, pas le fonctionnement des contrôleurs MediaTek.

## Jalons natifs vérifiés le 7 novembre

Le [watchdog hérité](evidence/2026-11-07-watchdog-gic.json) a été servi pendant 15 secondes puis pendant le délai de reset, sans modifier sa configuration. Le [timer réel](evidence/2026-11-07-native-timer.json) a délivré 100 interruptions PPI30 en environ une seconde à 13 MHz, sans interruption inattendue ; le pilote préserve les groupes sécurisés et le distributeur. Le même vecteur et gestionnaire architectural ont passé le test EL1/EL2 sous QEMU (`port.py verify-irq`).

L'[ABI RNG du firmware exact](evidence/2026-11-07-rng-call-contract.json) est `SMC x0=0xc2000238, x1=0x74726e67`, résultat dans les quatre mots bas de x0..x3. Le [diagnostic matériel](evidence/2026-11-07-native-rng.json) a reçu 32 blocs distincts de 128 bits et passé ses contrôles de disponibilité. Aucun échantillon ni clé n'est exporté. Ces tests finis ne prouvent pas la qualité ou l'imprévisibilité de la source.

## Prévisualisation expérimentale du noyau commun

`device.json` reste en recherche avec déploiement désactivé. Une compilation distincte exige simultanément `GEN_OS_BSP_STAGE=development`, `development.json` et les fonctionnalités `platform-mt6763,development-preview`. Aucun chemin de production ne sélectionne implicitement cette composition.

Le noyau est lié à `0x40200000..0x42200000`, avec un heap privé jusqu'à `0x45200000`, à l'intérieur de la réservation LK de 200 Mio établie précédemment. Le trampoline conserve x0 et le DTB firmware. Le linker commun conserve sections RX/R/NX, gardes et piles. Le mapper commun garde les blocs de 2 Mio pour les zones alignées et utilise des pages de 4 Kio aux bords exacts des réservations MMIO/DMA. Le framebuffer ne déborde jamais dans les zones firmware voisines.

La première composition réutilisait le noyau, les services et l'UI existants, avec timer CPU0, console, watchdog, scanout hérité et source RNG conditionnée par SHA3-256. Le tactile y était indisponible ; sa calibration et son intégration HAL sont désormais validées dans l'aperçu. Le réseau et le stockage restent indisponibles. Aucun volume chiffré n'est créé sur le flash de la tablette. L'aperçu est borné à 45 secondes et revient au système installé ; cela reste un essai et non une installation.

```sh
python3 devices/mt6763-tablet/port.py package-core-preview \
  --snapshot "$TABLET_SNAPSHOT" --output target/device-probe-trace/t40-core.img
python3 devices/mt6763-tablet/port.py verify-core-handoff \
  --image target/device-probe-trace/t40-core.img --dtb "$TABLET_SNAPSHOT/runtime.dtb"
```

Le modèle exécute l'image ARM64 exacte en EL1 puis EL2, jusqu'à l'acceptation des contrats d'entrée et de mémoire réservée. Il n'émule pas les contrôleurs MediaTek et ne valide pas la MMU ou une UI complète par ce résultat. Le rapport est lié au SHA-256 de l'image et du DTB ; `retained_trial.py --core-preview` l'exige avant l'USB. La restauration du recovery et la relecture intégrale boot/recovery restent obligatoires.

Le [premier essai du noyau complet](evidence/2026-11-07-core-preview-first-trial.json) a montré le logo habituel puis un écran noir, sans UI ni nonce de session récupéré. Recovery et boot ont été restaurés/vérifiés. Hors matériel, le même exécutable s'arrête lors du contrôle du framebuffer : les cinq réservations dynamiques inconnues empêchaient aussi une correspondance exacte avec une réservation déjà attribuée. `check_retained_mapping` autorise désormais uniquement une réservation existante, exactement alignée sur 4 Kio et sans conflit statique ; aucune extension, sous-zone ou allocation générale n'est accordée. Les vérifications générales restent bloquées par les réservations dynamiques inconnues. Ce correctif franchit le blocage reproduit en EL1/EL2 ; son efficacité sur la tablette demande encore l'essai suivant.

Les diagnostics du noyau sont bornés et numériques : étapes d'entrée, compteur de présentations/IRQ, syndrome/PC/adresse des exceptions. Ils portent un nonce d'image et ne contiennent ni texte applicatif, ni pixels, ni secrets. Les traces de faute ne s'activent qu'après validation de la zone pstore héritée. L'absence de trace n'est jamais une preuve de succès.

L'[essai corrigé suivant](evidence/2026-11-07-native-core-preview.json) confirme le noyau commun sur le matériel : UI OGEN observée, session fraîche, MMU et caches actifs, première image, source RNG disponible, boucle principale, 1 440 IRQ et 45 secondes achevées sans faute enregistrée. Le recovery d'essai a ensuite été remplacé par l'original et les deux partitions boot/recovery relues intégralement conformes. Le tactile ne fonctionnait pas, conformément à l'absence de pilote natif ; le prochain travail concerne le GSL réel sur I²C0 à l'adresse 0x40. Ce jalon ne transforme pas les réservations inconnues en RAM libre et ne débloque pas le déploiement de production.

## Préparation du tactile natif

Le [retour natif RTC vers Fastboot](evidence/2026-11-08-native-fastboot-return.json) est validé sur la tablette : OGEN pendant 45 secondes, marqueur RTC sans erreur, retour automatique observé par l'utilisateur et le même chargeur USB, puis originaux restaurés et relus. La session native fraîche reste lisible après ce dernier démarrage. `port/src/pwrap/boot_mode.rs` et `boot_mode_check.py` recoupent le registre `0xA34`, bit 13, et le déclencheur `0xA42` avec les instructions d'origine. Le pilote conserve les autres bits et verrouille tout échec.

Le prochain parcours `normal-boot` utilise un conteneur sans overlay recovery et un journal distinct. Il réserve son écrivain à la seule partition `boot`, vérifie la sauvegarde originale, préarme le retour RTC après la MMU et garde la limite de 45 secondes. Le writer recovery refuse cet artefact. La restauration exige les empreintes intégrales de boot et recovery ; userdata est exclu. La route de production reste indisponible pendant cette qualification.

Le [volume chiffré natif](evidence/2026-11-08-native-encrypted-volume.json) est maintenant qualifié sur matériel. `port/src/msdc/pio/block.rs` fournit le bail d'étendue, les adresses relatives, la validation préalable des transferts, les erreurs verrouillées et les barrières CMD13 sur carte sans cache. Sur le volume fichier de 1 Mio protégé par deux gardes, 513 lectures, 259 écritures et cinq barrières ont permis deux générations gen-storage/gen-cypher v7, authentifiées après remontage puis reset. Le cycle natif a pris 1,53 seconde avec le KDF de 32 Mio inchangé. Le fichier a été retiré et les originaux boot/recovery relus conformes. Il reste à transférer explicitement la propriété d'un volume système permanent et à valider le démarrage autonome ; la composition normale conserve donc `Block=Unavailable`.

**État matériel le plus récent :** la [calibration native](evidence/2026-11-07-native-touch-calibration.json) et le [réemploi du profil sans mire](evidence/2026-11-07-native-touch-reuse-msdc.json) sont confirmés sur la tablette, avec une UI réactive et restauration/relecture des originaux. Le contrôleur eMMC est accessible et au repos ; son pilote de blocs reste à développer. Les étapes suivantes retracent la progression des versions du diagnostic.

`touch_check.py` vérifie le noyau original exact, décode et recoupe ses 48 472 symboles compressés, puis contrôle les instructions qui choisissent le microcode GSL. Il identifie 4 851 enregistrements de 8 octets (147 sélections de page), leur empreinte et la présence d'un traitement logiciel des contacts. Le même contrôle recoupe le DTB, la variante I²C v1 et la porte d'horloge `infra_i2c0`. Le code d'origine n'est ni exécuté par cette inspection, ni lié au noyau OGEN. Le microcode n'est pas exporté par cette commande.

```sh
python3 devices/mt6763-tablet/port.py inspect-touch \
  --kernel "$TABLET_PRIVATE_KERNEL_IMAGE" --dtb "$TABLET_SNAPSHOT/runtime.dtb"
```

`port/src/touch.rs` implémente en Rust les lectures de statut et de contacts observées : en-tête puis paires de 8 octets, bornes de dix contacts, contrôle de changement d'en-tête, effacement des données temporaires. Les identifiants et coordonnées restent bruts ; ils ne sont pas considérés comme des identifiants stables ou des pixels calibrés. Le [protocole Silead de référence](https://raw.githubusercontent.com/torvalds/linux/v6.12/drivers/input/touchscreen/silead.c) est une documentation complémentaire ; les champs propres à cette carte sont recoupés avec son binaire original.

`port/src/i2c.rs` prépare un transport FIFO limité à huit octets et à l'adresse 7 bits `0x40`, avec délai de 20 ms, borne de boucle et échec verrouillé après NACK, FIFO incomplète ou timeout. Il n'active ni DMA ni interruption périphérique. Les tests couvrent notamment une erreur au milieu d'une lecture et un compteur qui déborde. Les offsets/bits sont recoupés avec le binaire original et la [documentation source du contrôleur MediaTek](https://raw.githubusercontent.com/torvalds/linux/v6.12/drivers/i2c/busses/i2c-mt65xx.c), dont seule la variante v1 correspond au contrat observé.

Le [premier relevé matériel I²C](evidence/2026-11-07-native-touch-i2c.json) confirme l'accès aux registres et la continuité de l'UI pendant 45 secondes, mais la transaction vers la puce échoue (classe ACK/HS-NACK/arbitrage). La broche GPIO10 déclarée comme reset est alors un output bas. Le recovery et boot ont été restaurés/vérifiés. Ce résultat ne prouve pas encore un transport tactile opérationnel.

La composition expérimentale `input_survey` prépare ensuite la libération du reset et le chargement conditionnel du microcode exact en RAM du contrôleur. Ses tables GPIO sont vérifiées dans l'image d'origine : mode `0x310`, bits 8..10, output `0x100` bit 10, aliases SET/CLEAR `0x104/0x108`. Une broche dont le mux ou la direction ne correspond pas est refusée ; les premières versions ne modifiaient aucun PMIC et les versions suivantes prennent un bail temporaire sur le seul bit d’activation du VLDO28, avec identité, tension et restauration vérifiées. Aucun flash périphérique n’est modifié. Le microcode reste un artefact privé dérivé de la sauvegarde ; les octets exacts doivent apparaître une seule fois dans l'image native vérifiée.

La bibliothèque Rust valide tous les enregistrements avant écriture et interrompt le chargement au premier échec. Les opérations sont bornées, entretenues sous watchdog et arrêtées avant la fin de l'aperçu. Le reset et la porte d'horloge reviennent à leur état initial à la fermeture. Le relevé privé conserve le statut, le nombre maximal de contacts et des bornes agrégées min/max pour préparer la calibration ; aucune séquence de positions n’est enregistrée. Ce relevé n'est pas encore une implémentation tactile utilisable : initialisation matérielle et conversion des contacts demandent une validation réelle. Le profil de production et le contrat d'absence d'entrée restent inchangés.


## Calibration et accès au stockage : état actuel

La [mire native de cinq points](evidence/2026-11-07-native-touch-calibration.json) est validée sur la tablette. La HAL a consommé 12 appuis complets et 16 mouvements, sans annulation ; l’utilisateur confirme que les boutons OGEN répondent. Le profil de 32 octets est produit après une vérification indépendante et une restauration complète. Les images suivantes peuvent le réutiliser en contrôlant DTB, microcode, géométrie et sélecteur d’unité ; le code natif revérifie les cinq ancres avant activation. L’image ne présente alors aucun assistant de calibration.

Le relevé natif eMMC confirme `CFG=02200199`, IRQ masquées, FIFO vide et DMA inactif. `port/src/msdc.rs` conserve son interface passive de onze registres. Le module distinct `msdc/pio.rs` prépare une seule lecture CMD8/EXT_CSD de 512 octets : mode PIO hérité obligatoire, budget de 200 ms et nombre d’itérations borné, contrôle CRC/timeout, restitution du compteur de blocs après succès et arrêt sans relance au premier échec. Aucun reset, horloge ou DMA n’est reprogrammé ; aucune commande d’écriture flash n’est exposée. Les octets temporaires sont effacés, seule la géométrie est exportée.

`msdc_check.py` vérifie le tableau passif et les portes d’horloge ; `msdc_command_check.py` exécute les fragments exacts de commande, acquittement et FIFO du pilote original dans un modèle CPU. Le diagnostic actif demande `--storage-info` à la construction ; sa validation physique est décrite ci-dessous. Device Lab l’expose comme mesure matérielle séparée des calibrations. `Block` reste `Unavailable` et `OWNS_SYSTEM_VOLUME=false`.

Le [premier transfert natif](evidence/2026-11-07-native-emmc-transport.json) a reçu 512 octets, avec R1 `0900`, IRQ `1100`, configuration restituée et 45 secondes d’OGEN sans faute. La validation du contenu a rejeté la géométrie avant de l’exporter. Le relevé debugfs du système installé a isolé une contrainte trop stricte : EXT_CSD[183] renvoie zéro, tandis que l’état du contrôleur confirme huit bits. Le décodeur traite désormais ce champ comme une valeur de registre, sans en déduire la largeur physique.

La version suivante conserve toute la configuration EXT_CSD dans 32 fragments, seulement après transfert et restitution réussis. Les 128 jalons restent bornés dans la console réservée ; l’hôte vérifie présence, fraîcheur et cohérence avant d’écrire la copie privée de 512 octets. Les champs non collectés restent inconnus. La [validation sur la tablette](evidence/2026-11-07-native-emmc-configuration.json) est réussie : capacité exposée de 31 268 536 320 octets, révision 8, zone utilisateur sélectionnée, cache désactivé et timing 1 au handoff. Les champs stables concordent avec la référence du système installé. OGEN a terminé ses 45 secondes sans faute et les originaux ont été restaurés puis relus.

`Reader::read_sector` prépare les lectures CMD17 avec une initialisation détenue par le lecteur, refus des autres partitions matérielles et des secteurs de 4 Kio, bornes vérifiées avant tout I/O, effacement du résultat sur échec et arrêt sans nouvelle transaction après erreur. Ses tests hôte et ARM passent. Le diagnostic explicite `storage-layout` raccorde cette API au runtime avec une capacité de lecture activée seulement après la configuration eMMC validée. La liste de commandes autorise CMD8/CMD17 et leurs seuls registres nécessaires ; elle n’expose aucune écriture flash. Le pilote de blocs OS et la propriété du volume restent indisponibles.

Le parcours effectue 67 lectures pour contrôler le MBR, les en-têtes primaire/secondaire et les deux tableaux GPT complets. Le protocole générique est dans `devices/lab-agent/src/storage.rs` ; le BSP T40 fournit les lectures et un budget de quatre secondes. Les 35 partitions observées ont des GUID distincts et des intervalles disjoints. Les deux GUID disques sont nuls : une politique explicitement choisie par le BSP permet leur observation en diagnostic, alors que le protocole commun les refuse par défaut. Un rejeu du même code Rust sur les données capturées accepte les deux tableaux avec CRC `ce949110`.

La [validation physique du parcours](evidence/2026-11-07-native-gpt-layout.json) est réussie : les 67 lectures natives et les 67 restitutions de configuration sont complètes, les deux CRC et le nombre de partitions concordent avec la référence indépendante du même exemplaire. L'UI OGEN a terminé ses 45 secondes sans faute ; recovery et boot ont ensuite été relus conformes aux originaux. Les jalons de lecture bornée et de plan des partitions sont validés séparément du pilote de volume en écriture.

L'inventaire suivant relève aussi les montages et fichiers `fstab`, sans modification ni redémarrage. Sur cet exemplaire, `/cache` est monté en écriture et déclaré `formattable` ; `/data` passe par `dm-0` et sa configuration autorise formatage, redimensionnement et chiffrement. Aucune de ces observations ne donne la propriété d'un volume à OGEN. La suite exige un espace explicitement délimité, un pilote d'écriture avec acquittement durable et des tests de coupure avant le raccordement du coffre commun.

Le fournisseur `storage_fixture.py` prépare désormais un fichier temporaire de 16 Kio, synchronisé et immuable dans un répertoire root privé. Création, FIEMAP, préimages fichier/secteurs et suppression ont été vérifiées sur l'ancien système sans redémarrage. Les 32 secteurs de données sont distincts des huit secteurs d'attributs étendus comptés dans `st_blocks` sur cet ext4. Aucun secteur de métadonnées ext4 n'est confié au diagnostic.

Le module distinct `msdc/pio/write.rs` reste limité à deux secteurs adjacents et trois écritures. Son état de carte doit provenir du lecteur initialisé et confirmer le cache désactivé. CMD24, CMD13, leur encodage 512 octets et le FIFO TX de 128 octets sont recoupés par 19 exécutions de fragments exacts de l'original. Les erreurs de transfert, d'acquittement tardif et les limites de temps/polls sont testées sur hôte. L'image `storage-write` revérifie GPT, identité de partition et préimages avant d'activer une liste de registres plus précise, puis révoque cette permission. La [validation physique](evidence/2026-11-08-native-file-write.json) confirme les trois écritures, six lectures, trois fins de programmation et trois restitutions du contrôleur. Le marqueur a été relu après reset, les 16 Kio et leurs gardes sont conformes et l'inode a été supprimé. Recovery et boot sont relus conformes après reprise du redémarrage USB, sans répéter le flash ou l'essai. `Block` reste indisponible ; aucun volume système ni test de coupure d'alimentation n'est revendiqué.
