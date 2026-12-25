# Présentation fenêtrée et futurs portages PC

## Proportions du bureau et référence QEMU

`layout::desktop` sélectionne les proportions avec le profil explicite
`Layout::Desktop`. La résolution native d'un téléphone ou d'une tablette ne
déclenche jamais ces adaptations. Le profil PC Full HD conserve 1920 × 1080
physiques, 1280 × 720 logiques et son échelle annoncée de 150 %.

Le header mesure 48 unités logiques, soit 72 pixels physiques sur ce profil,
et le dock 52 unités. Le catalogue utilise jusqu’à 960 unités et six icônes par
ligne ; sans catégorie, la hauteur de sa surface suit son contenu. Le logo du
header ouvre Supervision, qui partage les widgets à gauche et les contrôles à
droite ; un second clic la referme. Applications reste accessible dans le dock.
Le flou global de Supervision emprunte les deux fonds publics déjà retenus :
la motion de Controls pilote leur mélange et le voile, sans nouveau filtrage
pendant le geste. Le verre des cartes transmet la même source filtrée. CPU et
GPU utilisent le même peintre PC, y compris pendant une fermeture interrompue.
Le header garde son ancrage, son logo et son horloge. Sa partie droite s'étend
verticalement dans la surface des contrôles ; les favoris migrent depuis leurs
emplacements du header selon la même progression, sans doublon ni cible périmée.
Le clip de l'extension révèle la grille et le pied sans outils flottant hors du
panneau. Le pied regroupe les commandes de session, la luminosité et la confidentialité.
La colonne de widgets utilise jusqu'à 1 120 unités centrées dans la largeur
disponible et ses lignes sont plafonnées à
96 unités ; agrandir l’écran n’étire pas leur hauteur. Paramètres est une fenêtre
privilégiée avec navigation latérale et contenu borné dans son viewport.
Communication conserve une colonne centrée de 480 unités pour ses scènes
natives, ses onglets et ses sous-vues.
Les notifications et commandes système gardent des largeurs de lecture bornées.
Les nouvelles fenêtres démarrent centrées, au maximum à 800 × 600 unités, puis
respectent les contraintes de leur application et l'espace réellement disponible.
Une reprise conserve la géométrie choisie par l'utilisateur. La disponibilité
des commandes pendant l'ouverture vient de `desktop_window_interactive`, partagé
avec le chemin d'appui et publié dans le diagnostic `WINDOW_RECT` ; les tests
n'essaient pas d'activer une fenêtre encore en cours de révélation.
Les outils de sécurité gardent leurs coordonnées canoniques ; dessin et contacts
utilisent la même translation, tandis que le clavier visuel reste à son échelle et se centre au-dessus du dock.
La saisie physique ne l’ouvre pas ; la recherche héberge son bouton explicite à
côté de la fermeture. Les autres champs applicatifs conservent le bouton du header.
Le groupe heure/recherche possède une seule projection temporelle : la loupe
garde sa taille et son identité, les boutons attendent une largeur suffisante,
et Supervision développe réellement le champ sans déplacer ses widgets à vide.
Les formats compacts réservent l'espace de l'extension des contrôles ; la main
préférée ne retourne pas l'ordre du header PC.
Le profil PC compact ajuste aussi le schéma et le pavé numérique.

`./ogen-qemu pc` choisit KVM lorsque `/dev/kvm` est accessible et annonce le
repli TCG sinon. `--accel tcg` fixe l'émulation pour les comparaisons et
`--accel kvm` exige explicitement KVM. Ce choix accélère le CPU virtuel : le BSP
q35 conserve son présentateur GOP CPU et ne revendique pas un pilote GPU natif.
Le lanceur ne modifie ni permissions, ni modules du système hôte.

Lors d'une présentation plein écran ordinaire, le présentateur q35 compare
des blocs de 64 pixels avec sa VRAM linéaire exclusive avant de les transférer
par mots de 64 bits. Pour une région déjà comparée en RAM, il copie directement
les lignes concernées. Ces deux chemins réutilisent les tampons existants. Les formats GOP
nécessitant une conversion gardent leur chemin de référence. Les régions
validées, les marges et la barrière finale sont préservées. `present_cover`
transfère toujours intégralement l'image publique ou noire : l'optimisation
n'élude aucun effacement de sécurité. Cette lecture de VRAM est un contrat de
ce BSP virtuel, à requalifier avant réutilisation sur un autre matériel.

