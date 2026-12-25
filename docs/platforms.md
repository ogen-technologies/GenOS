# Séparer l'OS de chaque appareil

Le noyau, l'interface et les permissions ne doivent pas contenir de détection de marque, d'adresse MT6763 ou de particularité Samsung. Les interfaces sont statiques et monomorphisées par Rust : les adresses sont fournies par la composition de carte. Le backend graphique expose un trait sélectionné au démarrage, sans allocation par image.

| Couche | Responsabilité | Emplacement |
| --- | --- | --- |
| Applications | Exécutables utilisateur et ABI bornée | `user/`, `crates/abi/` |
| Services et permissions | Identités, règles, notes, partage, journal | `crates/policy/`, `crates/shell/` |
| Interface | Rendu logique, transformation d'événements en actions | `crates/ui/`, `kernel/src/interface.rs` |
| Graphique | Commandes, capacités, textures, échéances et coûts mesurés | `crates/graphics/` |
| HAL | Contrats console, affichage, entrées, interruptions, surfaces, plan mémoire | `crates/hal/` |
| Architecture CPU | MMU, exceptions, transitions utilisateur/superviseur, timer et MMIO propres à l'ISA | `kernel/src/arch/aarch64/`, `kernel/src/arch/x86_64/` |
| Pilotes | Protocoles PL011, GIC, RAMFB, virtio ; paramètres fournis par la plateforme | `kernel/src/drivers/` |
| Support d'un appareil | Profil, composition des pilotes, adresses, DMA, liaison et contrat d'amorçage | `devices/<appareil>/` |
| Sélection native | Alias génériques vers le BSP choisi à la compilation | `kernel/src/platform/` |
| Outillage des appareils | Catalogue, recettes, validation ELF, paquets et adaptateurs de déploiement | `devices/support/`, `scripts/device.py` |
| Preuves matérielles | Observations, contradictions, confiance et informations manquantes | `devices/<appareil>/evidence/` |

## Contrats déjà utilisés

Le [catalogue BSP](../devices/README.md) est opérationnel pour QEMU. `make devices`, `make device-info DEVICE=mt6763-tablet`, `make device-plan DEVICE=qemu-virt VARIANT=gic3` et `make package` utilisent la même bibliothèque. Chaque image est vérifiée contre son appareil, sa variante et son affichage avant lancement. Le profil tablette dispose d'une inspection USB et de sauvegardes d'amorçage en lecture seule ; il reste explicitement non démarrable tant que le BSP natif n'est pas implémenté.

`Platform` choisit les implémentations de `ConsoleDevice`, `DisplayDevice`, `InputDevice`, `InterruptController`, `BlockDevice`, `EntropySource` et `NetworkDevice`, ainsi qu'un `MemoryMap`. Les initialisations du stockage, de l’entropie et du réseau passent aussi par ce contrat. `main.rs` n'accède à aucune adresse matérielle ; les interruptions d’affichage sont déléguées par la HAL, sans référence à VirtIO dans le timer CPU. Les pilotes ne dépendent ni de `gen-shell`, ni de `gen-policy`, ni d'une plateforme ; ils reçoivent leurs paramètres par types Rust. La fonctionnalité Cargo du BSP sélectionne les pilotes concrets nécessaires. Le compositeur reçoit la configuration MMIO/IRQ/DMA, les dimensions physiques et logiques ; les atlas arrivent par le contrat `ImageUpload`. Il n’importe ni la plateforme active ni le module UI. Les effets matériels et les références vers le framebuffer sont confinés aux implémentations de pilotes et à l'architecture CPU.

La surface d'affichage décrit largeur, hauteur et stride en pixels XRGB8888. Le pilote conserve la propriété de la mémoire ; la surface est un emprunt exclusif limité à un rendu. `present()` porte la synchronisation propre au matériel. Le contrat `gen_hal::display` sépare pixels physiques et unités logiques : 480 unités de large, hauteur adaptée entre 800 et 1200, ou 480 × 800 avec `LAYOUT=classic`. `Surface` filtre les copies redimensionnées par interpolation bilinéaire entière ; `scale.rs` réutilise deux lignes et une table de colonnes dans des bandes bornées, sans allocation. Les copies 1:1 restent exactes ; les mises à jour régionales incluent le voisinage du filtre et produisent les mêmes pixels qu’une copie complète. `Viewport` conserve les proportions de l'image, transforme les coordonnées d'entrée et rejette celles des marges. Les transformations et interactions sont exercées dans QEMU sur huit définitions jusqu’à 2160 × 3840 ; voir les [profils d’affichage](display.md). Un écran d'un autre format de pixels devra être converti par son pilote/adaptateur ; la rotation reste à développer.

