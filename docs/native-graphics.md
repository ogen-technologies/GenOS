# Cœur graphique et qualification des GPU

Le compositeur partagé fonctionne avec le pilote Rust VirGL de QEMU. Un GPU
physique nécessite encore un pilote et un chemin de présentation qualifiés pour
sa carte. L'inventaire ne sélectionne jamais un pilote à partir du nom commercial.

## Responsabilités

| Couche | Propriétaire | Contrat |
| --- | --- | --- |
| Scènes et matériaux | `gen_ui`, `gen_graphics` | Commandes bornées, caches de contenu et époque de sécurité |
| Cycle des images | `gen_graphics::device::Compositor` | Préparation, publication atomique, complétion et quarantaine |
| Surfaces | `gen_graphics::submission::FrameQueue` | Trois sorties, au plus deux images en vol, génération du périphérique et époque |
| Ressources | `gen_graphics::resources` | Dimensions, format, stride et budget vérifiés avant allocation |
| Encodage | `RenderDevice` | Protocole du GPU, sans publication pendant `prepare` |
| Affichage | `Presenter` | Publication et retrait ordonné du lecteur précédent, événements bornés |
| Matériel | HAL et `devices/<id>/` | Adresses, alimentation, IRQ, réservations et chemin vers la dalle |

Le pilote QEMU implémente les deux contrats avec un objet unique : le protocole
VirtIO porte le rendu et la sortie. Cela ne signifie pas qu'un GPU physique
pilote la dalle ; son implémentation devra relier ses buffers au contrôleur
d'affichage de la carte.

Une sortie est réutilisable seulement après fin du rendu, retrait du lecteur
scanout et remise de la complétion au propriétaire. Les événements désordonnés
ne libèrent pas prématurément les pixels ; une génération étrangère est rejetée.
Un rendu d'une époque révoquée peut aussi être retiré par `Discarded` si tous
ses accès ont cessé et si la file ne l'a jamais accepté comme sortie. La file
libère ce bail sans remettre une complétion visible à l'interface. Le pilote
reste responsable de l'effacement des contenus associés.
Le pilote peut exclure des sorties avec `RenderDevice::writable_outputs` : par
exemple, le firmware peut encore lire son image de démarrage avant la première
soumission. Ce masque pur ne libère aucune sortie ; `FrameQueue::reserve_in`
croise les exclusions physiques avec ses propres baux et sa limite de deux
images en vol. Le masque par défaut conserve le comportement QEMU. Un masque
invalide est refusé ; aucune allocation ni interrogation matérielle n'est ajoutée
au compositeur pour cette sélection.
Une erreur après publication incertaine met tout le compositeur en quarantaine.
Le chemin normal n'ajoute ni allocation par image, ni copie GPU→CPU, ni surface
plein écran. Le budget existant de 256 Mio est conservé.

### Chevauchement borné (GPU20)