Sur le bureau, le compositeur CPU réutilise le tampon réservé aux feuilles
modales pour conserver les pixels logiques de la dernière composition. Le
desktop dessine ses propres panneaux depuis les fonds existants et cède ce
tampon en quittant ce mode. La comparaison exacte en RAM précède le filtre de
densité et l'accès à la VRAM. Des changements éloignés peuvent ainsi conserver
leurs régions distinctes jusqu'à GOP. Le premier affichage, un changement
d'époque de sécurité et les couvertures reconstruisent toute la surface. Le
verrouillage efface aussi cette référence privée.

Pour mesurer les transitions du panneau Applications en 21:9 sur un coffre
jetable, après compilation du profil `pc-wide` :

```sh
source scripts/env.sh
python3 scripts/smoke_pc_desktop.py --screen pc-ultrawide --accel kvm \
  --kernel target/boot/qemu-x86-64-uefi-default/normal/3440x1440-desktop/gen-kernel \
  --label pc-wide-applications --workload applications
```

Le scénario clique six fois sur le bouton du dock et vérifie chaque position
finale. Le rapport sépare dessin, mise à l'échelle et présentation. La durée
totale du scénario inclut les pauses de l'observateur. L'option
`--workload overview` exerce le centre de contrôle et `--gtk` ouvre la fenêtre
GTK en mode logiciel. L'option `--gtk-gl` exerce sa présentation OpenGL.
Comparer les noyaux avec la même interface QEMU, puis comparer séparément les
interfaces avec le même noyau.
Le lancement ordinaire
affiche le mode de la fenêtre et l'accélérateur CPU. Par défaut, il essaye un
contexte GTK OpenGL dans une fenêtre invisible et utilise `gtk-gl` avec un
renderer matériel reconnu, ou `gtk` si la sonde est indisponible. La sonde
utilise les bindings GTK 3 de Python quand ils sont installés. L'option
`--frontend gtk` force le présentateur logiciel, `--frontend gtk-gl` demande
OpenGL explicitement. Dans les deux cas, OGEN compose le bureau via GOP. Dans la
fenêtre GTK, la file VirtIO du volume système possède un thread QEMU dédié,
avec scrutation active désactivée. Le traitement d'une lecture peut ainsi
avancer pendant le rafraîchissement de la fenêtre.

Sur le bureau x86, le compositeur traite par groupes de pixels le verre, les
mélanges de couleurs et l'agrandissement bilinéaire. Le noyau utilise SSE2 avec
les mêmes poids et arrondis que le rendu portable. Les bords, les petites
tranches et les rapports d'échelle non spécialisés conservent leur chemin
générique. GOP copie directement les régions que le compositeur a déjà
comparées en RAM. La couverture de sécurité conserve sa copie intégrale.

Sur le chemin CPU du PC, trois images consécutives à 4 ms ou moins permettent
de viser jusqu'à 120 Hz dans la limite du profil sélectionné. Une image à 7 ms
ou plus ramène le plafond à 60 Hz. L'échéance du mouvement inclut le temps de
dessin et de transfert. Une image en retard laisse aux autres tâches au moins
un huitième du temps passé à la produire. L'économie d'énergie garde son plafond
de 30 Hz et le repos conserve ses échéances distinctes.

Les tests `gen-hal/x86_native` comparent les pixels, le découpage partiel et
les marges de lignes au chemin portable. Le scénario Desktop `pc_polish`
compare la composition partielle et intégrale pendant les transitions et le
verrouillage. Pour un comparatif QEMU, conserver le même accélérateur,
la même interface (GTK ou sans fenêtre), la même résolution et le même disque
jetable. Le rapport donne le temps CPU de tout le processus QEMU, le temps
mural et les soumissions de l'invité. GOP ne mesure pas le rafraîchissement
effectivement présenté par le moniteur.

Le comparatif ultralarge KVM utilise deux passages par version et six
transitions par passage. Sur le PC mesuré (GTK 3, GPU Intel), le temps
dessin + échelle + soumission par image passe de 31,31 à 12,49 ms pour le
centre de contrôle et de 5,13 à 2,36 ms pour Applications. Sur la durée des
gestes, le nombre de soumissions par seconde passe respectivement de 11,90
à 28,75 et de 27,41 à 55,13. Les mesures par passage, les bornes de latence,
le coût CPU hôte et les contrôles à présentateur identique sont dans
`artifacts/pc-uix/pc-latency-comparison.json`.

Le comparatif Full HD/Maximum antérieur est conservé dans
`artifacts/pc-uix/validation.json`, avec les images, empreintes des binaires et
rapports avant/après. La moyenne de présentation dans le scénario TCG passe
de 77 438 à 41 149 µs ; les soumissions passent de 8,37 à 11,78 par seconde.
Le CPU virtuel et le présentateur GOP restent limitants ; ces soumissions ne
mesurent pas les images physiques présentées. Les scénarios couvrent aussi
la réduction/reprise/fermeture, la veille noire et le réveil verrouillé.