Le pilote virtio-input compose un clavier et un pointeur absolu, chacun dans sa page DMA réservée. Le décodeur `AbsolutePointer` attend un rapport complet avant d'émettre `Touch { x, y, phase }` ; un rapport perdu ou invalide annule le geste. QEMU présente ainsi les clics de la souris à l'UI. Un pilote tactile physique devra produire le même contrat dans les coordonnées de la surface, y compris `Cancel` lors d'une perte de contact. Ni les vues, ni les permissions, ni les composants graphiques ne connaissent virtio, MT6763 ou Samsung.

`InputDevice::poll_sample` ajoute une enveloppe `InputSample` avec une heure
monotone optionnelle de collecte en microsecondes. Son défaut appelle `poll`
pour préserver les adaptateurs existants. VirtIO horodate le lot collecté sans
inventer l'heure des rapports individuels ; le BSP natif horodate ses lectures.
La file conserve cette observation, y compris l'annulation et le bouton
prioritaire. Le superviseur emploie l'heure de distribution si l'observation
manque ou est future. L'UI n'utilise l'observation que pour les gestes ; les
délais de sécurité restent dans l'horloge courante. Aucun accès matériel n'est
introduit dans l'UI. Le coût de la file est comptabilisé dans les
[contrats d'efficacité](performance-contracts.md).

Chaque file dispose de 64 descripteurs et réveille le superviseur par interruption. `InputDevice::enable_interrupts` raccorde les sources après l'initialisation du GIC ; `InputDevice::interrupt` acquitte le périphérique sans accéder au décodeur mutable. La plateforme fournit la base 48 : le transport QEMU numéro zéro correspond au SPI 16, auquel s'ajoutent les 32 interruptions privées ARM. Le [contrat de la carte virtuelle](https://github.com/qemu/qemu/blob/v10.2.1/hw/arm/virt.c) fixe ce routage. La [file d'entrée QEMU](https://github.com/qemu/qemu/blob/v10.2.1/hw/input/virtio-input.c) peut abandonner un rapport complet faute de descripteurs ; le réveil sur événement et la capacité supérieure réduisent cette perte sous rafale. Les tests rejouent les mouvements rapides suivis immédiatement d'appuis. Les autres plateformes doivent fournir leur propre routage vérifié.

Le plan mémoire est validé avant la MMU : RAM, fenêtre noyau, DMA et MMIO doivent respecter les bornes et ne pas se chevaucher. Les réservations DMA de la carte sont exclues du code applicatif. L'implémentation initiale accepte des fenêtres de 2 Mio sous 4 Gio et jusqu’à 32 Mio de pages noyau ; un appareil incompatible demande une extension explicite du mapper. Le plan réellement utilisé doit exclure les réservations du firmware, du modem et des autres coprocesseurs. Aucun résultat d'inventaire n'est transformé automatiquement en plan fiable.

Le mapper accepte désormais des bords MMIO/DMA exacts de 4 Kio, en conservant des blocs de 2 Mio pour les parties alignées. `Platform::FINE_TABLE_PAGES` borne les tables supplémentaires ; la capacité est vérifiée avant activation et reste nulle sur les plateformes qui n'en ont pas besoin. Les pages noyau conservent leurs permissions W^X et leurs gardes. Le profil de test QEMU `fine-mapping-selftest` vérifie aussi les fautes réelles avec ces petites pages.

`Platform::prepare_boot` valide le pointeur firmware avant les pilotes et la MMU ; `mapped_boot` permet de nettoyer la mémoire privée après activation des mappings, avant l'allocateur. `progress` assure une maintenance propre à l'appareil après du travail réel de la boucle principale. `fault` peut conserver un syndrome/PC/adresse numériques, sans messages ni données applicatives ; son implémentation doit rester bornée, sans allocation et fonctionner avec une initialisation partielle. Les implémentations par défaut n'ajoutent aucun accès matériel. Les sections et gardes du linker ARM64 sont partagées, tandis que chaque BSP garde ses adresses et sa fenêtre RAM.

`next_maintenance_us()` expose la prochaine échéance monotone du BSP, sans I/O
ni allocation. Après `progress`, le superviseur l'enregistre dans un emplacement
distinct de ceux du service, de la frame et de la présentation. Le minuteur ARM64
retient la plus proche de ces échéances et ne supprime que celles expirées ;
`None` annule uniquement la maintenance. Ce contrat coûte huit octets atomiques,
ne force aucun dessin et reste actif écran éteint. Le travail matériel demeure
dans `progress`, jamais dans l'interruption. Les transactions en cours gardent
leur propriétaire et leur délai maximal entre deux passages. Le contrôle QEMU
`scripts/smoke_device_deadline.py` vérifie le réveil réel, les quatre propriétaires
et l'annulation ; il ne constitue pas une mesure de performance matérielle.

`maintenance_failed()` signale séparément une défaillance terminale, sans I/O,
allocation ou libération de périphérique. Le parcours de qualification demande
alors immédiatement sa fermeture normale, au lieu d'attendre la phase planifiée
suivante. Il conserve le diagnostic négatif et ferme service, stockage et
affichage avant l'export public. Le test QEMU `--maintenance-failure` injecte
cette défaillance après les trois échanges : la fermeture a lieu avant la première
veille prévue, avec le renderer VirGL et un volume jetable. Le contrat ne change
ni les protections natives ni le comportement permanent d'un autre BSP.

`maintenance_pending()` signale un échange court déjà engagé : le superviseur
fait progresser son propriétaire avant de composer une nouvelle frame. Les
échéances matérielles restent absolues ; ce contrat n'autorise ni retry ni attente
en IRQ. L'adaptateur UI entretient les présentations et récupérations en cours,
y compris les fences et la consommation des événements GPU pendant l'échange ;
il diffère les dessins ordinaires et le téléversement initial des atlas.
Un BSP peut aussi différer un gros effacement CPU déjà ordonné pendant cet
échange : la couverture et les fences progressent, les plages privées restent
possédées et l'effacement intégral reste requis avant réutilisation. Le travail
différé ne crée pas de réveil graphique continu ; l'échange garde son échéance.
Une révocation ou une extinction couvre
immédiatement la dalle ; sans couverture physique, le dessin restrictif reste
prioritaire. L'invalidation et l'effacement existants précèdent toute remise en
lumière. Le suivi ajoute deux révisions de 64 bits par interface, sans surface
ni allocation. `smoke_runtime_lab.py --owned-store --charge-only
--maintenance-stress` exerce les réveils, l'absence de dessin pendant trois
échanges de six étapes bornés à 20 ms entre passages et la reprise des frames,
puis l'arrêt durable et son parcours d'échec sur un volume QEMU jetable.
L'option `--graphics virgl` exerce le même propriétaire avec le vrai renderer
GPU : aucun dessin pendant l'échange, progrès du présentateur conservé, puis
sortie noire observée par VNC local après fermeture. L'ancien adaptateur échoue
au contrôle de progrès ; le correctif le satisfait sans desserrer les 20 ms.

## Ajouter la tablette ou un futur Samsung A15

1. Identifier la référence exacte, la variante, le SoC, la révision, le contrat du chargeur et les périphériques réellement présents. Conserver les preuves et leurs limites dans `devices/<identifiant>/evidence/`. Le nom « Samsung A15 » seul n'est pas un identifiant matériel suffisant.
2. Créer un BSP à partir de `devices/_template/`, conservé en recherche, puis définir sa composition Rust et son script de liaison. Décrire les régions utilisables, réservations, entrée CPU, état de sécurité, méthode de démarrage des cœurs, horloges et accès console. Ne pas reprendre les adresses QEMU.
3. Réutiliser les pilotes correspondant réellement aux contrôleurs observés ; développer ceux qui manquent. Les éléments communs à un SoC pourront avoir leur module partagé, tandis que panneau, tactile, alimentation et brochage restent propres à la carte. La tablette observée ne possède pas une console PL011 : son pilote UART demande un travail séparé.
4. Enregistrer la fonctionnalité Cargo et les pilotes du BSP, puis son adaptateur hôte vérifié. La recette résout le manifeste `device.json` ; le noyau sélectionne sa source, son linker et son entrée à la compilation. Un module renseigné avec des valeurs supposées ne doit jamais être exposé comme cible démarrable. `platform-qemu` reste la cible supportée. La T40 dispose d'une composition expérimentale distincte, sans promotion du profil de recherche ; voir son [contrat de prévisualisation](../devices/mt6763-tablet/PORTING.md).
5. Vérifier le contrat mémoire et la console, puis interruptions/timer, surface d'affichage et entrées. Rejouer les essais EL0 et les permissions sur l'appareil, pas seulement sur l'émulateur. L'état de sécurité GICv3 et les réservations mémoire doivent correspondre au véritable firmware.
6. Raccorder chaque capteur ou radio à un service de confiance : vérifier les droits avant l'opération, borner les buffers et fermer les flux à la révocation/expiration. Un type de pilote ou une adresse MMIO ne constitue jamais une autorisation applicative.

Cette organisation permet de partager le noyau et les services entre appareils. Elle ne rend pas automatiquement les chargeurs, écrans, radios ou firmwares interchangeables. Les pilotes physiques, le démarrage vérifié et l'authentification restent des travaux propres aux futures cibles.

`Platform::status()` fournit des observations optionnelles de batterie et de date civile. Le support QEMU utilise un lecteur PL031 paramétré ; son absence de batterie reste explicite. Les échéances de sécurité conservent le minuteur monotone ARM. Le catalogue d’applications, les schémas publiés, les favoris, les widgets et les états de compte ne dépendent pas du fournisseur de ces observations.

## Mode de recharge sans interface

`gen_system::power::charging` définit une politique sans I/O de 40 octets au
maximum. Le BSP traduit le mode de démarrage réel en `BootMode`, fournit la
présence d'alimentation issue de sa télémétrie récente et conserve la totalité
des limites électriques. Le noyau n'interprète aucun registre ni tension.

À froid, `kernel::charge_only` entre avant l'UI, l'entropie, le stockage et les
applications, sans ouvrir le GPU. À chaud, il exige d'abord la fermeture durable
du service et le retrait GPU utilisés par le menu d'alimentation. Ce chemin
irréversible désactive l'ordonnanceur du service, noircit la surface seulement
après acquisition CPU et passe par `present_cover` pour effacer les surfaces
secondaires. Il n'alloue ni framebuffer supplémentaire ni file de travail.
Les échéances graphiques et de présentation sont désarmées ; celles du BSP
restent actives. Le timer garde sa cadence de repos existante de 32 Hz.

Un appui bref n'ouvre pas de session ; un appui maintenu demande un nouveau
démarrage. Une absence d'alimentation confirmée pendant 500 ms demande l'arrêt
PMIC, qui vérifie à nouveau le câble. Une reconnexion lors de cette dernière
vérification reprend la recharge sans réactiver l'ancienne UI. Après trois
secondes sans mesure exploitable, le noyau ferme le service matériel avec son
délai borné puis appelle le secours propre au BSP. Les défaillances de transport
restent terminales : aucune écriture incertaine n'est répétée.

`scripts/smoke_charge_only.py --gic 3` vérifie les transitions réelles du noyau
en QEMU, l'écran noir et les appels PSCI, avec une alimentation injectée dans
le BSP de test. Ses trois parcours ne prouvent pas la recharge physique d'un
appareil. Les BSP sans capacité explicite conservent leur comportement actuel.

## Référence PC x86-64

Le BSP `qemu-x86-64-uefi` est limité explicitement au processeur virtuel
QEMU/KVM, à q35, un cœur et512Mio. Il refuse un CPU physique avant ses premiers
accès matériels. Le chargeurUEFI Rust et `gen_boot::uefi::Handoff` établissent
la propriété de la mémoire avant `ExitBootServices`. La signature ML-DSA-65 du
noyau est contrôlée dans le chargeur ; la signaturePE de ce dernier et son
admission SecureBoot restent une preuve distincte.

Le contrat CPU conserve les mêmes propriétaires, ABI publique, effacements et
bornes que sur ARM. Les registres natifs, CPL3/GDT/TSS/IDT et la porte `int0x80`
appartiennent à `arch/x86_64`; les adressesPCI/DMA et la sélection de contrôleur
restent dans le BSP. Le statut des fautes utilisateur encode le vecteur x86
dans les32bits hauts et le code d'erreur matériel dans les32bits bas ; les
assertions de protection vérifient réellement ces valeurs, sans fabriquer un
ESR ARM. L'ISA de chaque ELF est admise explicitement par `Image::parse_for`.

Le GOP utilise un shadow CPU conservé et des présentations par régions ; aucun
piloteGPU natif n'est annoncé. Les transportsPCI ne publient un busmaster qu'une
fois leurs buffers réservés. Les capacités VirtIO sont négociées dans la borne
8..64descripteurs — notamment la file8 du RNG — et les notifications sont
contrôlées dans leur apertureBAR. Les identifiants de completion, les têtes en
vol et les dépassements de file sont contrôlés. Un reset non acquitté conserve
la réservationDMA en quarantaine. Ces protections logicielles ne sont pas une
IOMMU ; leur preuve virtuelle n'accorde aucune installation physique.

Voir [le portPC et ses limites](pc-bringup.md) pour l'inventaire, les pilotes
xHCI/BOT et82574L, les commandes de tests et les admissions manquantes.
