# Architecture de Gen OS 0.1

## Un périmètre explicite

Les extensions d'écosystème conservent quatre propriétaires distincts : contrats
typés purs dans `gen-system`/`gen-app-contract`, décisions et persistance dans
le Runtime, transport et matériel dans les adaptateurs de services/BSP, et
projections sans I/O dans l'UI. Les objets Rust possèdent leur état et leurs
capacités ; les traits sélectionnent les implémentations sans imposer une
hiérarchie d'héritage ou exposer le noyau à une application.

## Création native et assistance optionnelle

Le [Studio natif](native-studio.md) partage un document Rust validé entre
l'éditeur, le compilateur de programmes et l'interpréteur. Les concepts de pages,
nœuds, fournisseurs, mémoires, requêtes et contrôleurs restent des données ; ils
ne donnent pas accès à un compilateur de code arbitraire. L'éditeur émet des
effets typés, le propriétaire Background conserve les documents et l'historique,
et le Runtime possède le coffre, les clés d'auteur et les transactions. Le même
programme possède une présentation mobile et PC, sans moteur Web embarqué.

Les [scènes segmentées](segmented-scenes.md) conservent les anciens messages
applicatifs et ajoutent une publication atomique bornée pour les programmes
ABI6. Une vue ne choisit pas son identité, son époque ou son autorité réseau.
Les [connecteurs](project-connectors.md) et les [données persistantes](project-data.md)
gardent leurs propriétaires propres ; un reçu d'admission ne vaut jamais reçu
d'exécution. La construction signe l'artefact exact et sa revue locale ne vaut
pas autorisation de publication sur le Store.

L'[orchestrateur local](assistant-orchestration.md) utilise un seul propriétaire
d'inférence pour plusieurs rôles logiques. Le modèle propose des outils ; les
ports Runtime vérifient leurs portées et les mutations restent soumises à une
revue native. Ses événements d'intention ne sont pas des reçus de transaction.
La [capsule native](assistant-native.md) possède une admission matérielle séparée,
des poids vérifiés et des mémoires privées. En l'absence d'un modèle et d'un
adaptateur effectivement qualifiés, la recherche demeure disponible et
l'assistant reste indisponible. La présence de son code ne rend pas un modèle
ou un microphone opérationnel sur toutes les cibles.

La cible ARM s'exécute sur QEMU `virt-8.2`, Cortex-A53, un seul cœur, GICv2 ou GICv3, 256 MiB. Les extensions de virtualisation et de sécurité ARM sont désactivées pour cette cible. La référence PC ajoute `qemu-x86-64-uefi`, q35/OVMF, un cœur, 512 MiB et GOP CPU ; elle possède son chargeur Rust UEFI, ses tables x86-64 et ses pilotes PCI. Les adresses, périphériques et réservations mémoire sont déclarés dans chaque `devices/<bsp>/bsp.rs`, avec manifeste et liaison voisins. Les [contrats matériels](platforms.md) séparent l'ISA, les pilotes paramétrables et la composition propre à un appareil. La [bibliothèque BSP et son outillage](../devices/README.md) lient chaque image à une cible et une variante avant compilation et déploiement.

La logique système est du Rust `no_std`. Le noyau ARM possède un tas EL1 de 48 Mio pour la cryptographie, les paquets et le réseau, et un magasin transactionnel de blocs. Le BSP PC réserve séparément son tas de services, son compositeur de 32 Mio et son arène UI privée de 8 Mio ; ces réservations exclusives sont détaillées dans [le portage PC](pc-bringup.md). Il ne possède pas de système de fichiers POSIX ni d’ordonnanceur général. Un ordonnanceur préemptif mono-cœur gère quatre contextes fixes : UI, Background (service historique), Resident et Interactive, ainsi qu'un contexte de repos séparé et gardé. Les deux propriétaires optionnels restent inactifs tant qu'un propriétaire n'est pas installé puis réveillé ; leur présence ne signifie pas que les radios disposent déjà d'un pilote résident. Les tâches EL0 restent invoquées séquentiellement par Background, avec une échéance. Les bibliothèques abi/policy/desktop/shell/ui interdisent `unsafe`. Les blocs `unsafe` couvrent les accès matériels, les tables de pages, les transitions CPU et les copies depuis/vers une mémoire utilisateur validée.

```mermaid
flowchart TD
    Entry[Entrée ARM64 et MMU] --> Scheduler[Ordonnanceur UI / services]
    Timer[Timer et IRQ entrée/GPU] --> Scheduler
    Scheduler --> UI[UI : snapshot de lecture et gestes]
    Scheduler --> Service[Background : registre, coffre, paquets, services]
    Scheduler -. installation explicite .-> Resident[Resident : transport borné]
    Scheduler -. installation explicite .-> Interactive[Interactive : travaux bornés]
    UI -->|intentions bornées / priorité aux révocations| Service
    Service -->|snapshots et événements versionnés| UI
    Service --> EL0[Applications EL0 et syscalls vérifiés]
    EL0 --> Service
    Service --> Policy[Permissions / Gen-Cypher / stockage]
    UI --> Graphics[Commandes gen-graphics]
    Graphics --> GPU[VirtIO-GPU MMIO / VirGL]
    UI --> CPU[Repli RAMFB logiciel]
```

## Démarrage et mémoire

Le chargeur générique de QEMU charge directement l'ELF et place le PC sur `_start`. Aucun bootloader Android, UEFI ou BIOS n'est exécuté par notre noyau. Le démarrage autorise EL1 ; une entrée EL2 descend à EL1. EL3 n'est pas pris en charge et reste en attente.

L'entrée assembleur sélectionne la pile, initialise `.bss`, installe les vecteurs et appelle Rust. La MMU utilise 39 bits d'adresse virtuelle, des pages de 4 KiB pour le noyau et EL0, et des blocs de 2 MiB pour les fenêtres matérielles. Le plan de carte est validé avant activation : bornes, chevauchements, RAM/DMA, MMIO et collision avec la fenêtre virtuelle utilisateur. L'implémentation actuelle accepte des adresses physiques sous 4 Gio et une fenêtre noyau de 32 Mio au maximum.