La présentation est un choix explicite de l'hôte. `Platform::windowed_workspace`
reste explicite pour chaque BSP ; un port PC l'active après admission de
son affichage et de ses entrées. `UiState::set_window_mode(Mode::Windowed, now)`
sélectionne le même comportement dans les tests et le simulateur. Les commandes
de développement `ui windowed` et `ui immersive` permettent de l'exercer dans
QEMU après déverrouillage. La taille du framebuffer ne décide jamais du mode.

`gen_desktop::windows::Workspace` possède huit descripteurs publics au maximum,
leur géométrie, leur ordre, le défilement et le rectangle de restauration. Il
reste inférieur à 1 Kio et n'alloue pas. Un neuvième lancement est refusé
explicitement sans fermer une autre identité. Les scènes privées restent dans
le propriétaire de tâches existant : même instance, mêmes permissions, mêmes
projections, stockage et effacement. La géométrie n'accorde aucun accès.

Le lancement depuis Applications referme sa surcouche puis révèle la fenêtre
sur Accueil. Les déplacements prennent le titre dès le premier appui, y compris
pour une fenêtre inactive. Les huit bords et coins redimensionnent ; annuler ou
Échap restaure exactement le placement. Les ancrages gauche/droit/haut montrent
leur aperçu derrière la fenêtre ; la géométrie ancienne de l’aperçu et des
ombres fait partie des dommages. Une fenêtre peut déborder, en gardant le titre
saisissable et les zones système disponibles.

Les motions communes pilotent ouverture/reprise (180 ms), taille maximisée ou
restaurée (200 ms), réduction/fermeture (160 ms). Réduire garde la tâche et son
accès dans le dock ; son icône ne change pas de position lors d’une mise au
premier plan. Fermer conserve la dernière scène uniquement pour le fondu, puis
émet un seul `TaskIntent::Close` dans la voie de service existante. Une reprise
avant la fin retire cette fermeture. Un verrouillage révoque immédiatement les
scènes et les motions, sans attendre la fin d’un effet visuel. Les profils sans
animation appliquent la destination immédiatement. Les glyphes et cibles des
commandes proviennent de la même géométrie, avec un titre de 40 unités.

Les scènes historiques suivent `AppLayout::in_window` : leur contenu de 480
unités reste à son échelle native et se centre dans un slot plus large. Le
contenu vertical qui dépasse peut défiler. Les scènes OGSC/7 reçoivent une
véritable géométrie de contenu ; l'application réorganise ses contrôles avant
publication, avec les mêmes polices et matériaux.
Les ancres basses, les surfaces extensibles, le clavier et le Retour par main
préférée utilisent les primitives communes. Les pages de Paramètres sont peintes par l’hôte dans sa fenêtre. Les panneaux
privilégiés secondaires conservent leur admission système et ne deviennent pas
des scènes contrôlées par un ELF.

Les deux adaptateurs Canvas peignent directement les mêmes scènes dans les
rectangles et clips validés, dans l'ordre du propriétaire. Aucun framebuffer,
cache de pixels ou flou par fenêtre n'est ajouté. Le chemin mobile conserve ses
surfaces retenues et ses régions existantes ; le chemin CPU fenêtré recompose
jusqu’à seize régions lors des changements de contenu ou de géométrie et se rendort
au repos. Les tests instrumentés comptent zéro allocation et aucun flou
supplémentaire pendant douze déplacements avec rendu CPU et commandes GPU.
Ce sont des bornes de travail hôte, pas une mesure de FPS ou de consommation PC.

Une capture est liée à la requête de tâche actuelle ; une fermeture ou une
réouverture invalide l'ancienne capture. Un changement de structure retire les
cibles de contenu capturées. Un panneau système bloque les appuis des fenêtres
qu'il recouvre. Le verre public du shell emprunte les fonds publics et filtrés existants ;
les contenus applicatifs restent opaques. Les panneaux système privés
conservent leurs sources composées et caches de sécurité existants. Verrouillage et révocation retirent descripteurs,
captures, scènes et caches privés par le chemin central existant ; une ancienne
réponse ne peut pas rétablir une fenêtre après le retrait de son propriétaire.

La présentation n'implémente pas une ISA, un firmware ou un pilote matériel.
Le port x86-64/UEFI et ses admissions sont documentés dans le
[parcours PC](pc-bringup.md). Le Device Lab doit qualifier le matériel et le
démarrage réel avant toute déclaration de PC physique déployable.