L'interface peut enregistrer une scène CPU pendant le traitement de l'image
précédente. Un seul `PreparedScene` et l'arène existante suffisent ; les
métadonnées de cache sont validées uniquement après soumission réussie. Les
révisions d'entrée, contenu, publication, sécurité et profil rendent une
préparation obsolète. Une animation trop ancienne est recomposée. Les propriétés
et coûts sont détaillés dans les [contrats d'efficacité](performance-contracts.md#préparation-gpu-et-mouvements-horodatés-gpu20).

Le portage MT6763 conserve séparément le rendu terminé en attente de publication.
`renderable_mask` exclut les deux lecteurs de l'échange d'adresse et autorise
seulement une troisième sortie indépendante ; `writable_mask` conserve la règle
de publication sérialisée. Un seul runner GPU utilise l'arène native. Les deux
événements de fin d'image restent requis pour retirer l'ancien lecteur.
Les modèles vérifient le recouvrement avec des interruptions de révocation à
cinq étapes, puis l'effacement et la reprise sans complétion obsolète.
Ce changement est préparé hors ligne ; sa qualification physique reste distincte.

### Préparation commune des scènes

`gen_graphics::batch` parcourt les commandes empruntées sans les trier. Il
regroupe uniquement les dessins consécutifs de même pipeline et de même image,
dans la limite fournie par le pilote, et conserve chaque barrière `Begin` ou
`Blur`. Il centralise aussi le pixel blanc et les variantes de ressources des
trois profils. Le renderer VirGL utilise ce parcours ; le portage physique
consomme ainsi les mêmes scènes et instances compactes, sans langage UI parallèle.

Une préparation native doit valider **toute** la scène avant sa publication :
capacités, ressources, dimensions, atlas, absence de lecture/écriture de la
même surface et époque de sécurité. Le plan peut emprunter le catalogue et les
commandes ; le pilote reste propriétaire des mappings et de leur durée de vie.
La réussite de cette préparation sur l'hôte ne démontre pas que le GPU a exécuté
la scène. Voir l'[état du raccordement MT6763](../devices/mt6763-tablet/GPU.md#raccordement-des-scènes-ogen-au-moteur-natif).

## Sécurité, panne et énergie

### Contenu, révocation et présentation

Le journal d'audit ne pilote pas le retrait du lecteur d'écran. Le moniteur
`Policy` possède une révision distincte des contenus privés ; l'adaptateur du
noyau la combine avec l'époque de retrait des pixels du service, distincte de
l'annulation des opérations d'accès. Une
navigation, un déverrouillage réussi ou un accès autorisé/refusé peuvent enrichir
l'audit sans retirer les sorties GPU. Les changements de premier plan continuent
de révoquer les handles d'accès : conserver un aperçu dans le compositeur de
confiance ne redonne aucun droit à l'application suspendue.

Le verrouillage, la révocation administrative, la disparition d'un sujet,
l'expiration observée et les fautes avancent la révision privée. Un changement
de règle pendant une session ouverte reste conservativement révocatoire, même
s'il accorde un droit. Les règles restaurées sous verrou ne contiennent aucun
nouveau pixel privé ; le runtime ne publie le déverrouillage qu'après validation
complète de ses données authentifiées. Le compteur privé ne boucle pas : son
épuisement produit un état terminal distinct qui ferme les accès et interdit le
déverrouillage.

Cette séparation conserve les propriétaires asynchrones existants : le service
prépare les projections, l'UI compose dans la limite de deux images en vol et
le présentateur retire chaque lecteur selon ses fences. Pendant une transition
ordinaire, la dernière sortie acceptée reste visible jusqu'à sa remplaçante.
Une révocation passe toujours avant cadence et contre-pression ; seules les
complétions de la nouvelle époque peuvent ensuite autoriser l'éclairage.
Les effacements locaux à la fin d'une transition ou à la libération d'une scène
restent dans le flux ordonné. Aucune nouvelle surface, file ou copie de pixels
n'est ajoutée, et aucun travail de service ne passe dans le rendu.

Le moniteur utilise deux mots supplémentaires, soit 16 octets : révision privée
et prochaine expiration. L'observation du temps reste constante avant cette
échéance ; une échéance due parcourt au plus les 1 088 slots de règles et les
16 partages existants, sans allocation, dans le contexte service. Une échéance
annulée ou prolongée ne retire pas un contenu sans expiration effective. Les clés
de contenu CPU/GPU continuent de couvrir l'audit, les publications, la géométrie
et le profil ; ce changement ne fige donc pas les vues de permissions.

`scripts/smoke_graphics_visibility.py` compare les générations de présentation
sur un coffre QEMU jetable : déverrouillage réel, entrées/sorties applicatives,
saisies, applications ouvertes dans les rails, verrouillage et reprise. Il exige zéro retrait global pour les
actions ordinaires et un retrait pour le verrouillage, puis vérifie le scanout
vide et la suppression des tâches privées. Ce test mesure des décisions du
superviseur et des pixels QEMU, pas des FPS ni la dalle physique de la tablette.

La révocation est traitée avant la cadence et la contre-pression. VirGL demande
une sortie publique vide, invalide les caches privés, puis efface les surfaces
privées dans le flux ordonné avant la nouvelle image. Les anciennes commandes
et complétions ne peuvent pas autoriser l'éclairage dans la nouvelle époque.

Une panne demande immédiatement la fermeture de session au service, y compris
si elle est détectée pendant `refresh`. Le service ferme aussi la session de
développement sans coffre. Le GPU doit confirmer l'arrêt DMA ; à défaut, les
buffers restent réservés et aucun repli n'en reprend possession.

Après cet arrêt vérifié, QEMU utilise un présentateur VirtIO 2D asynchrone et le
framebuffer CPU existant. Il transfère, sélectionne et publie les pixels avec une
échéance de 500 ms. Une autre panne arrête la présentation et conserve le verrou.
Il n'y a ni deuxième périphérique d'affichage ni redémarrage GPU automatique.
L'échec initial de création du pilote reste un refus de démarrage graphique ; le
choix CPU préalable du lanceur reste distinct de cette récupération en session.

`Accepted` signifie retrait ordonné du lecteur précédent ; ce n'est pas un
horodatage de présentation physique. `Presented` permet un vrai retour de dalle.
VirGL annonce toujours `presentation_feedback=false`, donc les compteurs restent
des soumissions et des complétions, jamais des FPS physiques. L'éclairage GPU
attend une image acquittée de l'époque courante. Le BSP possède la restitution
électrique ; celle de la T40 a été exercée dans la campagne bornée, tandis que
sa veille/réveil et son énergie en fonctionnement prolongé restent à qualifier.

Le transfert final d'arrêt/redémarrage utilise `gen_hal::display::Drain` après
la fermeture durable des services. Le superviseur suspend le dessin et les
nouvelles actions, éteint le panneau puis attend le retrait confirmé du GPU.
Les pas de maintenance du présentateur continuent pendant cette fermeture ;
ils ne dépendent pas d'une nouvelle image UI. Le délai maximal de deux secondes
est indépendant du profil graphique. Un échec ou une horloge inversée refuse
le transfert matériel. Une sortie CPU connue n'initialise aucun GPU supplémentaire.

## Shaders de confiance

Le contrat `gen_graphics::shader` vérifie ABI, cible, révision, taille, entrée et
absence de mémoire de débordement implicite. Il est utilisé lors du chargement
des programmes TGSI intégrés. Les binaires Midgard et Bifrost ne sont pas
interchangeables, et une révision différente est refusée par défaut. Ces contrôles
structurels ne certifient ni l'ISA ni l'authenticité d'un binaire : celle-ci relève
de la chaîne de fabrication et du chargement de l'image système.

Le [compilateur Panfrost hors ligne](../tools/gpu-shaders/README.md) fixe Mesa
24.3.4 et les empreintes de sa source/adaptateur. Il produit les sept programmes
en instructions T860 ou G71 et compare deux compilations de chacun. Les sorties
restent marquées **non qualifiées et non chargeables** : les bindings, errata,
formats de couleur et pixels doivent encore être validés sur le produit réel.
Le portage MT6763 dispose séparément de diagnostics de shaders fixes : le
premier fragment a été exécuté et comparé sur G71, tandis que textures et
paramètres font l'objet d'une qualification distincte. Ces images temporaires
ne rendent pas les sept programmes du compositeur qualifiés ni chargeables en
production. Aucun compilateur Mesa ni pilote Android/Linux n'est lié au noyau.
Les six pipelines actuels sont vérifiés par `scripts/check_gpu_shaders.py`
sur Mesa logiciel hôte, puis exercés avec VirGL. Les applications continuent à
fournir les primitives UI validées ; elles n'obtiennent pas d'accès aux commandes,
shaders ou adresses GPU.

Références de protocole : [identité Mali et révisions](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/panfrost/panfrost_gpu.c),
[familles Panfrost](https://docs.mesa3d.org/drivers/panfrost.html) et
[présentation VirGL de QEMU](https://github.com/qemu/qemu/blob/v8.2.0/hw/display/virtio-gpu-virgl.c).

## Device Lab

La collecte en lecture seule distingue les annonces de l'OS installé, le DTB,
les dépendances électriques et les contrôleurs de dalle. Elle signale les
contradictions ; aucune de ces déclarations ne devient une identité native.

Le plan conserve douze étapes : identité, reset, IRQ, mémoire, dessin hors écran,
primitives, effets, présentation, récupération, sécurité, énergie et mesures.
`ready_batch` groupe les étapes compatibles dont les prérequis sont disponibles.
Il prépare un plan ; il n'exécute pas des tests matériels absents. Une étape sans
adaptateur enregistré reste `not-implemented`, une étape non exécutée ne devient
jamais `hardware_passed`. Le détail d'une carte reste dans son dossier.

```sh
python3 tools/device-lab/main.py graphics --bundle "$SAVED_SURVEY" --device "$DEVICE_ID"
python3 tools/device-lab/main.py graphics --dtb "$SAVED_DTB" --device "$DEVICE_ID" \
  --snapshot "$ORIGINAL_SNAPSHOT" --output "$NEW_PRIVATE_REPORT"
```

`--snapshot` appelle uniquement l'audit hors ligne enregistré de cette carte.
Il n'ouvre pas l'USB. Le rapport est créé en mode 0600, sans écrasement implicite.
Voir [la qualification GPU de la T40](../devices/mt6763-tablet/GPU.md).

Un présentateur peut effectuer sa récupération par étapes. Le superviseur
verrouille la session dès le signalement de la perte et conserve les baux
pendant la récupération. Le retour CPU dépend d'une preuve de retrait DMA,
d'effacement et d'un lecteur d'écran utilisable. Le présentateur peut demander
une échéance indépendante du rendu UI pour ces étapes et pour ses images en
vol.

## Validation

```sh
source scripts/env.sh
make verify-core
python3 tools/gpu-shaders/build.py
python3 scripts/check_gpu_shaders.py
python3 scripts/smoke_gpu_recovery.py --gic 2
python3 scripts/smoke_gpu_recovery.py --gic 3 --secure
python3 scripts/smoke_graphics.py --gic 3 --screen phone-qhd --graphics virgl --secure
python3 scripts/smoke_graphics_modes.py --gic 3
```

Le test de récupération observe la sortie EGL via un socket VNC Unix privé,
car `screendump` de QEMU 8.2 ne lit pas un scanout de texture GL. Il vérifie le
verrouillage, le repli CPU visible, le déverrouillage, l'écran noir et le réveil.
Ce dispositif de capture n'est activé que pour ce test, jamais pour mesurer les
performances. Les mesures natives, thermiques et de présentation sur la tablette
restent non effectuées ; aucun gain matériel n'est déduit des essais QEMU.