| Plage / objet | Usage et permissions |
| --- | --- |
| `0x40000000..0x40100000` | Réservation DTB de QEMU ; non mappée par le noyau |
| À partir de `0x40200000` | Code RX, constantes R/NX, données RW/NX |
| Tables de pages | En mémoire du noyau ; modifiables uniquement par le code de confiance à EL1 |
| Deux piles de 1 MiB (UI/Background) | RW/NX, chacune précédée d'une page non mappée de 4 KiB |
| Piles Resident 256 Kio et Interactive 512 Kio | RW/NX, chacune gardée par 4 Kio non mappés ; surcoût fixe total de 776 Kio |
| `0x42200000..0x45200000` | Tas EL1 de 48 Mio, RW/NX, inaccessible à EL0 |
| À partir de `0x48000000`, taille calculée par profil | Framebuffer puis 64 Kio DMA, arrondis aux blocs de 2 Mio ; non exécutables, non cacheables |
| `0x4c000000..0x4d000000` | DMA GPU privé, non cacheable et NX |
| `0x50000000..0x50010000` | Image EL0 active, 64 Kio au maximum ; pages RX, R/NX ou RW/NX selon l'ELF |
| `0x50020000..0x50024000` | Pile EL0 de 16 Kio, RW/NX ; pages voisines absentes |
| GIC / PL011 / fw_cfg / virtio | Fenêtres Device-nGnRE, non exécutables |
| Autres adresses | Absentes des tables de pages |

`SCTLR_EL1.WXN` interdit également l'exécution des pages modifiables. Toutes les pages du noyau et des périphériques interdisent EL0. Les quatre résidents applicatifs ont des buffers physiques distincts ; seul celui de l'application active est mappé dans la fenêtre utilisateur. Chaque changement retire les anciennes entrées, effectue les barrières et invalide le TLB avant de publier les nouvelles pages. Le code chargé est synchronisé avec le cache d'instructions. Les services et pilotes partagent toujours EL1 et ne sont pas isolés entre eux.

La configuration d’écran partagée `gen_hal::display` sépare définition physique, disposition logique et budget de composition. `DmaLayout` place les descripteurs fw_cfg et les files virtio-input, bloc, RNG et réseau après les pixels, puis réserve les blocs nécessaires. Les adresses appartiennent à la plateforme. Dimensions, débordements et séparation sont validés avant l’activation des pilotes. Le tas cryptographique de 48 Mio ne change pas avec la définition. Voir les [valeurs et limites par profil](display.md).

En mode logiciel, l’adaptateur UI compose dans des buffers BSS cacheables dont la taille suit la hauteur logique, avec un maximum total de 15 204 736 octets. Ce budget conserve la réserve historique de surfaces privées réutilisée par les menus et la tuile de 160 × 160 unités ; ni miniatures Récents ni animation décorative de la recherche ne les sollicitent. Aucun de ces buffers ne réside sur la pile. L’image est ensuite copiée vers le framebuffer non cacheable avec conservation des proportions. `FrameDamage::Region` limite les copies des changements locaux applicatifs ou vectoriels ; `Surface::blit_region` conserve marges, stride et mêmes échantillons que la copie complète. Le pilote d’entrée valide les complétions DMA avant de produire des événements neutres ; `Viewport` est partagé entre affichage et transformation des coordonnées. L’adaptateur d’UI traduit les interactions en actions administrateur typées.

## Boucle et consommation

Le contexte UI possède les entrées, l'état des gestes et le compositeur. Background possède le registre mutable, le coffre, le bloc et les tâches EL0 ; les chemins réseau historiques y restent tant que leur transfert vers un propriétaire résident n'est pas raccordé. Les quatre piles distinctes et gardées permettent la préemption par le timer, y compris pendant une opération crypto ou un syscall. Un périphérique conserve un seul propriétaire : installer un autre contexte n'autorise pas le partage de ses références mutables. Les IRQ n'allouent pas et ne dessinent pas. Le tas masque les IRQ seulement pendant la mutation de ses métadonnées ; il n'est pas devenu un allocateur préemptible pour tous les contextes.