Validation ciblée : `cargo test --offline --locked -p gen-desktop --test windows`
et `cargo test --offline --locked -p gen-ui --test desktop_windows --test
app_viewport --test recent_windows --test window_return`. Les scénarios couvrent
identités, ordre, bornes, capture/annulation, réduction/reprise, fermeture,
composition CPU/GPU, budget de commandes et retrait privé. Aucun coffre personnel
ni périphérique physique n'est utilisé.

`python3 scripts/smoke_ecosystem.py --gic 3` exerce aussi les vraies entrées
QEMU : lancement depuis Applications vers Accueil, déplacement,
redimensionnement, agrandissement/restauration, réduction/reprise dans la barre
et fermeture de Notes. Il vérifie le retrait des fenêtres au verrouillage et
le mode économie sur un volume jetable. Les rectangles viennent de la même
géométrie publique que le rendu et les appuis. La capture de réveil attend une
image réellement présentée, plutôt que le seul événement d'état émis avant le
rendu. Le résultat est `artifacts/ecosystem-gic3.json` ; ce parcours logiciel
RAMFB n'est ni une mesure GPU ni un essai de démarrage sur PC physique.


## Contrat responsive et propriétaires

L'ABI 5 ajoute `ViewportMetrics` et `AppEvent::ViewportChanged`, sans modifier
les scènes OGSC/1–6. OGSC/7 conserve 32 nœuds et 4 096 octets encodés. Le viewport
porte taille du contenu, insets, échelle, préférence typographique et révision.
`View::responsive` produit des coordonnées résolues ; le peintre n'effectue pas
de reflow, d'I/O ou d'allocation. Les contraintes du manifeste sont appliquées
aux bornes avant émission des métriques. Un maximum inférieur à la capacité du
bureau reste utilisable : le contenu est centré sans agrandissement artificiel.

Les demandes de viewport et de défilement sont fusionnées par fenêtre. Le
Background draine `take_viewport_request` et `take_scroll_request` après
admission de la tâche. Les réponses correspondent à la requête, la génération
de fenêtre et la dernière révision/position demandée. Une ancienne réponse ne
remplace pas une scène récente. Le service expose les mêmes métriques et
positions à chaque invocation par les syscalls 26 et 27.

`ScrollWindow` distingue l'offset demandé, la hauteur du document et la base de
la fenêtre de nœuds. Les coordonnées Y restent sur 16 bits relativement à cette
base ; les étendues sont vérifiées et plafonnées à `i32::MAX`. Les lignes
partiellement visibles et l'overscan restent possibles sans créer un document
entier dans la scène. Les appuis utilisent le même décalage que les pixels. Un
ACK pendant un glissement conserve la capture de déplacement et retire son
ancienne activation potentielle.

Une fenêtre par application reste la règle. `WindowId` ajoute une génération
non réutilisée ; le slot d'atlas reste stable malgré les changements d'ordre.
Huit présentations possèdent scènes, métriques et atlas privés, indépendamment
des quatre exécutables ELF résidents. Le mode mobile conserve un atlas actif
et quatre historiques natifs ; il ne retient pas un atlas dans chacune de ses
64 identités de tâches. Le bureau admet huit historiques de douze parents.
Leur effacement central reste obligatoire au verrouillage.

Tab/Shift+Tab parcourent les contrôles de la fenêtre active. Entrée/Espace
activent le contrôle sélectionné ; un champ sélectionné au clavier ne force
pas l'ouverture du clavier virtuel. Le repère utilise la géométrie partagée et
disparaît à la révocation. Les transitions projettent les mêmes styles et
horloges dans le slot, sans retourner les glyphes ou redimensionner les polices.

## Profils et comptabilité

`GEN_OS_DISPLAY_LAYOUT=desktop` admet explicitement les paysages de 800×600 à
1600×1000, en multiples de quatre. La référence est 1280×800. Les profils mobiles
restent inchangés. `windows::desktop_work_area` et `desktop_client_capacity` sont partagés par
la présentation et l'admission : à 1280×800, la capacité garantie du contenu
avec Retour est 1248×580 ; à 800×600, elle vaut 768×380.

Le profil PC réserve 32 Mio pour les pixels CPU et 8 Mio séparés pour les
propriétaires UI. Les six anciennes miniatures CPU ne pouvaient pas contenir
une source plein écran en paysage ; le profil PC utilise une source privée
composée entière à leur place. Frame, fonds, scratch de flou, source, lentille
et géométrie optique coûtent exactement :

