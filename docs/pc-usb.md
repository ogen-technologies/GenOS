# USB natif du PC : propriétaire et qualification

Le pilote Rust de `kernel/src/drivers/pc/usb/` prend possession du contrôleur
xHCI après `ExitBootServices`. Il n'appelle aucun protocole USB ou bloc UEFI.
Le BSP sélectionne le contrôleur PCI, réserve les pages et fournit la géométrie
du pointeur ainsi que la politique du seul volume externe autorisé.

L'initialisation vérifie BAR, capacités, pages de 4 Kio, propriété BIOS/OS,
contexte 32/64 octets et topologie. Les anneaux commande, événements et transferts
possèdent leurs propres cycles. Une commande ou un TD seulement peut être en
cours par anneau producteur. Chaque réponse vérifie le pointeur exact du TRB,
le slot, l'endpoint, le code de complétion et la longueur avant copie.

Les responsabilités sont séparées : `protocol.rs` valide les descripteurs et
les contrats HID/BOT/SCSI sans dépendance au noyau ; `wire.rs` borne les TRB et
adresses ; `dma.rs` publie les données volatiles ; `controller.rs` possède le
contrôleur, ses modules énumèrent et exécutent les transferts ; `storage.rs`
porte le volume bloc et sa réservation exclusive. Le BSP et le pilote PCI
communs gardent les adresses, le mapping et la configuration MSI/MSI-X.

La réservation USB exclusive occupe `0x0e800000..0x0f800000` (16 Mio), sans
recouvrement avec GOP, VirtIO, tas ou mémoire applicative. L'allocateur interne
avance sans jamais recycler une page pendant l'époque du contrôleur. Les
transferts sont limités à 16 Kio, ne traversent pas une frontière DMA de 64 Kio
et copient uniquement entre les tranches validées du service et le scratch du
pilote. Les buffers des applications et la pile ne sont jamais donnés au matériel.
`HostPolicy` lie aussi bus/slot/fonction et VID/PID du contrôleur : le pilote
ne prend pas arbitrairement le premier contrôleur xHCI découvert.
Les 1023 scratchpads possibles coûtent au plus 4092 Kio dans cette réservation.
Seize slots, trois endpoints non contrôle par slot, 32 ports racine, huit ports
par hub et cinq niveaux de route sont les bornes actuelles. Le pilote n'alloue
pas pendant la collecte HID, le traitement des interruptions ou les IO répétées.

Le propriétaire du contrôleur utilise une prise exclusive sans attente. Un
poll d'entrée ne bloque pas si Background possède déjà une opération bloc.
Une interruption acquitte uniquement les registres publiés ; elle ne parcourt
pas l'anneau et n'emprunte pas le propriétaire mutable. La collecte normale
traite au plus 256 événements et conserve 32 entrées horodatées. Une saturation,
un rapport de souris invalide ou une déconnexion annule le geste ; aucun
relâchement synthétique ne peut valider un clic. Les positions physiques des
touches sont interprétées ensuite par la méthode de saisie existante.

## Volume externe explicitement désigné

`VolumePolicy` lie port racine, route des hubs, VID/PID, nombre exact de secteurs
et identité de 16 octets. Le pilote ne cherche jamais un disque système parmi
les contrôleurs internes SATA/NVMe. Les autres périphériques USB peuvent être
énumérés en lecture de descripteurs et commandes SCSI de découverte ; aucun de
leurs blocs n'est écrit ou monté en l'absence de correspondance exacte.

Le secteur brut 0 doit contenir exactement `OGENUSB-VOLUME01`, l'identité,
le nombre de secteurs en petit-boutiste, puis uniquement des zéros. Ce marqueur
sert à délimiter la cible ; il ne constitue ni une signature ni une admission
d'installation. Le BSP doit avoir déjà établi que le support est externe et
dédié. Les secteurs logiques exposés commencent au secteur brut 1 : le marqueur
n'est jamais accessible par l'API bloc. Une réservation d'instance et génération
empêche deux propriétaires simultanés ; un handle fautif n'est pas remonté.

BOT n'admet que le protocole `0x50`, la sous-classe SCSI transparente `0x06` et
LUN0. CBW/CSW ont leurs tailles exactes, un tag non réutilisé, une direction
validée et aucun résidu sur succès. READ/WRITE(10) ont des bornes vérifiées avant
émission. Seuls les blocs de 512 octets et capacités inférieures à 2 Tio sont
actuellement admis. `flush()` envoie réellement SYNCHRONIZE CACHE(10), sans
IMMED ; son absence ou un échec empêchent de monter/commettre le volume.