Lorsqu'ils sont actifs, Resident et Interactive disposent chacun de 1 ms par
période de 5 ms, Background de 1 ms par 10 ms ; UI reçoit la capacité restante.
Quand UI cède son temps, Background peut emprunter le temps disponible par
quanta bornés. Les propriétaires optionnels sans travail ni échéance ne sont
pas réveillés périodiquement. Budgets, propriété réseau, mémoire et limites de
latence sont détaillés dans [l'ordonnancement des connexions](connectivity-scheduling.md).

Les échanges déplacent des valeurs possédées : 16 commandes ordinaires, 8 prioritaires, 32 événements. Les snapshots du shell sont des projections de lecture, sans clés. Une saturation ordinaire renvoie une erreur ; une saturation de la file de révocation déclenche le verrouillage conservateur. Aucune référence mutable ne traverse les contextes. Les durées crypto ne sont pas artificiellement réduites pour tenir dans une frame.

Un accusé de commande console est publié après le snapshot correspondant, une seule fois. L'UI applique donc la nouvelle politique avant de traiter la sélection ou l'ouverture d'une session de développement ; elle ne déduit plus cette transition d'un état précédent. Une révocation survenue pendant la commande supprime son accusé périmé. Le mode avec coffre continue d'exiger l'authentification de confiance à l'écran.

Le passage vers le service a un chemin court lorsqu'il n'est ni prêt ni arrivé à son échéance : aucune sauvegarde complète des registres n'est alors effectuée. Le chemin de commutation revalide l'état, IRQ masquées, avant de reprendre le service ou EL0. Une échéance graphique ou de service inchangée ne reprogramme pas le timer. Le choix et l'écriture de la comparaison ARM sont protégés ensemble contre la préemption ; le réveil et l'attente conservent leur indicateur d'événement en attente.

Le timer combine échéances graphiques absolues, échéances des services et réveils au repos à 32 Hz. Le GPU vise jusqu'à 120 Hz en mouvement ; RAMFB garde 60 Hz comme cible. Le budget EL0 reste de 100 ms pendant l'exécution du contexte de service. L'horloge cumulative `gen_hal::execution::Clock` suspend ce décompte lorsque les autres contextes prennent la main et pendant le traitement des interruptions système : le rendu et les périphériques ne peuvent plus épuiser le budget d'une application suspendue. Le temps des lectures/écritures privées, déjà exclu du budget applicatif, utilise la même horloge pour éviter une double déduction. Les transitions et lectures sont sérialisées sur CPU0, IRQ masquées ; avant le démarrage de l'ordonnanceur, les sondes EL0 utilisent directement l'horloge matérielle. Une sonde supplémentaire fait ensuite tourner une boucle EL0 infinie dans le contexte de service et vérifie son interruption après 100 ms consommées, malgré les passages par l'UI. L'expiration et l'époque de révocation restent vérifiées avant chaque reprise à EL0. Les abandons sont diagnostiqués sur la console par cause (expiration/révocation), sans contenu applicatif. Console et entrées restent bornées par itération. Les boucles prennent en compte les réveils déjà délivrés avant `WFI`, y compris ceux du timer.
Les deux périphériques d'entrée réveillent aussi le cœur par leurs SPI, configurés via `InterruptController::enable_spi`. La base des IRQ virtio appartient à la plateforme QEMU, pas à l’UI. Le gestionnaire acquitte le transport et récolte au maximum 64 descripteurs dans une file de 256 événements typés, sans allocation, attente ni appel à l’UI. La file DMA est ainsi réapprovisionnée pendant le rendu logiciel. Un propriétaire partagé privé masque brièvement les IRQ de CPU0 pour exclure le polling et la préemption ; aucune référence ne quitte cette section. La présentation reste exclusivement dans la boucle principale, qui traite jusqu’à 256 événements avant le dessin suivant. Aucun mouvement n’est silencieusement coalescé : une saturation de la file logicielle annule le geste et exige un nouvel appui explicite. L'attente masque brièvement les IRQ autour de la vérification de cet indicateur et de `WFI`, pour ne pas consommer un réveil juste avant de s'endormir. Les 64 descripteurs, anneaux et événements tiennent dans chaque page DMA existante ; des assertions à la compilation vérifient leur absence de chevauchement. Les longueurs et identifiants des complétions restent validés avant lecture. Le timer conserve son rôle d'échéance ; aucun taux de rafraîchissement supplémentaire n'est imposé au repos.

Le [chemin GPU](display.md) compose en définition native et réutilise ses couches. Le contrat `gen_graphics::instance` encode des instances entières compactes et choisit la famille de rendu ; le pilote possède les identifiants de ressources et la traduction des formats. Le programme de sommets normalise les données ; les programmes de fragments distinguent textures/glyphes, couches retenues, fond opaque, géométrie et verre. Cette frontière permet un autre backend matériel sans ajouter de conversions flottantes au noyau ni exposer des shaders aux apps. Le [compositeur logiciel](ui.md), conservé comme repli, met en cache le fond et le flou à résolution réduite ; les images intermédiaires réutilisent ce travail. Les glyphes sont précalculés et les lignes pleines utilisent un chemin de dessin simplifié. `ui stats` mesure le temps réel du rendu et de sa copie. Une fréquence de minuterie de 60 Hz n'est pas une garantie de 60 images par seconde. L’accueil ne demande plus d’animation décorative au repos ; les réveils restants suivent les entrées, services et échéances actives. La consommation sur appareil physique n’est pas mesurée. Le futur port matériel devra intégrer événements tactiles, interruptions UART, VSYNC et suspension adaptée au SoC.

Le contenu des couches retenues possède une couverture conservatrice dans `gen_graphics::coverage`, calculée pendant leur construction puis réutilisée pendant les gestes. Une grille fixe décrit les régions occupées ; son itérateur produit des rectangles disjoints sans allocation. `Primitive::Layer` conserve l'alpha prémultiplié et impose des crops à échelle 1:1, avec des coordonnées source distinctes de la destination. Le pilote possède les états de mélange associés aux programmes et vérifie les ressources résolues avant publication. Le contrat de fond opaque fusionne mélange du flou et assombrissement ; seules les deux textures publiques prévues sont échantillonnées. Ces optimisations réduisent le travail par pixel sans agrandir les files, allouer une surface supplémentaire ou modifier les effacements privés. Voir les [contrats et mesures du compositeur](display.md#composition-gpu-et-cadence).

La dépendance d'une fenêtre aux pixels dessinés avant elle est décrite une seule fois par `composition::WindowBase`. Les fenêtres natives utilisent leur propre surface vitrée complète ; CPU et GPU peuvent éviter l'accueil masqué et les copies préalables inutiles dans leurs aperçus. Les fenêtres système et les panneaux conservent leur fond, et l'accueil reste composé autour d'une fenêtre en cours de réduction. Ce contrat est interne au compositeur : une app ne peut pas s'attribuer cette propriété. Les [mesures et vérifications visuelles](display.md#composition-des-fenêtres-natives) contrôlent ce changement sans modifier les effacements de sécurité.

Après activation des IRQ clavier/tactile, seule l'IRQ acquitte leurs registres de statut. Le polling de secours examine encore les files DMA validées, mais ne lit plus les deux registres MMIO sous le verrou de propriété à chaque passage de la boucle. Avant activation des IRQ, le polling conserve l'acquittement. Les rapports déjà présents lors de l'activation ou d'un acquittement restent ainsi récupérables, sans supprimer de mouvement ni de relâchement.

Les opérations communes de texte utilisent deux tables de correspondance Latin-1 calculées à la compilation depuis l’atlas (1 Kio au total), avec recherche Unicode et glyphe de remplacement inchangés. Le dessin résout chaque glyphe une seule fois. La troncature et les paragraphes accumulent les avances fractionnaires en un parcours, sans remesurer tous les préfixes ni arrondir chaque caractère séparément. Cette couche est commune au rendu CPU et à l’enregistrement GPU ; elle ne conserve aucun texte privé.

Le pilote GPU regroupe les dessins contigus de même programme et ressource, par lots de 256 au maximum, puis génère leurs instances directement dans l’arène VirGL. `Encoder::command_generated` fournit une écriture bornée et ne publie la commande que si tous les mots attendus ont été écrits. Une erreur, un dépassement ou une écriture incomplète conserve le préfixe publié intact. Le tampon intermédiaire de 22 Kio disparaît ; les validations des instances, ressources, cibles et clips restent obligatoires. Les changements de cible et de passe de flou interrompent chaque lot. L’image entière demeure validée avant notification du GPU et les plages en vol restent exclusives.

## Exécution résidente et transferts bloc

Le superviseur possède le chargement applicatif de bout en bout : la couche de composition ne lui fournit plus un ELF relu à chaque événement. Le runtime délivre un reçu opaque après validation complète ; le superviseur le conserve uniquement avec l'image chargée. Sa réutilisation vérifie l'identité de session, la génération de l'instance, le paquet et la confiance de l'éditeur. Les [contrats de cycle de vie](applications.md#réutilisation-des-images-vérifiées) détaillent les invalidations et l'effacement. Les droits ne sont jamais mis en cache par ce mécanisme.

`hal::services::BlockDevice` expose aussi des plages contiguës de secteurs, avec validation de leur longueur et de toute leur étendue avant le premier transfert. L'adaptateur portable délègue aux opérations de 512 octets existantes ; un BSP peut fournir son propre regroupement borné sans changer le magasin ni la cryptographie. `FileDisk` utilise une seule lecture/écriture contiguë ; VirtIO utilise au plus six secteurs par requête, dans sa page DMA de 4 Kio existante. En-tête, statut, anneaux et données ont des régions disjointes vérifiées à la compilation. Les complétions et le statut restent validés avant de recopier les données ; une file en erreur est inutilisable.

Le magasin utilise ces plages pour les objets et les en-têtes du journal. Un en-tête de 64 Kio passe de 128 à 22 requêtes VirtIO, sans mémoire DMA supplémentaire. Le dernier secteur d'un objet reste correctement complété à zéro ; son empreinte couvre toujours sa longueur exacte. Le format disque, les deux copies du journal et les deux barrières de durabilité restent identiques : données, `flush`, en-tête alternatif, `flush`, puis accusé de succès. Toute erreur d'écriture, même après une partie du lot, empoisonne le magasin courant. Les tests de coupure continuent d'injecter les pannes secteur par secteur grâce à l'adaptateur portable.

Les requêtes respectent le [contrat VirtIO Block §5.2.6.1](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html) : données multiples de 512 octets, secteurs dans la capacité annoncée, aucune donnée et secteur zéro pour `FLUSH`. Aucun changement des paramètres Gen-Cypher, du budget EL0 ou du rythme graphique n'est utilisé pour obtenir ce gain.

`scripts/benchmark_native.py --baseline /chemin/gen-kernel --screen phone-qhd --gic 3 --samples 3` compare des instantanés vérifiés des deux noyaux en alternant leur ordre. Chaque session reçoit une copie neuve du même disque chiffré et le même paquet signé. Le résultat mesure le temps hôte entre le relâchement du pointeur et la fin de l'événement natif, pas la présentation à l'écran ni les FPS. Les mesures brutes et les empreintes des noyaux sont conservées dans `artifacts/native-resident-1440x3200-gic3.json` ; les disques et copies de noyaux temporaires sont supprimés à la fin.

Mesures du 6 novembre 2026, QEMU/VirGL, GICv3, 1440 × 3200, app Compteur signée : trois sessions par version, chacune avec un lancement initial, huit actions et quatre reprises. La référence est l'état de travail précédant cette passe, incluant déjà les optimisations de composition GPU. Les valeurs sont les médianes des médianes par session ; les délais de reprise restent variables selon la session.

| Délai jusqu'au résultat natif | Avant | Après | Réduction |
| --- | ---: | ---: | ---: |
| Premier lancement | 137,8 ms | 81,9 ms | 40,6 % |
| Action avec écriture privée chiffrée | 170,4 ms | 147,8 ms | 13,3 % |
| Reprise depuis la bibliothèque | 392,7 ms | 362,3 ms | 7,7 % |

Ces résultats concernent ce scénario QEMU, pas toutes les apps ni un téléphone physique. Le cache seul avait peu changé le délai de reprise ; le regroupement bloc traite le coût restant du journal. Les deux étapes ont leurs rapports séparés (`native-cache-only-*` et `native-resident-*`). La réduction déterministe est de 128 à 22 requêtes pour chaque en-tête et de zéro relecture du paquet sur le chemin résident. Le nombre de résidents et la réservation DMA restent constants.

## Verrouillage et bouton système

`hal::SystemButton::Power` est un événement privilégié indépendant du clavier des apps. Le port QEMU traduit la touche physique Power ou F12 vers cet événement ; un futur pilote GPIO/PMIC fournira le même contrat. La file d’entrée lui réserve une place et retire les frappes/touches de l’ancienne surface. Les répétitions automatiques de virtio-input ne produisent pas d’appuis supplémentaires.

`ui::state::device` possède uniquement la présentation : Session, Locked, Challenge, Opening (attente du service) et Off. Le réveil passe de Off à Locked sans demande de déverrouillage. Les gestes de session, commandes de navigation et cibles applicatives sont inaccessibles derrière la couverture. Le service reste seul propriétaire de l’authentification et du coffre Gen-Cypher. Un verrouillage ou l’annulation du défi pendant une dérivation avance l’époque restrictive, rend les réponses antérieures inacceptables et efface le texte secret. Le rendu remplace immédiatement les contenus privés ; les caches CPU/GPU des fenêtres, cartes et flous privés sont effacés. L’état Off n’entretient ni animation ni rafraîchissement périodique de l’UI.

Le bouton de déverrouillage et l’outil d’authentification partagent une pose publique réversible de 240 ms, avec la même géométrie pour le dessin et le toucher. L’annulation efface immédiatement le secret puis replie l’outil vide. Après confirmation du service, la disparition recompose le fond public existant ; aucun instantané du défi ni tampon supplémentaire n’est conservé. Les acquittements Ready/Unlocked sont idempotents. La présentation complète du verrouillage occupe 128 octets sur l’hôte 64 bits testé ; les animations réduites choisissent directement les mêmes destinations, sans modifier les délais de sécurité.

Le verrouillage est actuellement une fermeture complète de session : les apps sont arrêtées, les clés du coffre sont retirées et les objets temporaires sans disque sont effacés. Une simple extinction de dalle avec maintien d’une session authentifiée n’est pas assimilée à ce verrouillage. Le délai d’inactivité est configurable. La phrase secrète et le PIN de 8 à 12 chiffres restent reconnus pour les profils existants ; une nouvelle installation utilise le schéma. L’identifiant d’authentification 2 est retiré et refusé sans conversion implicite. Les interfaces physiques de puissance de la dalle et du SoC (suspend/reprise et sources de réveil), ainsi que la biométrie, restent à intégrer. Elles devront réutiliser la même décision du service ; une transition visuelle ne pourra jamais accorder l’accès.

`scripts/smoke_lock.py` vérifie F12, l’écran noir, l’isolation des commandes, le réveil et l’ouverture explicite. `--secure` utilise un disque jetable et vérifie aussi l’interruption d’un vrai déverrouillage Gen-Cypher par le bouton latéral.

Après l'acquittement durable du service, `gen_hal::power::Handoff` ordonne
trois étapes : `Platform::quiesce_power` arrête les services périphériques,
le drain graphique retire DMA/IRQ/alimentation GPU, puis `prepare_power`
finalise le passage au firmware. Le BSP conserve les registres et les canaux
partagés ; le cœur ne peut pas démarrer la libération du secours pendant un
échange électrique du GPU. Chaque appel avance un seul propriétaire, sans
attente ni allocation. Les bornes individuelles restent de deux secondes ;
leur séquence possède une borne totale de six secondes, contre deux pour
l'ancien lancement parallèle. Ce coût maximal supplémentaire concerne un
arrêt explicite, sans effet sur les frames ou le repos. Le coordinateur occupe
au plus 144 octets sur la pile du superviseur, une fois par demande. Une erreur
ou un recul d'horloge interdit définitivement l'appel matériel sur cette demande.
Les délais de transaction matériels ne changent pas.

## Chemin d'accès à une ressource

1. Le superviseur fournit l'identité, le premier plan et le temps monotone.
2. `Policy::open` vérifie l'état courant et crée un handle privé.
3. Juste avant chaque opération, `authorize` revérifie sujet, génération, époque, coupure, verrouillage, règle, échéance et budget d'usage.
4. Un partage entre applications utilise `authorize_share`, qui vérifie le destinataire et la catégorie. Le broker de widgets possède une opération distincte après validation du champ déclaré et de son consentement ; `authorize` refuse toujours le partage générique.
5. Le service effectue la copie bornée. Un refus ne copie pas le contenu.

Les changements de règle invalident les handles de cette règle. Les changements de verrouillage, coupure ou premier plan invalident l'ensemble des handles : un choix conservateur pour ce premier système. Un handle n'est ni une chaîne transportable ni une autorisation permanente. Il est limité à l'instance unique du moniteur qui l'a créé.

Une projection privée possédée par le système peut ne pas utiliser de lease
applicative. Le superviseur vérifie alors son autorité, son scope et le temps,
puis appelle `Policy::note_system_read` avant publication. Cette opération ne
donne aucun droit : elle refuse verrouillage et coupure, et conserve seulement
la provenance nécessaire au retrait ultérieur des pixels.

Les règles et messages sont dans des tableaux de taille fixe. L'unicité d'usage réside dans le moniteur, pas dans le handle : ouvrir plusieurs handles ne multiplie pas le budget. Un recul temporel ferme définitivement les accès jusqu'au redémarrage. Les compteurs de révocation ne bouclent jamais ; leur épuisement échoue en refusant les accès concernés.

## Applications EL0 et frontière des appels système

`user/demo` et `user/builtin` produisent des ELF Rust autonomes : sondes explicites de développement et frontends des six applications intégrées. Le script les compile avant de les intégrer au noyau ; aucune fonction noyau n'est réutilisée comme code utilisateur. Les paquets installés empruntent le même moteur EL0. Le validateur refuse format/architecture incorrects, images dynamiques, segments hors fenêtre, pages superposées, pages W+X et point d'entrée hors code chargé. Le noyau conserve au plus quatre images résidentes, initialise le BSS et fournit une pile privée neuve à chaque invocation. La mémoire résidente peut être évincée ; les apps intégrées reconstruisent donc leurs données via le stockage privé, chiffré avec un coffre, temporaire sans disque. Les identités et le cycle de vie restent dans le registre de confiance.

Le SDK prête sa scène à `Application::compose` ; les frontends intégrés la remplissent via `gen_builtin_apps::handle_into`. Le chargement du document, la composition et le reflow ne retiennent ainsi pas plusieurs valeurs `AppScene` de 4 Kio sur la pile EL0 de 16 Kio. Les anciens frontends conservent `on_event` par le pont par défaut, sans changement du wire ni des syscalls. La sérialisation intervient dans une fonction séparée après le retour de la composition, et la réutilisation d'une scène efface d'abord ses textes, nœuds et animations précédents.

`SVC #0` utilise `x8` pour le numéro d'opération, `x0..x2` pour les arguments et `x0` pour le résultat signé. L'identité vient exclusivement du contexte noyau actif. Les opérations exposées sont sortie, temps système, demande de ressource, écriture/lecture de note, partage de note, lecture de boîte de réception et publication locale GDS/1. L’ABI native ajoute scène (8), événement (9), lecture/écriture privée (10/11) et publication de champ GDS/2 (12), avec leurs propres limites. Aucun appel ne change les politiques ou les consentements de publication. Les champs des widgets ont un propriétaire et un type imposés par le catalogue, indépendants des arguments fournis par l’application. Les copies de la démonstration sont limitées à 128 octets et vérifient toutes les pages, les dépassements arithmétiques et le sens de l'accès. Code, gardes, pointeurs noyau et alias physiques d'une autre application sont refusés.

Les erreurs de service sont négatives (`-13` accès refusé, `-14` pointeur invalide, `-19` pilote absent, `-22` argument invalide, `-38` appel inconnu). Les exceptions CPU d'EL0 arrêtent l'invocation et rendent la main au superviseur. Une faute EL1 reste fatale. Le contexte service, y compris son invocation EL0, peut être préempté et repris. Il n’existe pas encore de multi-cœur ni de séparation des pilotes en processus.

Le firmware de démarrage et les pilotes de tablette sont une couche de portage séparée. Le choix du matériel précède l'implémentation du démarrage vérifié et du contrôle DMA/SMMU.

## Sources de protocole

Les implémentations du projet utilisent les contrats matériels documentés, sans importer leur code : [cible Rust bare metal ARM64](https://doc.rust-lang.org/rustc/platform-support/aarch64-unknown-none.html), [carte QEMU virt](https://www.qemu.org/docs/master/system/arm/virt.html), [chargeur ELF générique](https://www.qemu.org/docs/master/system/generic-loader.html), [fw_cfg](https://www.qemu.org/docs/master/specs/fw_cfg.html), [format RAMFB](https://github.com/qemu/qemu/blob/master/hw/display/ramfb.c), [virtio 1.2, files et périphérique d'entrée](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html), [gestion mémoire ARM](https://developer.arm.com/-/media/Arm%20Developer%20Community/PDF/Learn%20the%20Architecture/LearnTheArchitecture-MemoryManagement-101811_0100_00_en.pdf).

Le bureau et ses contrats de données sont décrits dans [l’architecture UI](ui.md) et [GDS/1, GWP/3 et G-CLOUD](data-contracts.md). Le header lit une date UTC via le RTC PL031 paramétré par la plateforme ; cette horloge civile ne modifie jamais les échéances monotones du moniteur.

## Frontières d'évolution vérifiées

Le graphe Cargo sépare `hal`, `abi` et `policy`. La HAL réexporte les contrats
de connexion purs de `app-contract`, sans importer UI, Runtime ou politique ;
le contrôle d'architecture vérifie cette frontière. `desktop` dépend du moniteur
pour ses identités et ressources ; `shell` compose permissions et publications ;
`ui` consomme ces services en lecture seule. Seuls les exécutables hôte et noyau
composent les adaptateurs. Les bibliothèques de domaine et de présentation
n'importent aucun pilote ni adresse de carte.

Le bureau encapsule ses collections et expose des mutations validées. Une proposition de widgets entre par `UiState::apply_widget_plan`, puis `Desktop` et `Board` : la validation précède toute mutation et notification. Les actions de présentation ne franchissent pas l'adaptateur du noyau ; un enum `Effect` distinct rend leur traitement exhaustif. Les entrées clavier et pointeur passent par la même machine d'état et respectent la capture modale.

La méthode de saisie `ui::keyboard` possède uniquement la présentation, les maintiens et la capture des touches. Elle émet des commandes `Edit`, interprétées par le champ actif qui possède un `desktop::text::TextBuffer<N>` borné. La recherche intègre ce contrat avec une capacité de 64 octets, sans accès réseau ni historique de frappe. Le clavier physique utilise les mêmes opérations d'édition. Perdre le focus ou annuler la capture supprime les répétitions ; aucun clavier masqué derrière une autre vue ne modifie son texte. L'éditeur, la disposition des touches et le rendu sont séparés, sans dépendance aux pilotes ni nouvel allocateur.

Les gestes de page conservent l'axe choisi et leur position affichée jusqu'au relâchement, y compris lorsqu'une pression reprend une animation. L'adaptateur matériel peut borner aux bords logiques un déplacement qui atteint une marge uniquement si un swipe horizontal est déjà capturé. Une pression initiale dans une marge, une coordonnée physique invalide ou une annulation ne crée jamais de cible interactive.

Les publications ont une façade dédiée dans `crates/shell/src/publications.rs`. Les vues obtiennent des métadonnées et des valeurs contrôlées, sans accès direct au broker permettant d'ignorer le verrouillage. Les écritures observent le temps du moniteur ; les consentements et échéances restent indépendants pour chaque champ. Le rendu utilise une clé de cache explicite : changement de présentation, de politique, de publication de minute civile et, uniquement pour les pages temporelles, de seconde monotone. La luminosité agit après composition.

Ces frontières rendent les extensions vérifiables, avec un chargement contrôlé de paquets ELF signés. Les identités et schémas des applications installées viennent désormais des manifestes signés. Le registre, les droits durables et les données privées sont chiffrés. Les migrations de schémas incompatibles restent explicitement refusées. Voir les [frontières applicatives et le magasin](applications.md) ainsi que [le coffre et le magasin bloc](gen-cypher.md). Une évolution vers plusieurs processus ou cœurs nécessitera d’étendre le protocole d’accès aux services et la synchronisation ; les quatre contextes actuels restent sur un seul cœur. Les buffers graphiques et les temps mesurés sous QEMU ne valident ni la consommation ni la fluidité sur une tablette physique.

Le test `smoke_launcher_space.py` active la trace `virtio_input_queue_full` de QEMU et vérifie les rafales pendant le dessin. La file du périphérique contient 64 descripteurs ; un rapport complet est abandonné si sa réservation échoue ([implémentation QEMU, contrat de transport consulté](https://github.com/qemu/qemu/blob/v8.2.0/hw/input/virtio-input.c)). Le pilote Rust recycle ces descripteurs dans l’interruption, sans importer ce code. `gen_hal::input::EventQueue` est indépendant de QEMU et réutilisable par les futurs pilotes de tablette ou téléphone.

Les intentions prioritaires du service distinguent annulation d'accès et retrait des pixels. Deux compteurs atomiques bornés servent ces responsabilités ; la présentation dépend uniquement du second et de la révision privée de `Policy`. La provenance des leases et lectures système permet de conserver les sorties pour un contrôle n'ayant produit aucun contenu privé. Ce mécanisme ne déplace aucun travail matériel, accès au coffre ou attente dans l'UI et n'ajoute aucun framebuffer.

## Connexions et communications : état de l'intégration

Les contrats HAL et `gen-app-contract` portent les projections et commandes
typées ; [gen-connectivity](../crates/connectivity/README.md) possède les cycles
Wi-Fi, Bluetooth et USB, [gen-telephony](../crates/telephony/README.md) les SIM,
appels et SMS. Ces services `no_std` bornent files, identités, délais et travail
par progression. L'UI de confiance et les frontends EL0 émettent des demandes ;
le service contrôle l'identité réelle, les droits et les réponses avant de
publier un état. Autorisation, matériel disponible, activation observée et
accès Internet restent distincts. Les BSP QEMU et MT6763 core-preview déclarent
actuellement ces adaptateurs radio/modem et USB de données `Unavailable` :
une préférence enregistrée ne produit ni réseau, ni SIM, ni succès d'appel.

Le Runtime conserve le [journal chiffré des communications](communication-journal.md)
par scope. Le chemin OGST v1 retient 2 048 entrées dans 256 pages et un index ;
le chemin natif OGST v2 utilise des collections paginées pour les enregistrements,
intentions, faits de déduplication et notifications. Les collections v2,
réservations durables de quota communes aux écrivains et collecte coopérative
sont implémentées. V1 reste le format physique par défaut ; le passage à v2
est une opération explicite de copie, vérification puis commit vers une
destination vierge, qui conserve la source et les révisions logiques.
La capacité reste limitée par le volume, les quotas et les bornes des arbres ;
v2 n'est pas un historique illimité. L'intention précède l'envoi ; le commit
d'un reçu précède son acquittement modem. Le cache
des demandes et le garde de transfert évitent les doubles soumissions entre
admission et écriture. Les opérations ABI 21–24 ajoutent des intentions distinctes
du contenu et une réconciliation explicite ; les ABI 18/20 restent compatibles.
Aucun de ces appels ne fait d'I/O ni de crypto dans le SVC ; le cache est préparé
par le service. Un résultat perdu reste inconnu et n'est jamais réémis
automatiquement. Les vues Communication
et les notifications consomment des projections autorisées de ce journal ;
une donnée persistée ne devient pas un état radio courant après redémarrage.
Le centre de notifications acquitte ses faits seulement après son propre commit.
L'index des conversations ne contient pas de corps ; les messages longs sont
projetés par continuations UTF-8 bornées sans agrandir toutes les entrées UI.

La migration logique du journal vers les collections v2 est également explicite :
copie par quanta de quatre enregistrements, vérification puis publication atomique.
Une mutation de la source interdit la publication du staging périmé. La purge
conserve les faits d'idempotence et refuse les opérations inconnues, les notices
non acquittées et les références encore actives. Les MMS et SMS multipart restent
exclus de la purge tant que leurs propriétaires n'ont pas retiré toutes leurs
références. Le chemin v1 garde ses plafonds de 512 objets racine, 2 048 entrées
de journal, quatre blobs et seize checkpoints. En v2, archives scellées et
checkpoints sont paginés selon le quota ; quatre transferts de blobs peuvent
être actifs, avec 300 Kio maximum par blob. Le spool scellé de huit capsules
complète la réception verrouillée ; sa saturation laisse les SMS au modem
jusqu'à leur conservation durable. Aucun manque de place ne déclenche une purge.

Le backend [IMS](../crates/ims/README.md) `host::HostBackend` implémente le
contrat téléphonie avec UICC et route PDP injectés. Il compose le challenge AKA,
les quatre associations [ESP](../crates/ipsec/README.md), l'inscription REGISTER
avec preuve réciproque, le renouvellement et le remplacement des clés. Les
dialogues UDP entrants/sortants, la course CANCEL/200 suivie d'ACK/BYE et la
mise en attente/reprise disposent de propriétaires exécutables ; les profils
SIP/SDP refusés restent indiqués dans le README. Le propriétaire réseau commun
UDP/TCP et les transports DNS/HTTP/TLS en flux sont décrits dans
[le contrat réseau](connectivity-scheduling.md).
Les BSP actuels ne sélectionnent pas ce backend comme modem disponible.

Le sous-profil SMS sur IMS transporte RP dans SIP MESSAGE/UDP avec SMSC, PSI
et IP-SM-GW explicitement configurés. Une réponse SIP 202 n'est pas un succès
SMS : le résultat attend un RP-ACK corrélé. Les SMS, rapports de statut et
WAP Push entrants sont remis au propriétaire de persistance avec un reçu opaque ;
le RP-ACK attend l'acquittement après commit durable. La découverte UICC de ces
paramètres, RP-SMMA et le profil sans MSISDN restent refusés.

Le raccord [média](../crates/media/README.md) compose le propriétaire PCM HAL,
un worker de codec explicitement admis et un transport RTP lié au pair, au port
et au payload négociés, sur le même propriétaire réseau. La négociation actuelle
accepte PCMU/PCMA seulement si le worker correspondant existe et est admis ;
elle n'installe aucun codec à partir d'un nom SDP. Le profil média est RTP/AVP
sur un PDP explicitement admis, sans SRTP. DTMF, tampon de gigue, mise en attente
et révocation appartiennent à ce parcours. Le démarrage audio et l'arrêt
effectif exigent des événements du pilote ; aucun pilote audio/modem ni codec
natif n'est rendu disponible par cette composition. Ces contrats ne constituent
pas une qualification VoLTE/VoWiFi.

Le profil opérateur commun lie APN, rôles Internet/IMS/MMS, famille IP,
authentification, MMSC et proxy à une SIM et une révision explicites. Le moteur
MM1/WSP prend en charge un sous-profil MMS 1.0–1.3 borné, avec multipart mixed,
corrélation des réponses et conservation durable requise avant acquittement.
Les notifications WAP Push binaires sont réassemblées et journalisées avec
identité SIM, origine, ports et références de concaténation ; elles donnent un
état `PendingDownload`, sans lancer de GET. `gen_runtime::mms_transport::Journaled`
associe le service MMS et ses blobs scellés à un véritable `JournalId`, et exige
le commit avant ACK. Les pièces possèdent des métadonnées et des plages bornées,
avec projection et lecture autorisées ; aucun nom de pièce n'est un chemin ou
une autorisation de décodeur. Le transport HTTP en flux et la route PDP restent
injectés. La récupération exige un choix explicite et un profil admis ; elle
n'est pas déclenchée par une notification ou une restauration.

Le propriétaire eSIM et son raccord au superviseur composent ES9+/ES10,
offre authentifiée, consentement, code de confirmation, installation et gestion
explicite du profil. Une eUICC réellement observée vide peut installer son
premier profil sur un Wi-Fi choisi, après déverrouillage OS ; elle ne dépend
pas d'une SIM cellulaire déjà prête. Une exigence PIN/PUK observée reste
bloquante. Annulation signée et récupération des notifications pendantes sont
journalisées ; une mutation au résultat inconnu n'est jamais rejouée
automatiquement. L'APDU physique, les observations de carte/réseau, le DNS et
la confiance TLS SM-DP+ doivent encore être fournis par un BSP et le superviseur
capables. Les BSP actuels n'annoncent aucune capacité eUICC effective.
Les extensions refusées sont énumérées dans le [contrat téléphonie](../crates/telephony/README.md).

Les travaux restants dépassent une configuration de périphérique ou d'opérateur :

- supplicant WPA, pile hôte Bluetooth et pilotes radio/contrôleur USB ; le
  stockage chiffré des associations et préférences SIM est présent, mais les
  raccordements des classes USB et du mode développeur authentifié restent
  nécessaires. NCM et MTP fournissent des moteurs bornés, pas un pilote de carte ;
- procédures IMS au-delà du sous-profil du backend publié, IKEv2/ePDG/EAP-AKA
  et NAT-T. Le raccord ESP actuel n'accepte
  que les clés d'accès AKA v1 ; les clés masquées v2 exigent encore un contrat
  d'interopérabilité avant tout usage ESP ;
- codecs natifs isolés, notamment AMR/AMR-WB, pilotes audio, protection SRTP,
  routes APN et procédures opérateur, notamment urgence. PCMU/PCMA négociables
  ne remplacent pas l'admission du worker ni celle du matériel ;
- qualification des parcours LPA et de leurs profils JSON/ASN.1 avec un eUICC
  et un SM-DP+ indépendants ; les simulations ne valident pas une carte réelle ;
- retrait complet des références MMS/multipart avant leur purge et collecte
  des blobs scellés orphelins après interruption. Ces contenus sont conservés
  prudemment ; une migration exige l'espace temporaire de copie et de vérification.

Les essais hôte, QEMU et les preuves Device Lab ont des portées distinctes.
La passe de consolidation exerce les pages Connexions et le verrouillage sous
QEMU GICv3 ; le parcours GICv2 sur disque jetable valide les intentions par les
vrais SVC 21–24, le refus d'un disque non marqué et le retrait d'autorité du
service avant nettoyage. Les contrôles et leurs limites sont décrits dans
[la validation ciblée](connectivity-scheduling.md#validation-ciblée).
Aucun de ces raccordements logiciels ne prouve une émission radio, un appel
commercial, la conformité opérateur ou les performances d'un futur appareil.

## Device Lab et versions système

La découverte PC réutilise la collecte Linux et produit un inventaire et un plan
UEFI/ISA/ACPI/PCI/IOMMU avec leurs lacunes. Voir [le parcours PC](pc-bringup.md).
Le [mode fenêtré](pc-desktop.md) est un choix explicite du BSP ou du simulateur,
avec huit fenêtres et scènes retenues partagées par les chemins CPU et GPU,
indépendamment des quatre images ELF résidentes.
La référence QEMU dispose séparément d'un noyau x86 et d'un chargeur UEFI Rust.
Les pilotes d'un PC physique et son installation restent à qualifier par le
Device Lab ; le mode fenêtré ou un inventaire ne les remplacent pas.

Le [Store commun](ecosystem-store.md) filtre les vrais artefacts ISA/ABI et
héberge des scènes en mode compact ou fenêtré. Un workflow de création distingue
édition, validation, construction, revue et publication ; chaque reçu est lié
à la révision et à l'artefact signé. Le futur créateur utilisera ces contrats
sans embarquer une autorité Admin ou exécuter un compilateur dans l'UI.

## Services d'écosystème

Les [notifications globales](global-notifications.md) utilisent un seul centre
avec provenance système/applicative distincte, permission explicite et file
d'admission bornée. Les SVC copient et admettent ; Background persiste avant de
projeter. Le verrouillage ne conserve que des résumés publics, sans titre,
corps ou route privée. Les mêmes cartes sont rendues sur CPU et GPU.

Le [mode Économie](energy-saver.md) reste indépendant du profil graphique et de
l'accessibilité mémorisés. Son quota d'admission ordinaire est 30 ms/100 ms avec
report de dette, et son plafond de présentation 30 Hz. Sécurité et maintenance
matérielle ont leurs contrats prioritaires. Il n'annonce ni DVFS mesuré, ni
consommation physique, ni suppression d'une échéance cryptographique.

[OGEN Cloud](../server/cloud/README.md) sépare comptes, appareils et sessions
du registre Admin gen-node. Le client `gen-cloud` valide le protocole avant
signature par une clé de profil scellée ; le service possède transport TLS,
époques et jetons. Le portefeuille conserve les enveloppes privées côté client
et des versions chiffrées côté serveur. Les métadonnées, révisions, révocations
et reçus d'opérations appartiennent au même journal transactionnel. L'empreinte
d'audit vérifiée est conservée sous le scope chiffré du compte : elle détecte
une divergence relative à ce point local, sans créer une preuve de transparence
publique ou un compteur anti-rejeu matériel du disque.

L'assistant futur est optionnel : `gen_system::assistant::Provider` déclare ses
besoins CPU/mémoire, accélérateur et microphone ; le contrôleur exige admission,
consentement, session ouverte, époque et délai. Il arrête capture et inférence
avant la revue. Une réponse est une proposition, jamais une commande privilégiée.
`Runtime::propose_assistant_action` réutilise le broker existant, le manifeste
`assistant_allowed`, les permissions et une confirmation pour chaque invocation.
Les autorisations mémorisées des raccourcis ne sont pas réutilisées pour lui.
L'UI ne remplace Recherche que sur Accueil et après une projection d'admission ;
Applications, Supervision et Communication gardent leur recherche contextuelle.
Aucun moteur vocal ou modèle n'est installé par cette préparation.

Le [Device Lab](device-campaigns.md) possède les graphes de tâches hôte, les
reçus durables et les projections de progression. Les campagnes et journaux des
BSP restent les propriétaires des opérations matérielles. Le serveur de
publication n’est ni un agent USB ni une autorité de qualification d’une unité.

Le contrat `gen-update` est partagé entre le validateur hôte et le client
`no_std`. Le réseau fournit des octets bornés à un propriétaire de stockage ;
le service vérifie et prépare une image inactive, puis reçoit un consentement
séparé. Le sélecteur de démarrage appartient à la plateforme et doit rester
indépendant du système essayé. La référence actuelle est QEMU, avec des tests
de coupure et de confirmation. Voir [versions système](system-releases.md) pour
la provenance, les canaux, les limites de confiance et l’adoption d’un BSP.

## Vecteurs compilés

`gen-vector` fournit des géométries immuables validées, un rasteriseur no_std et des horloges sans I/O. Son importeur XML optionnel reste dans les outils hôte. GAPP/2 authentifie les ressources ; le runtime partage leur propriété, Gen-UIX référence leurs identifiants et le superviseur prépare les surfaces hors dessin. [Contrat complet](svg.md).

Le shell PC distingue la composition du bureau de la visibilité effective de
ses fenêtres : une surcouche opaque ne réveille pas les travaux SVG des fenêtres
masquées. `ui::state::desktop_shell` possède les routes PC et l’historique borné
de Paramètres ; `gen_desktop::windows` possède le placement public. Paramètres
reste une fenêtre système rendue par l’hôte, sans déplacer ses effets privilégiés
dans un ELF. Voir [le bureau PC](ui.md#bureau-pc) pour les ancrages et gestes.

## Terminal local

Le [Terminal](terminal.md) est une surface de confiance du bureau.
`gen-system::terminal` définit les messages et les opérations fermées,
`gen-terminal` analyse les lignes et fait progresser une étape à la fois et
`kernel/src/service/terminal` relie ces opérations aux propriétaires existants.
Le parseur sert à la saisie interactive, aux scripts et à la complétion.
Le module `admission` contrôle la structure et les commandes permises avant
l’exécution. Le superviseur résout la cible et vérifie les droits au moment
de l’opération.

L’UI gère l’édition, les onglets et la grille de caractères. Son module
`state/terminal/transport` relie chaque réponse à un onglet, une session et une
commande. L’état `Job` distingue l’attente d’un accord, l’envoi de cet accord
et l’annulation. Avant envoi, Ctrl+C termine la commande localement. Après
envoi, l’onglet attend l’acquittement et ignore les effets tardifs. Si la file
est pleine, seule l’annulation de la demande d’autorisation peut être retentée.
La barrière de révocation du service couvre ces messages. Le port série ne
peut pas émettre de commande dans ce canal.

Le bureau utilise une référence réservée pour cette application hébergée.
Dans OGDP/13, la référence 85 suit les 64 applications du dictionnaire,
12 dossiers et 8 catégories. Le bit 16 des options de bureau mémorise le
plein écran après déverrouillage. Les bureaux sans cette préférence ni
référence supplémentaire restent encodables dans le format antérieur.

Le service de documents `gen-runtime::filesystem` est indépendant de la ligne
de commande et réutilisable par un explorateur. Il partage les transactions du
coffre. Chaque fichier occupe un objet et l'index authentifié associe les noms
aux objets du profil. Le service possède également les volumes volatils.
Un programme tiers peut uniquement retirer une copie explicitement préparée
pour son instance avec l'appel SDK `read_shared_document`.