| Géométrie logique | Octets CPU |
| --- | ---: |
| 800×600 | 9 995 776 |
| 1280×800 | 21 147 776 |
| 1600×1000 | 32 955 776 |

Les pixels ne résident pas dans la réservation du code noyau ou le tas
cryptographique. Scanout physique et mémoire GPU sont comptabilisés séparément.
Aucune définition 4K ni baisse implicite de qualité n’est admise par ces
chiffres. Le profil explicite ultralarge 3440×1440 dispose de sa réservation
distincte de 48 Mio, décrite dans [display.md](display.md). Le test hôte de huit scènes, textes, atlas et historiques pleins
compte 5 374 392 octets retenus au relevé, et 7 466 880 en réservant toute la
capacité de géométrie signée, sous les 8 Mio. Ces valeurs incluent la structure
UI (131 040 octets), son `Workspace` possédé sur le tas (25 504 octets) et les
boîtes des ressources privées. Ces boîtes sont créées à l'entrée des fenêtres,
jamais au dessin, et leur destruction efface leurs données. Ce placement évite
les copies de gros propriétaires sur la pile de construction ; les tests passent
sur la pile Rust par défaut. Les compteurs noyau vérifient séparément les autres
allocations de l'arène physique.

Les huit atlas utilisent les identités privées 40–47. Ils ne recouvrent pas
les alias de flou 18/19/23 et 34/35/39. Chaque remplacement attend le retrait
des lecteurs et efface le slot avant le nouvel upload. Les géométries signées
partagées gardent leur plafond global de 2 Mio.

Le plafond GPU reste de 8 192 commandes. Le préflight utilise le même peintre
et détecte une scène trop dense avant soumission. Le repli CPU utilise les
pixels logiques et la texture privée `SCENE` existants, puis le même
`FrameLease`, présentateur, fences et époque de sécurité. Il n'ajoute pas de
framebuffer par fenêtre et ne tronque pas le contenu. VirGL n'annonce ce repli
que si sa source a les mêmes dimensions que les pixels logiques. Les autres
backends doivent le qualifier avant d'admettre le bureau GPU. Les tests du
présentateur injecté prouvent Busy, époque et publication ordonnée ; ils ne
prouvent pas une présentation GPU sur matériel réel.

Le Store adapte sa pagination et sa carte à la taille disponible. La revue
affiche les surfaces déclarées seulement depuis le manifeste signé ; les
permissions restent toutes accessibles par une liste défilante, même à
800×600. Les commandes de retour suivent la main préférée et partagent leurs
cibles avec le dessin.

## Finition PC et validation du rendu partiel

La revue vidéo du 17 novembre couvre toute la séquence, en conservant seulement
les scènes publiques dans les captures de validation. Le relevé des défauts et
les preuves sont dans `artifacts/pc-polish/` ; le parcours natif est dans
`artifacts/pc-uix/pc-polish/`. Le scénario QEMU utilise un disque jetable, sans
réseau. Il vérifie les fenêtres, l’ancrage, les communications, Paramètres, la
recherche physique, le clavier visuel explicite, puis veille noire et réveil
verrouillé. Aucune mesure ne représente des FPS sur un écran physique.

Le test `pc_window_motion_snap_feedback_and_security_match_full_recomposition`
compare les images retenues aux recompositions intégrales à chaque pose,
sur Maximum, Équilibré et Low. Il couvre apparition/disparition d’un aperçu,
annulation, taille, réduction/reprise/fermeture, survol, échéance d’infobulle,
changement de fond et retrait privé. Les anciennes/nouvelles bornes et ombres
sont invalidées ; un changement de fond/profil impose une nouvelle image
complète. Les filtres sont retenus et ne sont pas recalculés par fenêtre.

`./ogen-qemu pc-wide --no-build` lance le profil 3440×1440 déjà compilé.
La recette `pc-ultrawide` utilise le même bureau et le même volume de
développement PC ; les tests emploient exclusivement un disque jetable.
Le panneau Applications est ancré à droite et ses entrées/sorties partagent
la translation du layout et les cibles de souris. Son horloge existante reste
bornée, réversible et supprimée au verrouillage.

Sur ce grand bureau, la capacité exposée aux exécutables reste limitée à
1600×1200 unités par le contrat signé existant (1600×740 disponibles sur ce
profil). La géométrie de l’OS reste 2292×960 : un cadre agrandi peut remplir
le bureau et centrer son contenu borné. L’admission du runtime et les requêtes
de viewport utilisent donc la même capacité, sans modifier le format des apps.