Un délai ou une réponse de transport ambiguë retire l'époque entière : retrait
du bus mastering, arrêt du contrôleur, refus des IO et quarantaine des pages.
Le pilote ne rejoue aucune écriture. Les payloads ne sont effacés qu'après
observation du contrôleur arrêté ; s'il n'arrête pas, les pages restent réservées.
Cette borne protège la réutilisation mémoire ; elle ne promet pas une IOMMU ni
le confinement d'un contrôleur malveillant. Un transfert déjà remis au matériel
peut avoir écrit avant la déconnexion ; le magasin supérieur ne doit pas valider
sa transaction après une erreur.

## Preuves et limites

`source scripts/env.sh` puis `python3 scripts/smoke_pc_usb.py` construit une
recette QEMU dédiée et utilise uniquement des fichiers temporaires. Le scénario
positif parcourt les anneaux en boucle, lit/écrit/flushe le volume désigné, exerce
un clavier et une souris boot à travers un hub USB2, puis retire le stockage
pendant un appui afin de vérifier annulation et retraite DMA. Le scénario négatif
doit laisser intégralement intact un disque non marqué. Un second stockage USB
non ciblé reste inchangé dans les deux cas. Les preuves série et le rapport
résident dans `artifacts/ecosystem-next/pc-usb-*` ; le rapport décrit uniquement
le profil effectivement exercé et conserve `physical_installation_admitted:false`.
Un parcours normal complet émet aussi `pc-proofs/pc-usb.json`, lié au BSP, aux
sources natives exactes de la provenance validée et au noyau figé. Les parcours
partiels, rejoués ou diagnostiques n'actualisent jamais ce statut de qualification.

Les contrats purs se vérifient aussi sans noyau :

```sh
source scripts/env.sh
rustc --edition=2024 --test kernel/src/drivers/pc/usb/protocol.rs -o /tmp/ogen-usb-protocol-test
/tmp/ogen-usb-protocol-test
rustc --edition=2024 --test kernel/src/drivers/pc/usb/wire.rs -o /tmp/ogen-usb-wire-test
/tmp/ogen-usb-wire-test
```

UAS, streams, isochrone, USB3 hubs, contrôleurs à encodage de vitesse PSI
spécifique, HID nécessitant un parser de rapports, bridges ou contrôleurs non
qualifiés restent indisponibles. Une nouvelle connexion sur une branche montée
ne déclenche pas de réénumération dans le chemin d'entrée : un changement de
hub retire conservativement l'époque ; sa reprise nécessite un redémarrage et
une admission explicite. Le profil QEMU n'installe rien sur un PC physique.

Le hub QEMU est configuré explicitement à quatre ports. Le descripteur du
hub virtuel par défaut à huit ports est refusé lorsque ses bitmaps sont tronqués ;
les hubs à huit ports avec un descripteur complet restent acceptés dans les tests
purs. Le test virtuel couvre le hub en Full Speed ; un Transaction Translator
High Speed et un contrôleur physique exigent encore leurs propres preuves.

Le runner propose aussi deux voies de diagnostic explicites : `--replay-bundle`
rejoue les EFI/noyau/signature figés avec leurs hashes, tandis que
`--debug-kernel` vérifie strictement l'ELF et crée une vraie signature et un
loader lié pour un binaire compilé pendant le travail parallèle. Cette seconde
voie conserve `source_provenance_valid:false` et `release_promotable:false`.
Leur recette VM, commande et hashes du firmware/variables sont archivés, leurs
rapports portent `debug_replay:true` et ne qualifient jamais le BSP courant.
Ces voies TEST ne modifient aucune admission de production ni `verify_image`.
La preuve de livraison reste le parcours normal avec provenance de build valide.

## Sources primaires

Les registres et contextes suivent [Intel xHCI1.2, mai2019, sections4–7](https://www.intel.com/content/dam/www/public/us/en/documents/technical-specifications/extensible-host-controler-interface-usb-xhci.pdf).
Les séquences de hubs suivent [USB2.0, chapitres9 et11](https://www.usb.org/document-library/usb-20-specification),
avec vérification des demandes et statuts dans [la documentation constructeur Renesas, section2](https://www.renesas.com/en/document/apn/sh7727-group-usb-host-module-application-note-advanced).
Les formats boot et SetProtocol suivent [USB HID1.11, annexesB/F](https://www.usb.org/sites/default/files/hid1_11.pdf).
Les enveloppes de stockage suivent [USB Mass Storage BOT1.0](https://www.usb.org/sites/default/files/usbmassbulk_10.pdf)
et les commandes de blocs [T10 SBC3, notamment SYNCHRONIZE CACHE(10)](https://t10.org/ftp/t10/document.05/05-344r0.pdf).
Le runner utilise [le QMP public de QEMU](https://www.qemu.org/docs/master/interop/qemu-qmp-ref.html).
Aucun backend de pilote tiers n'a été transplanté.
