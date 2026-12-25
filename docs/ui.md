# Expérience de Gen OS

En profil mobile ou tablette, l’accueil est une composition continue : en mode droitier, widgets à gauche, applications à droite et communication vers le haut. Le mode gaucher inverse les côtés et les gestes horizontaux, sans retourner les textes, les pictogrammes ou les claviers. Le déplacement réorganise l’heure, la recherche et les raccourcis dans l’espace disponible ; il ne fait plus défiler des pages entières. Hors verrouillage, le header transparent contient le logo, une petite heure, la batterie puis cinq emplacements de raccourcis. Le header passe à la date courte sur Applications et Supervision quand la grande date de l’accueil disparaît. Il retrouve l’heure dans les apps, avec un fondu et un décalage de huit unités pilotés par la navigation existante ; le centre de contrôle conserve sa grande heure et sa date. L’ordre initial des raccourcis est Wi-Fi, Appareil photo, Microphone, Localisation, Paramètres ; Bluetooth reste dans le panneau. Les vues utilisent le même compositeur Rust dans le noyau et dans le simulateur. Les références matérielles restent dans la HAL et la plateforme.

Le header utilise le logo Ogen fourni avec le projet, conservé sans modification dans `crates/ui/assets/brand/ogen-technologies.png`. Une version RGBA transparente de 28 × 28 pixels est précalculée pour cet emplacement et intégrée au binaire ; le noyau n'embarque ni décodeur PNG ni image source haute résolution. `brand.rs` assure son rendu avec le clipping et l'opacité du compositeur. Le layout commun du header fournit les mêmes rectangles au dessin, aux appuis et au départ du centre de contrôle. Les emplacements réservés, y compris pour le format horaire 12 h, empêchent les valeurs observées de déplacer les raccourcis.

Le réglage de main préférée inverse les espaces de navigation, leurs ancrages et les gestes de retour. Les formulaires de réglages et leurs choix conservent leur ordre de lecture ; sélectionner la main ne déplace donc pas le bouton sous le doigt. Le pavé numérique, les textes et les secrets ne sont jamais retournés.

## Bureau PC

Le profil explicite `Layout::Desktop` possède un seul bureau. Le glissement
horizontal ne change pas d’espace. Le header de 48 unités (72 pixels physiques en Full HD à 150 %) reste fixe : logo et
batterie à gauche, heure et recherche au centre, raccourcis existants à droite.
La recherche se développe dans ce header, avec sa portée locale conservée dans
le catalogue et la supervision. `layout::desktop::HeaderSearch` calcule une seule
pose pour l'heure, la loupe, le texte, le clavier et la fermeture. Dessin et
appuis reçoivent l'instant de la frame, sans reprendre l'heure de la présentation
précédente. Le champ de Supervision suit la motion de recherche, distincte de
celle du panneau. Le clavier et la fermeture apparaissent seulement quand leur
place est disponible ; ils restent à l'intérieur du champ, avec un texte borné
et des libellés tronqués proprement. Une fermeture interrompue repart de la pose
courante. Les infobulles dont la géométrie a changé sont retirées.
Le clavier physique prend la saisie sans
ouvrir le clavier visuel ; un bouton dans le champ, ou dans le header pour les
autres saisies applicatives, permet de l’afficher à la
demande, centré au-dessus du dock. La saisie sensible conserve l’ouverture
du clavier afin que la configuration et le déverrouillage restent utilisables
sans clavier physique. Le choix de main ne réordonne pas cette barre ;
les commandes Retour des contenus suivent toujours `layout::navigation`.

Le dock unique, haut de 52 unités et à 16 unités du bord, contient Supervision,
Contacts, Messages, les fenêtres ouvertes sans doublon, puis Applications. Il
s’adapte au nombre d’icônes (douze emplacements de 44 unités au maximum). Son ordre suit la création des fenêtres, jamais leur ordre de superposition.
Une fenêtre réduite conserve son point d’accès. Le changement de largeur se
répartit depuis le centre sur 180 ms ; une nouvelle icône apparaît après que
les destinations voisines lui ont laissé de la place. Contacts et Messages utilisent les
mêmes applications natives et contrats de données que sur mobile, montés en
fenêtres sur PC. Le téléphone ne fait pas partie de ce dock.

Applications ouvre une surcouche depuis son bouton du dock, refermable
avec Échap ou son bouton. Ouvrir une application retrouve le bureau et ferme
cette surcouche. Le panneau s’ancre à droite et glisse depuis ce bord (280 ms à l’ouverture,
220 ms au retour). La motion commune est réversible sans saut ; contenu et
cibles partagent la translation. Échap, son bouton et un appui sur le bureau
extérieur permettent de le refermer. Le choix Fondu conserve son alternative
sans déplacement ; les animations réduites appliquent la destination. Aucun
chronomètre par icône ni copie de pixels ne sont ajoutés. Le logo du header,
Supervision ou le glissement vers le bas ouvre les widgets à gauche et les contrôles à
droite, entre le header et le dock. Édition, piles, défilement, placements vides
et commandes de sécurité gardent leurs propriétaires existants. La hauteur
d’une cellule de widget PC est plafonnée à 96 unités indépendamment de sa
largeur. Leur colonne est centrée dans l'espace de gauche et bornée à 1 120
unités pour préserver la lecture sur les écrans ultralarges. Le fond public net se mélange progressivement à son flou retenu sur
tout le bureau pendant cette ouverture, avec le voile commun du centre de
contrôle. Cartes et panneau transmettent ce même fond filtré. La partie droite
du header se prolonge en une seule surface jusqu'aux outils : ses cinq icônes
descendent et s'écartent vers leurs emplacements favoris, sans copie résiduelle
dans le header. Les commandes du pied apparaissent dans l'extension au fur et
à mesure de sa croissance ; le clip empêche leur apparition hors de la surface.
Logo, batterie, heure et recherche restent fixes. Les favoris n'ajoutent pas
un second cadre ; la grille utilise des surbrillances locales, puis une rangée
commune regroupe verrouillage, notifications et alimentation avant la luminosité
et Confidentialité. Dessin, appuis et survol partagent les mêmes rectangles ; les
anciens raccourcis du header sont inactifs tant que le centre est ouvert.
Le dock conserve son matériau. Les deux peintres CPU/GPU partagent cette
composition, sans capture des fenêtres privées ni nouveau tampon plein écran.
Low conserve son repli sans flou et le contraste renforcé ses cartes opaques.

Paramètres est une fenêtre privilégiée peinte par l’hôte, avec une navigation
latérale et un contenu calculé dans son viewport. Ses 28 pages, formulaires,
requêtes asynchrones et panneaux de compte restent ceux du catalogue commun.
Sa largeur initiale est au plus 1 040 unités ; son minimum est 560 × 400. La
colonne latérale devient un rail compact sous 760 unités de largeur client.
Les appuis, les curseurs et le défilement empruntent les mêmes rectangles que le
dessin. Aucun ELF applicatif ne reçoit l’autorité de modifier ces réglages.

Le domaine `gen_desktop::windows` possède géométrie, ordre et placement ; l’UI
possède la capture et la file de viewport à dernière valeur. Les huit bords et
coins redimensionnent les fenêtres. Une fenêtre inactive prend la capture dès
le premier appui ; une annulation ou Échap restaure son placement antérieur.
Double-cliquer le titre agrandit/restaure ; déplacer un titre agrandi restaure
la taille sous le pointeur. Les bords gauche/droit et haut proposent un ancrage,
avec aperçu et admission des dimensions minimales de l’application. Le mouvement
peut déborder du bureau mais garde une portion saisissable du titre, pour les
deux mains. Le header et le dock restent des zones système prioritaires. Le titre de
fenêtre mesure 40 unités ; les commandes emploient les glyphes Réduire,
Agrandir/Restaurer et Fermer avec un survol local. L’aperçu d’ancrage est
derrière les fenêtres et son ancien rectangle est toujours endommagé.

Ouverture/reprise (180 ms), agrandissement/restauration (200 ms), réduction et
fermeture (160 ms) partagent les motions bornées existantes, sans copie de
scène ni bitmap par fenêtre. Réduire/fermer fige la scène visible et suspend
son travail SVG. Une fermeture se draine une seule fois dans la voie de
service après la dernière image ; reprendre la fenêtre annule cette fermeture.
Verrouillage et révocation continuent à retirer immédiatement les données.
Les animations réduites ou désactivées gardent leur chemin immédiat.

Le verre du shell réutilise les fonds public/net et filtré existants. Le
contenu des applications reste un canevas opaque lisible : il ne laisse
pas traverser un fond sans rapport avec son contenu. Les infobulles après
550 ms ont un seul propriétaire et une seule échéance, puis le rendu se rendort.

Les profils mobile et tablette conservent leur composition et leurs gestes.

## Composition adaptative du lanceur

`launcher_space::LauncherLayout` calcule une géométrie Q10 commune au dessin et aux appuis. Les conteneurs se transforment ; les glyphes et icônes gardent leurs proportions. La réduction des animations modifie le relâchement, jamais le suivi direct du doigt. Les listes d’applications/widgets conservent leur défilement vertical. Une annulation, une inversion et une réponse de service ne réinitialisent pas une trajectoire en cours.

Communication est un espace plein écran. La capsule basse centrée devient trois onglets (Contacts, Messages, Appels), l’heure et la recherche se rangent en haut, le contenu précédent s’écarte progressivement. Contacts, Messages et Téléphone montent leurs scènes natives dans cet espace : gérer le carnet et composer un message ne créent pas une seconde fenêtre. Les huit contacts locaux restent accessibles, avec favoris et fiche. Les brouillons et numéros préparés viennent des mêmes enregistrements que les apps ; préparer un destinataire ne déclenche ni appel ni envoi. Appels distingue numérotation, historique Tous/Manqués et répondeur vocal. L’absence actuelle de transport est une indisponibilité explicite, pas un historique prétendument vide. Refermer l’espace retrouve la vue qui le précédait, avec son dossier et son défilement, et suspend les tâches sans supprimer leurs brouillons. La fermeture de la recherche ne remonte pas dans l’arborescence des dossiers.

Les changements internes à Communication utilisent une transition commune de
220 ms au maximum : fondu et déplacement vertical de 12 unités au plus, sans
faire traverser tout l’écran au contenu. Le choix Fondu supprime ce déplacement ;
les animations désactivées ou réduites appliquent directement la destination.
Les onglets Appels et les filtres d’historique restent fixes. Le repère des trois onglets principaux suit les mêmes poids que le contenu ; titre et contenu accompagnent la capsule pendant son déploiement. Les fiches contacts réunissent les actions nommées Favori, Appeler et Message. Messagerie propose un aperçu du brouillon local ouvrable directement ; les états vides gardent une action explicite et ne simulent pas une conversation ou un service réseau. Une nouvelle
sélection pendant la transition reprend toutes les poses encore visibles,
y compris lors d’un retour immédiat. La dernière image est explicitement
planifiée, puis le rendu revient au repos.

Les projections arrivent via `Effect::Communication` et un identifiant de génération monotone, hors rendu. Une réponse obsolète ou reçue après fermeture/verrouillage ne restaure pas de données. La session temporaire sans disque utilise exclusivement son stockage volatil existant ; elle ne sert jamais de repli pour un coffre en erreur. Le stockage persistant garde ses contrôles de compte, de révocation et de transaction.

Le codec commun `app-contract::local_data` conserve OGBA v1/v2 en lecture. Contacts écrit v3 (identifiants stables et favoris, 73 octets supplémentaires, toujours dans 2 Kio). Une suppression ne recycle pas l’identifiant. Les autres apps écrivent toujours v2. Un ancien binaire limité à v2 ne peut pas relire un carnet v3 : une restauration logicielle doit respecter cette version de données. Aucun coffre existant n’est converti par les tests génériques.

Les caches bitmap des anciennes pages GPU ont été retirés : une page déjà aplatie ne peut pas se réorganiser. Le lanceur émet des commandes bornées réutilisant atlas, matériaux et fonds filtrés ; les caches privés des fenêtres gardent leur effacement. Aucun tampon plein écran supplémentaire, attente de service ou allocation répétitive n’est introduit dans les gestes/dessins. La recherche porte un contexte typé, sans ajout de fournisseur IA ni export de contacts.

Le bandeau global conserve l’ouverture du centre de contrôle depuis Communication. Sous ce bandeau, un glissement descendant dans un contenu non défilant peut refermer Communication ; une liste consomme d’abord son défilement jusqu’à sa limite puis transmet le déplacement restant. Clavier, sélection de texte et contrôles capturants gardent leur priorité. L’appui potentiel est annulé dès la capture du geste. Le contenu visuel reste possédé jusqu’à la fin d’une fermeture ordinaire ; verrouillage et révocation l’effacent immédiatement. Les messages temporaires du centre de contrôle occupent l’intervalle entre la grille et les outils et ne capturent que leur propre surface.

Aperçu isolé :

```sh
cargo run --locked --offline --release -p gen-simulator -- --launcher-demo --output artifacts/continuity-refactor/visuals/frame.ppm
python3 scripts/export_ui_preview.py artifacts/continuity-refactor/visuals
```

L’export produit `continuity-controls.gif`, `continuity-rail.gif`,
`continuity-communication.gif`, `continuity-search.gif` et
`continuity-gallery.png`. La galerie présente début, milieu, fin et inversion
pour chaque trajet. Heure, batterie, dossier, treize identités applicatives et
huit contacts sont des fixtures fixes documentées dans
`continuity-fixtures.json`. Les captures proviennent du renderer Rust ; aucune
image de démonstration n’entre dans le produit. Les PPM sont supprimés après
conversion. Sans Pillow, les images compressées restent disponibles, sans GIF.

Un export plus court couvre les gestes adaptatifs et les sous-vues Communication :

```sh
cargo run --locked --offline --release -p gen-simulator -- --flow-demo --output artifacts/uix-adaptive-flow/visuals/frame.ppm
python3 scripts/export_ui_preview.py artifacts/uix-adaptive-flow/visuals
```

Il utilise uniquement les fixtures locales : une et treize apps, glissements
aller/retour, carnet, brouillon, composition, numérotation et états de transport
indisponible. Les captures ne touchent ni un coffre personnel ni un périphérique.

La même commande exporte `adaptive-gallery.png` (accueil, contrôles,
Applications et Widgets en édition, Contacts, Téléphone, recherche de dossier,
préférences, paramètres, partage et variantes gaucher), `lock-gallery.png`
(schéma, PIN et phrase : début, milieu, fin, annulation) et
`lock-success-gallery.png`. Les données fixes de ces planches sont décrites
dans `adaptive-fixtures.json`. Les vues d’édition sont ouvertes par un vrai
maintien ; le succès synthétique respecte la soumission puis l’extraction du
secret avant de fournir l’acquittement du service.

Le centre de contrôle ne dessine qu’un logo, issu de la ressource originale,
qui rejoint son cadre de 64 unités. L’heure converge vers le centre ; la date
se place dessous, puis la batterie élargie. Les voies verticales s’ouvrent progressivement avant l’élargissement horizontal, sans croisement du logo, de l’heure ou de la batterie et sans détour vers le bord opposé. Les cinq favoris
occupent une rangée distincte dans une bande de verre commune. Les autres
commandes forment une grille de cinq ou quatre colonnes selon la largeur
nécessaire aux libellés et aux cibles. Cette grille possède son défilement ;
les outils inférieurs suivent la hauteur disponible. Les rangées visibles apparaissent par un léger décalage et un fondu liés au même geste, puis leurs libellés prennent place. Une inversion reprend exactement ces poses, sans temporisateur par icône. Le fond évolue sur toute la surface avec le cache public existant : aucun second panneau opaque ne balaie l’écran.
`ControlsLayout` fournit la géométrie commune à la composition et aux appuis.
Le logo agrandi utilise le sprite 84 × 84 existant pour le rendu CPU ; le
header garde ses pixels 28 × 28. La primitive commune distingue la taille du
sprite logiciel des coordonnées logiques 28 × 28 de la texture GPU. Le sprite
est emprunté, sans copie ni capacité mutable supplémentaire ; sa présence dans
le simulateur ajoute au plus 28 224 octets de données immuables, déjà incluses
dans les noyaux qui téléversent les ressources GPU.

Applications présente un catalogue repliable et des catégories à rangée circulaire. La rangée basse de favoris a été retirée ; ses anciens alias restent lisibles dans les préférences pour la compatibilité.
Le dossier actif constitue la portée de recherche : un résultat
est résolu par identité, puis le retour retrouve ce dossier et le texte.
`SearchLayout` interpole depuis la loupe réellement affichée en 240 ms ;
fermeture et réouverture reprennent la position atteinte. Un appui sur le
champ après retour redonne le focus au clavier sans effacer la requête.
Sur l’accueil, la commande fermée ne contient que la loupe : cercle de 104 unités
et glyphe de 39 unités, après un agrandissement supplémentaire de 20 % du cercle
et de 40 % du glyphe. Le diamètre est arrondi à une taille paire pour conserver
le centrage, et le glyphe au pixel le plus proche. Le dessin,
les appuis et l’ouverture du champ partagent cette géométrie ; les dimensions
compactes des espaces latéraux sont conservées. Dans les autres
espaces, le champ s’insère avant le titre et réserve progressivement sa place :
le titre, les onglets et le contenu descendent ensemble. Les limites de dessin,
d’appui, de recherche et d’autodéfilement viennent de ce même viewport.
Dans Applications et Widgets, ouvrir un champ vide conserve le contenu et son
défilement. Le filtrage commence au premier caractère non blanc ; effacer la
requête restitue la position parcourue avant le filtrage. Le champ, les résultats
et le contenu ont des zones tactiles distinctes. La loupe fermée est la première
action en haut du rail, au-dessus de l’heure, dans les deux modes de latéralité.

## Parcours disponibles

| Geste ou contrôle | Effet |
| --- | --- |
| F12 dans QEMU ou `ui power` dans la console | Verrouiller et noircir l’affichage ; un second appui réveille uniquement l’écran verrouillé |
| Cadenas, Entrée ou glissement vers le haut sur l’écran verrouillé | Réorganiser la vue vers la méthode configurée (schéma, phrase secrète ou PIN), ou demander explicitement la session temporaire sans disque |
| Geste vers le haut depuis les 44 unités logiques du bord inférieur d’une fenêtre, rapide, lent ou avec pause | Retour à la vue précédant cette activation, sans arrêter l’app |
| Appui sur une application ouverte sur l’accueil ou dans un rail | Reprendre la même instance et sa sous-vue ; mémoriser la vue actuelle pour le prochain retour |
| Glissement horizontal dans les apps ouvertes de l’accueil, vertical dans un rail | Faire défiler leur projection bornée, avec ancrage par identité |
| Appui long sur une application ouverte, puis Fermer | Arrêter cette instance et retirer son identité de la projection |
| Swipe gauche depuis l’accueil, sur une demi-largeur, en mode droitier | L’heure et la recherche se réduisent vers le rail gauche ; les applications entrent à droite ; les côtés s’inversent en mode gaucher |
| Swipe droit depuis l’accueil, en mode droitier | Transformation symétrique : widgets à gauche, rail à droite ; les côtés s’inversent en mode gaucher |
| Swipe inverse ou appui sur une zone libre du rail | Réorganiser la composition vers l’accueil, sans bouclage |
| Swipe haut depuis le quart inférieur de l’accueil ou la capsule Communication | Réorganiser toute la vue en espace Communication ; une liste réellement défilante conserve sa priorité |
| Glisser le header vers le bas | Les cinq raccourcis migrent vers leur rangée de favoris ; le contenu courant est poussé vers le bas |
| Toucher le fond du header ou un emplacement vide | Aucune ouverture ; seul un glissement vers le bas peut déplier le centre de contrôle |
| Panneau ouvert, appui prolongé de 450 ms sur une icône du panneau, puis déplacement | Déposer dans un des cinq emplacements de la rangée de favoris ; seule l'icône sous le doigt est dessinée pendant le déplacement |
| Déposer sur un favori occupé | Le favori remplacé retourne dans le panneau |
| Panneau ouvert, appui long immobile sur un raccourci épinglé | Le raccourci retourne dans la grille, sans activation de sa fonction |
| Panneau fermé, appui long sur un favori du header | Aucune modification ; glisser le header ouvre le panneau |
| Glisser vers le haut depuis le bloc supérieur ou les marges du panneau | Replier la surface vers le header ; la grille garde son propre défilement |
| Appui sur Rechercher | Ouvrir directement la recherche locale du contexte courant : accueil, dossier d’applications, widgets ou onglet Communication |
| Appui sur un groupe dans une catégorie | Ouvrir une surface de verre centrée avec pages horizontales |
| Retour dans un dossier, ou Échap hors recherche et hors édition | Remonter exactement d’un niveau ; la recherche reste accessible |
| Maintien de 450 ms sur une tuile ou le fond d’Applications/Widgets | Entrer en édition ; le relâchement initial n’active pas la tuile |
| « + » de la barre de titre, en édition uniquement | Créer une catégorie dans Applications ou choisir un widget dans Supervision |
| Ajouter dans un dossier une app déjà classée ailleurs | Déplacer son raccourci, en conservant son éventuel alias favori ; son emplacement actuel figure dans la liste |
| Appui sur un dossier ou une catégorie en édition | Renommer, déplacer le dossier ou le bloc de section, supprimer le dossier vide ou le séparateur |
| Appui sur une application de la bibliothèque en édition | Ouvrir son menu contextuel, ancré à l’icône effectivement touchée |
| Croix de fermeture du champ | Replier le champ vers la loupe et fermer le clavier, sans changer de dossier |
| Échap pendant la recherche | Masquer d’abord le clavier visible ; l’appui suivant ferme la recherche sans changer de dossier |
| Menu contextuel d’une application | Ouvrir, confidentialité, désinstaller si applicable ; le regroupement passe par un dépôt dans sa catégorie |
| Menu contextuel → Confidentialité | Ouvrir directement la fiche existante de cette app, y compris pour une app système ou sans accès demandé ; consulter ne modifie aucune autorisation |
| Dans le menu contextuel d’une application ouverte, glisser vers une action puis relâcher | Exécuter l’action choisie ; l’entrée en édition dans la bibliothèque consomme séparément son premier relâchement |
| Toucher hors du menu, sa croix ou Échap | Fermer le menu et retrouver la page, le défilement et la recherche précédents |
| Appui sur une application, hors édition | Ouvrir sa fenêtre native ; Paramètres reste une interface système de confiance |
| Appui sur un widget | Couleur, présentation, largeur ou retrait |
| Déplacement d’un widget en édition | Prévisualiser le réarrangement des voisins, puis enregistrer exactement cette disposition au dépôt |
| Bouton « − » d’un widget en édition | Retirer sa présence du bureau, sans effacer les données de son application |
| Terminé ou Retour en édition | Annuler d’abord un déplacement en cours, puis quitter l’édition ; les dépôts précédemment validés restent acquis |
| Swipe horizontal depuis le fond libre en édition | Terminer l’édition puis naviguer ; un objet déjà capturé conserve son déplacement jusqu’au dépôt ou à l’annulation |
| Swipe vertical dans les widgets | Faire défiler les rangées de la grille |
| Swipe vertical dans Applications | Défilement borné avec inertie courte ; quatre tuiles par ligne et séparateurs de catégories sur toute la largeur |
| Paramètres → Confidentialité | Liste alphabétique de toutes les applications du registre, avec défilement |
| Appui sur une application dans Confidentialité | Fiche de ses seuls accès déclarés ; un appui sur un accès ouvre les choix d’autorisation |
| Retour dans Confidentialité | Autorisation → fiche de l’app → liste → écran d’origine ; positions de défilement conservées |
| Retour depuis un panneau ou le journal | Retrouver son écran d’entrée et sa position de liste |
| Geste vers l’intérieur depuis le bord gauche (droitier) ou droit (gaucher) ; geste plus long depuis la zone voisine | Retour d’une vue enfant vers son parent, avec transition et annulation symétriques, sans fermer l’application |
| Swipe vertical dans les applications installées, les données, la bibliothèque de widgets ou le journal | Faire défiler les éléments, avec la même géométrie pour le dessin et les appuis |
| Maintenir une lettre accentuable du clavier pendant 380 ms | Choisir l'accent par glissement, puis relâcher pour saisir |
| Glisser sur la barre d'espace | Déplacer le curseur sans insérer d'espace |
| Double appui sur Majuscule | Verrouiller les majuscules ; un nouvel appui revient en minuscules |
| Clavier : `?123`, puis `#+=` | Chiffres et ponctuation, puis seconde page de symboles ; `ABC` retrouve les lettres |
| Replier le clavier, puis toucher le champ | Garder le texte et les résultats, puis reprendre la saisie |

La barre des tâches du lanceur exclut Téléphone, Contacts et Messagerie, déjà accessibles dans Communication. Ces tâches restent ouvertes et conservent leurs brouillons ; seul leur affichage est filtré.

L’accueil affiche une horloge centrée au format choisi, avec chiffres Lato Light précalculés et date au-dessus. Les applications vivantes occupent une barre centrée dont la largeur suit leur nombre : 88 unités pour une seule app, jusqu’à six colonnes. La première rangée remplit la largeur disponible avant de créer la seconde ; six apps restent donc sur une seule ligne. Sur le viewport logique de 480 unités, le conteneur atteint 448 unités avec 16 unités de marge de chaque côté. Les rangées partielles restent centrées. Les deux hauteurs (80 ou 152 unités) conservent 16 unités au-dessus de Communication. Le défilement horizontal rend accessibles les 64 identités sans les évincer, avec douze icônes complètes par page au maximum. La surface se contracte avec les poses des icônes après une fermeture ; elle accompagne l’ouverture de Communication et s’efface avant de croiser sa capsule. Les mêmes icônes deviennent une colonne alignée en bas des rails latéraux. Dans Applications, leur ordre vertical est l’inverse de l’ordre logique de la barre d’accueil ; dans les widgets, l’ordre est conservé. Cette présentation suit le contexte Applications même en mode gaucher, sans modifier les identités ni leur ordre de gestion. Les poses, appuis et ancrages de défilement partagent cette inversion ; un ancrage est conservé dans les limites du défilement, puis retrouvé au retour. Recherche reste tout en haut, au-dessus de l’heure, dans les deux modes de main.

Un glissement descendant démarré sur une icône rassemble les trois commandes de Communication au centre pendant leur fondu, puis révèle une croix dans le même rectangle. Le relâchement retient la visibilité et le survol courants, même après un geste très court ; dépôt et annulation inversent ce raccord sans saut. La capsule s’éclaire quand le doigt la survole. Seul un relâchement dans cette cible ferme l’identité capturée ; un dépôt ailleurs ou une annulation la ramène à sa place. Les voisins rejoignent leurs nouveaux emplacements. Un toucher rouvre l’app, un maintien garde le menu contextuel. L’axe horizontal appartient au défilement de la barre quand elle déborde ; un mouvement vertical ascendant garde la navigation vers Communication depuis chacune des deux rangées. Les poses de sortie ne conservent que des identités et rectangles publics ; verrouillage, révocation et changement de contexte interrompent la capture. Aucun bouton permanent de fermeture groupée ne subsiste sur l’accueil.

Les notifications temporaires de l’accueil réservent un espace au-dessus des deux barres, même quand aucune application n’est ouverte. Elles restent lisibles sans recouvrir les icônes ou intercepter leur prochain appui.

La capsule Communication donne accès à Contacts, Messages et Appels. Les icônes et actions individuelles sont circulaires ; les surfaces de verre regroupent le contenu. Les apps intégrées exécutent un frontend Rust EL0 via le SDK commun : numérotation, carnet de contacts local, fenêtre caméra et brouillon de message. Une fenêtre disponible ne signifie pas que le matériel est raccordé : appels, SMS et capture indiquent le refus d’accès ou le service manquant, sans simuler une réussite. Notes utilise le même éditeur privé et le même cycle de vie.

Les six apps natives utilisent le kit `gen-uix` : fond graphite commun indépendant de l’accueil, cartes neutres légèrement relevées, accent issu de l’identité de l’app, titres hiérarchisés, actions circulaires et champs adaptés. Téléphone présente un numéro centré et un pavé compact ; Contacts commence par le carnet trié puis ouvre l’éditeur ; Notes et Messagerie offrent des zones d’écriture extensibles ; Caméra sépare viseur, déclenchement et sélection d’objectif ; Atlas propose les deux niveaux de précision. Paramètres regroupe le profil, les réglages et la gestion des applications avec des états issus du modèle réel.

`views/application/` rend les mêmes nœuds dans une fenêtre et dans le montage Communication. `layout/application.rs` partage les ancrages entre affichage, appuis et évitement du clavier. Les contrôles restent à taille logique constante sur les écrans plus hauts ; seules les surfaces extensibles gagnent de la hauteur. Le champ téléphonique ouvre la couche numérique et filtre les caractères non admis ; l’éditeur conserve le curseur visible lors du retour visuel à la ligne. `Material::Window` peint un fond opaque graphite avec un dégradé vertical discret ; Paramètres, Confidentialité, Activité, Verrouillage et Appareil partagent ce rôle. Les cartes et champs héritent de cette surface sans rééchantillonner le wallpaper. Le clavier d’une fenêtre native utilise un fond neutre opaque, y compris dans le chemin GPU retenu. Les mêmes nœuds intégrés à Communication gardent le verre de leur hôte. Les panneaux superposés conservent la paire nette/filtrée de leur contenu selon le profil graphique. Aucun tampon, flou ou bitmap par app n’est ajouté ; les transitions gardent le même fond sous le header et les régions partielles. Les limites actuelles de saisie et de stockage sont détaillées dans [applications.md](applications.md).

Paramètres regroupe le compte facultatif OGEN Cloud, les permissions, les champs
publiés vers les widgets, l'affichage et le journal. Le mode initial reste local.
Le service de compte réalise l'inscription ou la connexion uniquement sur une
origine TLS configurée, avec challenge et preuve de possession de la clé de
profil ; le formulaire ne prétend pas envoyer un code email. Le fournisseur de
recherche externe reste indisponible. Le [portefeuille](key-portfolio-ui.md)
affiche métadonnées, empreintes et versions ; les confirmations de rotation et
révocation ne rendent jamais les clés ou jetons au renderer. Les contrats sont
détaillés dans [données, recherche et compte](data-contracts.md).

Confidentialité utilise le registre des applications, sans onglets ni sélection implicite d’une app de démonstration. Chaque fiche conserve le nom et le bundle de l’app. Les choix sont explicites : refus, utilisation unique, pendant l’utilisation ou toujours, avec une durée facultative pour le prochain accord. Le statut indique aussi les blocages effectifs, l’épuisement et l’expiration. Les coupures globales et le verrouillage sont regroupés dans « Protections système ». Les partages de champs et la désinstallation restent accessibles depuis la fiche lorsqu’ils s’appliquent.

## Déverrouillage par schéma

Après un schéma complet, le service reçoit immédiatement sa requête. Le tracé
est effacé avant la première image de vérification. Les neuf points publics,
indépendants de la sélection, convergent en 260 ms vers un anneau central ;
la même surface de verre se contracte autour du cadenas. L’anneau tourne
uniquement pendant l’attente réelle de la réponse. Un résultat rapide reprend
la pose courante, sans saut ni durée minimale imposée au calcul cryptographique.

L’acquittement de confiance remplace le cadenas par une coche turquoise en
160 ms, puis le voile public révèle l’accueil en 240 ms. Une réponse répétée
ne relance pas la transition. Un refus teinte les points en ambre et restaure
une grille vide en 320 ms, avec un message court. Les erreurs de longueur ne
soumettent aucune requête. La grille redevient interactive à la fin de son
retour, sous réserve du délai de nouvelle tentative du superviseur ; Retour
et le bouton d’alimentation restent accessibles pendant l’attente.

`state/device/authentication.rs` possède uniquement le résultat public et son
chronomètre `navigation::Motion`. `views/lock_screen/authentication.rs` réutilise
la géométrie canonique et les arcs entiers de `components::orbit`, également
utilisés par l’installation. Il n’existe ni capture de schéma, ni bitmap sortant,
ni flou supplémentaire. Les rendus après soumission sont identiques pour deux
tracés et deux longueurs différents. La veille, l’annulation et un transfert
vers la récupération d’installation ou une erreur de stockage retirent le
loader ; aucune échéance décorative ne subsiste après le résultat. Low et
animations réduites utilisent les mêmes décisions avec des poses immédiates
et un indicateur d’attente statique. Les délais de sécurité restent ceux du
superviseur, indépendamment du profil graphique.

L’aperçu ciblé utilise des résultats synthétiques après de vrais événements
de saisie et l’extraction du secret ; les captures commencent après soumission :

```sh
source scripts/env.sh
cargo run --release --offline --locked -p gen-simulator -- --lock-demo --output artifacts/lock-feedback/preview/frame.ppm
python3 scripts/export_ui_preview.py artifacts/lock-feedback/preview
```

L’export fournit `lock-checking.gif`, `lock-rejected.gif` et `lock-accepted.gif`,
ainsi que les paramètres fixes de la démonstration dans `lock-fixtures.json`.
`authentication_feedback` teste les réponses rapides, le refus, le délai de
nouvelle tentative, l’annulation, la veille, les trois profils, les allocations
CPU/GPU et le retour exact au repos. `scripts/smoke_first_run.py` vérifie aussi
un refus réel Gen-Cypher et un nouveau déverrouillage sur disque QEMU jetable.

## Fenêtres plein écran et marges natives

Les fenêtres couvrent `layout::CANVAS` de bord à bord. Les animations d’ouverture et de fermeture utilisent cette même surface complète ; le header et la barre du bas sont composés ensuite. La transformation des pages d’accueil conserve sa zone propre `tasks::LAUNCHER`, pour ne pas déplacer leurs éléments système.

`AppScene.chrome` définit la visibilité du header système et, séparément, de la barre de titre native de l’app. `AppLayout` calcule les marges et partage la géométrie entre dessin, appuis, clavier et aperçus. Une app n’ajoute pas elle-même le décalage du header. Le header reste interactif tant qu’il est visible ; son masquage libère la zone haute sans supprimer le geste système du bas. Lors d’une transition immersive, son fondu suit la géométrie réelle de la fenêtre, y compris après interruption. Le centre de contrôle et les dialogues de sécurité restent sous le contrôle de l’OS. Le contrat et l’exemple SDK sont décrits dans [applications.md](applications.md#surface-plein-écran-et-header-par-vue).

`cargo run --locked --offline --release -p gen-simulator -- --apps-demo --output artifacts/app-viewport/frame.ppm`, puis `python3 scripts/export_ui_preview.py artifacts/app-viewport`, exportent les apps natives et deux variantes de Notes : header superposé avec marge automatique et vue immersive. `cargo test --locked --offline -p gen-ui --test app_viewport -p gen-uix --test contract` vérifie les quatre combinaisons de barres, les ancrages, les appuis, la capture du centre de contrôle, le clavier et la compatibilité du codec.

## Édition, catégories et dossiers du lanceur

Pendant le swipe depuis l’accueil, l’heure sépare ses heures et minutes en deux
lignes droites dans le rail, sans tourner les glyphes. Le séparateur s’efface,
le suffixe AM/PM se place dessous. Le format horizontal reste commun au header,
au centre de contrôle et à Communication. Son ancrage retrouve exactement
l’interpolation d’origine, sans détour ni aller-retour. La loupe décrit un
grand raccord cubique : elle part vers le côté, puis remonte plus tôt vers sa
colonne. Sa progression géométrique ralentie en fin de parcours la fait passer
à hauteur de l’horloge avant 60 % du geste. Le croisement transitoire est admis ;
il ne déplace pas l’heure pour créer artificiellement une séparation.
Interruption, inversion et retour reprennent les mêmes positions, sans second
chronomètre ni nouveau cache.
Le fond et les effets du conteneur des apps vivantes disparaissent dans le
premier quart du déplacement ; les identités restent opaques dans leur trajet.
Le verre garde sa hauteur d’accueil (80 ou 152 unités), ancré en bas, au lieu
de prendre la hauteur du viewport des icônes qui deviennent une colonne.
À l’ouverture de la recherche, fond et icônes de cette barre s’effacent ensemble
avec la morphose du champ ; une fermeture ou inversion retrouve la pose courante.
Une nouvelle app lancée depuis Applications rejoint le rail après 500 ms,
sans différer sa tâche ni ses services. Une app déjà admise reste visible à
la reprise ; fermeture, échec ou verrouillage suppriment aussi son admission.

La section « Toutes les apps » montre au plus douze applications, en trois rangées de quatre. Son bouton de déploiement expose tout le catalogue et masque les catégories ; le repli les retrouve. Le titre reste fixe, le contenu défile dans le viewport disponible. Les cellules entrantes utilisent une transition commune de 220 ms, sans minuteur par icône.

Chaque catégorie possède un titre sans séparateur, puis une seule rangée de cinq colonnes. Au-delà de cinq entrées, le geste horizontal fait boucler les identités ; seules sept positions sont projetées pour couvrir les bords pendant le mouvement. Les répétitions ne créent ni raccourcis supplémentaires ni tâches. Le geste vertical conserve le défilement de la bibliothèque. Les deux mains utilisent les mêmes identités et une géométrie symétrique.

Au relâchement, la rangée poursuit son mouvement avec une décélération continue,
calculée depuis les échantillons tactiles récents. La vitesse est plafonnée à
1 800 unités logiques/s ; le prolongement ne dépasse ni 280 ms ni deux colonnes.
Ces bornes concernent l’inertie, pas la distance parcourue sous le doigt. La
continuation réserve jusqu’à 200 ms à la décélération puis 80 ms à l’alignement
sur la colonne la plus proche. Au repos, cinq icônes sont entières, aucun bord
ne coupe une icône. Deux chevrons sobres occupent les marges de douze unités,
sans couvrir les icônes ni les libellés. Ils apparaissent uniquement au-delà
de cinq entrées, hors édition ; un glissement peut partir de ces marges.
Un nouveau toucher fige la position affichée et consomme le simple appui
d’arrêt, puis aligne la rangée, sans ouvrir une application. Un nouveau
glissement reste immédiatement disponible sur les deux axes. Une pause de plus
de 100 ms, une annulation ou le verrouillage empêchent la relance inertielle ;
Low et mouvement réduit appliquent directement la position alignée.

Un maintien de 450 ms sur une tuile ou le fond ouvre l’édition. « + » puis « ✓ » forment une seule rangée centrée sur les deux blocs de titre Applications/Toutes les apps ; la confirmation conserve l’ancrage extérieur selon la main préférée. Le déploiement du catalogue, s’il est utile, occupe l’emplacement suivant vers l’intérieur. Les deux titres réservent exactement ces emplacements. Le « + » crée uniquement une catégorie ; il n’occupe aucune cellule. Le menu d’une catégorie permet de la nommer, de classer des applications existantes, de la déplacer ou de retirer sa séparation logique. Aucun menu ne crée manuellement de dossier.

Déposer une app près du centre d’une autre app de la même catégorie crée un groupe ; une app déposée sur un groupe de cette catégorie le rejoint dans sa capacité. Le catalogue global n’est jamais une source de regroupement. Le candidat est validé seulement au dépôt ; annulation, verrouillage et révision externe ne le sauvegardent pas. Un halo indique la cible. Hors édition, le groupe s’ouvre au centre dans une surface de verre, au-dessus de la bibliothèque conservée. Neuf entrées par page, deux pages maximum, suivent le doigt horizontalement et se stabilisent en 220 ms. Toucher l’extérieur ferme sans activer l’élément sous-jacent. Les anciens dossiers imbriqués restent lisibles et navigables.

```sh
cargo run --locked --offline -p gen-simulator -- --supervision-demo --output artifacts/launcher-supervision/preview/frame.ppm
python3 scripts/export_ui_preview.py artifacts/launcher-supervision/preview
```

Ce parcours synthétique exporte catalogue, groupes, édition, quatre mini-widgets, pile en mouvement et personnalisation. Les PPM temporaires sont supprimés après conversion.

Le déplacement prévisualise une organisation candidate sans modifier les préférences. Le dépôt valide exactement cette organisation une seule fois. Les voisins rejoignent leur nouvelle position en 180 ms ; une nouvelle cible repart de la pose affichée, avec une hystérésis de 12 unités. Le défilement automatique reste borné au contenu projeté et continue à réévaluer l’insertion lorsque de nouvelles lignes passent sous un doigt immobile, y compris entre les colonnes. Une annulation restaure la disposition et le défilement de début du geste si son contexte reste valide ; une révision externe invalide le candidat. Hors panneau de saisie ou menu, « Terminé », Retour ou Échap quittent l’édition. Un swipe horizontal depuis le fond libre termine l’édition puis navigue ; une recherche, un lancement ou un verrouillage la terminent aussi. Ces sorties annulent seulement le déplacement en cours et conservent les dépôts déjà validés.

`orbit::Tree` est indépendant du matériel, des vues, du clavier et des permissions. Il expose des opérations validées et des lectures immuables. Chaque app possède au plus une entrée dans toute l’arborescence, distincte de son éventuel alias favori. Chaque dossier possède exactement un parent et une identité monotone, jamais réaffectée après suppression. Les modifications refusent les cycles, références absentes, doublons, noms invisibles et dépassements avant de remplacer l’état courant. Les désinstallations retirent les entrées profondément imbriquées et leurs alias. Les menus, le centre de contrôle, le retour depuis une fenêtre et la reprise des applications ouvertes conservent le niveau du lanceur.

Les limites sont explicites : 64 applications, douze dossiers, douze enfants apps/dossiers par dossier, six niveaux de profondeur et huit catégories nommées au total. La racine peut projeter 84 références ; les six alias favoris historiques sont conservés uniquement pour la compatibilité. Les noms occupent au plus 32 octets UTF-8. Une catégorie commence une section jusqu’au marqueur suivant de son niveau : déplacer son en-tête déplace le bloc, la supprimer fusionne son contenu avec la section précédente. Elle n’ajoute ni niveau de navigation ni profondeur de dossier. Ces capacités sont bornées ; aucune allocation ni récursion n’est nécessaire pendant le rendu. Un dossier affiche au plus quatre miniatures et deux niveaux au maximum sont dessinés pendant une transition.

La sauvegarde OGDP/8 conserve l’organisation et la grille de contrôles d’OGDP/7 ; chaque widget ajoute sa hauteur et son appartenance à une pile. Le codec lit OGDP/1–7 et migre leurs deux colonnes vers quatre : une ancienne carte simple devient 2 × 2, une double 4 × 2, en conservant son identité, son champ et son style. Les références et géométries de piles sont validées avant de remplacer Desktop. Le contrat reste de 4 Kio, avec les mêmes buffers et réservation transactionnelle. Les préférences passent par Gen-Cypher lorsque le disque est provisionné et déverrouillé ; sinon elles restent en session. Cette édition ne crée aucun consentement. Un ancien noyau limité à OGDP/7 ne peut pas relire OGDP/8 : préserver une sauvegarde compatible avant un retour à cet ancien noyau.

Supervision conserve douze identités de widgets sur une grille de quatre colonnes et au plus 96 cases de géométrie. Les préréglages de l’éditeur sont 1 × 1 (mini carré), 2 × 1 (plat), 2 × 2 et 4 × 2 ; la poignée permet aussi 1 × 2 et 4 × 1. Quatre minis tiennent sur une ligne. Un widget peut partager son emplacement avec les autres membres de sa pile ; seule cette pile occupe l’empreinte. Le premier slot est le propriétaire canonique. Regrouper deux cartes conserve tous les champs ; redimensionner une pile applique le format à ses membres. L’éditeur permet de sortir le membre visible de la pile ou de le retirer.

Le déplacement capture le rectangle réellement touché, avant le flottement d’édition. L’ancrage de ce rectangle guide le réarrangement, son centre guide le regroupement. Les bords déclenchent un défilement borné, limité à 32 ms de progression par mise à jour. Le dépôt valide le candidat ; l’annulation retrouve le plan et le défilement initiaux. Les voisins se replacent en 180 ms. Le glissement horizontal d’une pile montre ses membres un à un, avec points de position et stabilisation de 220 ms. Son verre reste immobile et n’est dessiné qu’une fois ; seuls les contenus glissent dans son clip. Le glissement vertical conserve le défilement du tableau. Le `+` reste dans la barre de titre, à gauche de « Terminé ».

En édition, chaque bloc visible possède une poignée de 44 unités en bas à
droite. Son glissement redimensionne directement la surface, avec des formats
de une, deux ou quatre colonnes et une ou deux lignes. Les seuils ont une
hystérésis ; toute la pile partage la nouvelle géométrie. Le plan candidat
réserve d’abord le bloc édité, puis pousse ses voisins en conservant leurs
identités et l’ordre autant que possible. Une case vide distante reste une
destination effective. À forte densité, un rangement borné par bandes de deux
lignes conserve une place pour chaque bloc ; le bord est ajusté sur la case
valide la plus proche. Les limites existantes de douze widgets et 96 cases
restent inchangées. Deux lignes libres s’ouvrent progressivement pendant le
déplacement pour atteindre les zones encore vides. Position et taille des
voisins, dépôt et annulation partagent le même réarrangement de 180 ms. Un
passage sur le centre d’un voisin le pousse ; un maintien de 360 ms arme
explicitement l’empilement. Aucune préférence n’est écrite avant le dépôt.

Applications et Supervision partagent un flottement continu de période
960 ms, déphasé par identité, avec une entrée de 240 ms, amplitude maximale
de 3 unités horizontalement et 2 verticalement. Une ombre extérieure commune
accompagne ce mouvement, sans tampon ni flou supplémentaire. Il s’arrête pendant
un déplacement, à la sortie d’édition, sous couverture, en animations réduites
et avec le profil Low.

Validation ciblée :

```sh
source scripts/env.sh
cargo test --locked --offline -p gen-desktop -p gen-ui -p gen-runtime
python3 scripts/smoke_orbit.py --gic 2 --screen 480x800 --graphics ramfb
python3 scripts/smoke_orbit.py --gic 3 --screen 1440x3200 --graphics virgl
```

Le scénario QEMU utilise une session éphémère sans disque utilisateur et des événements tactiles/clavier réels : création depuis une app, sous-dossier, déplacement unique, renommage, retour au bord de la cible parent, centre de contrôle, lancement natif et retour au niveau d’origine. Les tests Rust couvrent aussi les capacités maximales, le budget GPU de deux niveaux denses, le verrouillage, l’annulation, les mouvements réduits, les troncatures de documents, la migration et le stockage chiffré de 4 Kio après redémarrage.

## Identités des applications OGEN

Les sept applications intégrées ont un dessin propre, reconnaissable par sa silhouette autant que par sa couleur. Leur conteneur est un cercle de verre plat, neutre et translucide, avec un contour discret. Il n’a ni cerclage métallique, ni biseau, ni ombre de relief, ni reflet décoratif. La couleur et les détails appartiennent au pictogramme. Les noms restent visibles dans la bibliothèque ; la couleur seule ne porte jamais l’identité.

| Application | Emblème | Accent |
| --- | --- | --- |
| Paramètres | Rouage ajouré à six dents | `#C6DAEF` |
| Atlas | Flèche orientée au nord, repère intérieur | `#86CAFF` |
| Appareil photo | Boîtier arrondi et objectif centré | `#B9A2FF` |
| Notes | Carnet à reliure et lignes de texte | `#FFD18E` |
| Téléphone | Combiné et arc de communication | `#88EDC0` |
| Contacts | Deux profils en contour | `#FFAFA5` |
| Messagerie | Bulle ouverte sur trois points | `#88E2EC` |

`app_icons::Identity` résout l’identité depuis l’`AppId` du registre. La palette intégrée est partagée avec les manifestes via `AppId::builtin_icon_color`. `Appearance` porte la pression et le contraste renforcé. Un point d’entrée commun dans `views/mod.rs` dessert les favoris, la bibliothèque, les miniatures de dossiers, l’éditeur, la recherche, les menus, les listes système, la confidentialité et les applications ouvertes. Les commandes de sécurité et les actions conservent leurs pictogrammes monochromes dans `icons.rs`.

Les sept dessins proviennent des SVG `settings`, `compass`, `camera`, `note`,
`call`, `people` et `message` de `assets/icons/system/`. La grille commune de
24 unités et le trait de 1,75 restent ceux des symboles système. `Identity`
associe l’application à son symbole préparé ; les anciens tracés,
dégradés et détails applicatifs dupliqués en Rust ont été retirés. L’accent
pastel appartient au trait, jamais au fond. La silhouette et la couleur sont
les mêmes dans la bibliothèque, la recherche, les dossiers, la confidentialité
et les raccourcis ; les actions reprennent la silhouette avec leur teinte
sémantique.

`app_icons/material.rs` conserve le cercle de verre plat. La vue fournit son
fond déjà filtré à `draw_on` ; le verre le réutilise sans nouveau flou ni texture
par icône. Les miniatures de moins de 32 unités gardent une teinte translucide.
Les dossiers utilisent le même matériau. Le contraste renforcé privilégie les
silhouettes blanches et le fond sombre ; l’état pressé réduit légèrement le
dessin sans déplacer sa zone tactile. Le rendu emprunte les masques CPU
immuables et l’atlas GPU existants via `icons::draw`, sans XML, allocation ou
animation autonome. Chaque application intégrée produit **un glyphe SVG et au
plus trois commandes de verre**, quelle que soit la définition ; le repli
générique reste borné à 96 commandes, et les SVG1 importés à 128 avec leur verre.
Les tests vérifient également que modifier le pictogramme ne recolore pas son
conteneur, dans les trois profils et en contraste renforcé.

Une app installée sans dessin système reçoit une constellation symétrique stable dérivée de son identifiant complet, avec l’accent RGB borné du manifeste. Ce motif est décoratif : des collisions visuelles sont possibles et il ne constitue aucune preuve d’authenticité. Aucun fichier, URL ou code graphique fourni par une app n’est exécuté pour dessiner son icône.

Pour contrôler la famille aux tailles 96, 32 et 18, ainsi que les vrais écrans et le contraste renforcé :

```sh
source scripts/env.sh
cargo run --locked --offline -p gen-simulator -- --icons-demo --output artifacts/app-icons/frame.ppm
python3 scripts/export_ui_preview.py artifacts/app-icons
cargo test --locked --offline -p gen-ui --test app_icons
```

L’export convertit les captures en PNG et supprime les PPM intermédiaires. Aucune capture de démonstration n’est embarquée dans le noyau.

## Transitions entre les vues système

Dans **Paramètres → Affichage et mouvement → Changement de vue**, l’utilisateur choisit **Glissement**, **Fondu** ou **Aucune**. Le réglage utilise les préférences locales existantes et leur sauvegarde chiffrée lorsqu’elle est disponible. La réduction des animations est prioritaire, sans effacer le style choisi. Les gestes du lanceur, les fenêtres d’applications et les panneaux conservent leurs cycles de vie respectifs.

Les vues Paramètres, Confidentialité et Activité partagent le même mécanisme de navigation. Dans Confidentialité, la liste mène à la fiche d’une app puis à une autorisation ; Protections système utilise aussi cette transition. L’entrée glisse de droite à gauche en 280 ms avec une décélération et un léger recul de la vue précédente. Le retour suit le sens inverse et retrouve le défilement précédent. Le header et l’indicateur système restent fixes. Les deux vues sont découpées pour que leurs contenus ne se superposent pas. Un retour demandé pendant le mouvement inverse sa progression depuis la position visible.

`state/back_gesture.rs` reconnaît aussi le retour natif. Depuis les 24 premières
unités logiques à gauche, un mouvement d'au moins 32 unités, en 300 ms maximum
et à au moins 300 unités/s, suffit. Un départ dans les 96 premières unités
accepte un mouvement plus long d'au moins 112 unités, sans imposer cette vitesse.
L'axe horizontal doit dominer le vertical d'un facteur deux. Le geste est actif
seulement si un parent existe ; il utilise le même retour et la même animation
inverse que le bouton, avec les préférences de mouvement réduit respectées.

Le header visible, le clavier et la zone système inférieure gardent leurs
priorités. Le contenu reçoit le début du toucher ; dès que le geste horizontal
est reconnu, son appui et son défilement sont annulés pour empêcher un clic
accidentel. Un mouvement vertical, une annulation, un retour trop court ou une
réponse qui change la vue ne peuvent déclencher une seconde action. Les scènes
EL0 annoncent leur parent via `ViewChrome::can_go_back` et reçoivent `AppEvent::Back` ;
le geste ne simule pas un bouton propre à l'app et ne quitte pas sa fenêtre.

`navigation::Spec` configure le style et une durée bornée à 120–600 ms. `UiState::navigate_with_transition` permet une configuration par navigation. `state/route.rs` conserve seulement les identifiants de routes et leurs positions ; `navigation::Style` produit la géométrie et les opacités communes au CPU et au GPU. Les vues sont rendues à partir de cette présentation explicite, sans modifier temporairement l’état interactif ni recopier les données privées de l’app.

Le CPU dessine les portions visibles sans nouveau tampon. Le GPU réutilise deux surfaces du lanceur déjà réservées, conserve leurs commandes rendues pendant le mouvement, puis efface ces surfaces à la fin ou à l’interruption. Une révision de sécurité reconstruit les vues ; le verrouillage, la révocation ou le changement de catalogue annulent la transition. Aucun flou supplémentaire n’est calculé. Les cibles en mouvement restent inactives au toucher et au clavier, sauf le retour clavier ; consulter une fiche ne modifie jamais un droit.

```sh
source scripts/env.sh
cargo run --locked --offline -p gen-simulator -- --navigation-demo --output artifacts/navigation/frame.ppm
python3 scripts/export_ui_preview.py artifacts/navigation
cargo test --locked --offline -p gen-ui --test navigation -p gen-desktop --test preferences
python3 scripts/smoke_privacy.py --gic 2 --graphics ramfb --screen 480x800
python3 scripts/smoke_privacy.py --gic 3 --graphics virgl --screen 1440x3200
```

## Architecture

| Couche | Responsabilité |
| --- | --- |
| `crates/desktop/src/catalog.rs` | Identifiants d'applications, contrôles et disponibilités |
| `crates/desktop/src/lib.rs` | Façade des préférences, mutations atomiques et révision de sauvegarde |
| `crates/desktop/src/orbit.rs`, `orbit/codec.rs` | Organisation de la bibliothèque, catégories et alias favoris : identités stables, mutations atomiques et codec borné |
| `crates/desktop/src/appearance.rs`, `controls.rs`, `preferences.rs` | Navigation, main préférée, style du verre et palette, placement des contrôles, préférences OGDP/11 et migration OGDP/1–10 |
| `crates/ui/src/materials.rs`, `theme.rs` | Matériaux neutres par rôle, contraste et garde-fous Gen-UIX |
| `crates/graphics/src/glass.rs`, `crates/ui/src/raster/glass.rs` | Contrat optique commun et rendu logiciel entier, indépendant du matériel |
| `kernel/src/drivers/shaders/glass.frag.tgsi` | Réfraction GPU sur le fond autorisé, sans tampon supplémentaire |
| `crates/ui/src/state/orbit.rs`, `layout/orbit.rs`, `views/orbit.rs` | Mode édition commun, navigation et actions des dossiers/catégories, saisie partagée et aperçus sans récursion |
| `crates/ui/src/library_layout.rs`, `state/library.rs`, `views/library.rs` | Projection commune des tuiles et séparateurs, appuis, candidat de déplacement, reflow et défilement automatique |
| `crates/desktop/src/widgets.rs` | Plan déclaratif GWP/3, piles et candidats de placement déterministes, validation de géométrie et application atomique |
| `crates/desktop/src/data.rs` | Schémas GDS/1, provenance, consentement et publications bornées |
| `crates/desktop/src/search.rs`, `account.rs` | Recherche locale, contrat de fournisseur, profil local/cloud et état de connexion |
| `crates/desktop/src/search/session.rs` | Session bornée, modes simple/assistant, identifiants de soumission et réponses typées |
| `crates/desktop/src/text.rs` | Éditeur UTF-8 borné, curseur et modifications atomiques sans allocation |
| `crates/ui/src/state.rs`, `state/` | Navigation, transitions, arbitrage des gestes et actions de présentation |
| `crates/ui/src/state/navigation.rs` | Historique borné des écrans et panneaux, restauration des positions et retrait des destinations supprimées |
| `crates/app-contract/src/scene/viewport.rs`, `crates/ui/src/layout/application.rs` | Options par vue, marges natives et géométrie commune du contenu plein écran |
| `crates/ui/src/navigation.rs`, `state/route.rs`, `views/navigation.rs` | Transitions configurables, progression réversible, présentation des routes et composition CPU/GPU |
| `crates/ui/src/state/app_menu.rs`, `layout/app_menu.rs`, `views/app_menu.rs` | Actions contextuelles transitoires, capture du maintien/glissement, placement partagé et rendu local |
| `crates/ui/src/state/search.rs`, `views/search.rs` | Focus intégré à l’accueil, suggestions ou réponse textuelle, sans fenêtre de recherche |
| `crates/ui/src/state/lists.rs`, `layout/list.rs`, `views/lists.rs` | État de défilement, géométrie partagée et lignes issues du registre |
| `crates/ui/src/state/store.rs` | Requêtes du magasin identifiées, chargement, consentement et rejet des réponses obsolètes |
| `crates/ui/src/state/keyboard.rs` | Adaptation du clavier physique à la vue active, capture modale et commandes d'édition |
| `crates/ui/src/keyboard/` | Méthode de saisie réutilisable : couches, majuscules, accents, maintien, curseur et géométrie tactile |
| `crates/ui/src/views/keyboard.rs` | Présentation du clavier, retours de frappe et variantes d'accessibilité |
| `crates/ui/src/keyboard/preview.rs` | Instantané visuel de la touche relâchée, opacité et échéance du fondu, indépendants de la capture |
| `crates/ui/src/state/pager.rs`, `scroll.rs`, `widgets.rs`, `launcher.rs` | Suivi des pages, inertie de bibliothèque et déploiement/repli/morphose du lanceur |
| `crates/ui/src/open_tasks.rs`, `state/open_tasks.rs`, `state/workspace.rs` | Projection empruntée des tâches vivantes, barre/rails, défilement et retour par identité |
| `crates/ui/src/composition.rs` | Paramètres normalisés de flou et d’opacité, indépendants des événements et des droits |
| `crates/ui/src/state/shade.rs` | Extension du centre de contrôle, suivi du doigt, seuils et animation de relâchement |
| `crates/ui/src/layout.rs` | Géométrie commune au dessin et aux zones interactives |
| `crates/ui/src/brand.rs`, `assets/brand/` | Logo fourni, source originale, sprite de header et empreintes de génération |
| `crates/ui/src/app_icons/` | Identités applicatives OGEN, géométrie vectorielle bornée, silhouettes et variantes compactes/accessibles |
| `crates/ui/src/views/header.rs`, `views/launcher_composition.rs`, `search_layout.rs` | Composition du statut et géométrie partagée du bouton/champ de recherche |
| `crates/ui/src/views/` | Lanceur, widgets, paramètres, centre de contrôle, recherche et panneaux |
| `crates/ui/src/state/privacy.rs` | Navigation par `AppId`, ordre du registre et défilement indépendant des listes |
| `crates/ui/src/layout/privacy.rs`, `views/privacy.rs` | Géométrie commune et présentation des applications, autorisations et protections système |
| `crates/ui/src/security_views.rs`, `view_model.rs` | Journal, préférences visuelles et statuts de sécurité en lecture seule |
| `crates/ui/src/components.rs`, `theme.rs` | Surfaces, boutons circulaires, texte borné, couleurs et rythme |
| `crates/ui/src/raster.rs`, `effects.rs`, `icons.rs`, `typography.rs` | Rendu entier, glyphes, tracés originaux, flou et clipping |
| `kernel/src/interface.rs` | Événements HAL, application des actions de sécurité et demande d'exécution EL0 |

Ces bibliothèques sont `no_std`. Les gestes et la composition n’allouent pas par image ; la première scène d’une tâche utilise une allocation bornée, réutilisée jusqu’à sa fermeture. Les bibliothèques desktop/UI interdisent `unsafe`. `UiState` possède la présentation et un modèle `Desktop` distinct pour ses préférences. Les collections, le compte, la luminosité et la requête ne sont pas modifiables par référence publique : les mutations passent par des méthodes validées et la notification du rendu. Les vues reçoivent seulement une référence partagée à `Shell`, qui masque le stockage brut des publications.

`Action` représente une interaction ; `Effect` représente une demande adressée au superviseur. Les actions de présentation sont consommées dans l'UI. Le noyau traite exhaustivement les effets : ajouter une variante impose un traitement à la compilation. Les changements de permission et de publication passent par cet adaptateur de confiance EL1. Aucun geste ou effet visuel ne peut accorder directement un droit à une application EL0.

L’historique conserve au maximum douze destinations, identifiées par écran, panneau, `AppId` et position ; il ne copie ni texte saisi ni contenu applicatif. Le centre de contrôle recouvre la vue active puis la restitue. Une nouvelle scène native actualise seulement l’app encore ouverte, éventuellement sous ce panneau ; elle ne force pas un changement d’écran. Les réponses du magasin portent un identifiant de requête de bout en bout, afin qu’une ancienne sélection ne remplace pas la sélection actuelle ou ne rouvre un panneau fermé. Les opérations en cours désactivent les actions de consentement et d’installation. Le service recontrôle ses files sous protection IRQ avant de se mettre en veille, pour ne pas perdre une requête arrivée entre la dernière lecture et l’endormissement.

Le retour gestuel natif est arbitré par `state/back_gesture.rs` avant les
contrôles de contenu. Son propriétaire est l’identité de route, indépendamment
de la révision de dessin. Pour les vues OGSC/5, `state/native_routes.rs` retient
12 parents déclaratifs par app, sur quatre apps au maximum ; ces scènes privées
sont distinctes de l’historique de destinations ci-dessus et sont effacées à la
révocation. Le même `navigation::Motion` dessine le suivi du doigt et sa fin ou
son annulation, sans bitmap ni allocation répétée. Les anciennes scènes gardent
un événement `Back` fonctionnel, sans faux aperçu.

Le consentement d’une action utilise `layout/action_center.rs` pour le dessin et
les touches, avec verre commun, apparition de 160 ms, défilement borné des
arguments/droits et capture exclusive. L’app appelante reste visible et au
premier plan. Confirmer ne peut produire qu’un seul effet pendant l’opération.
La révocation conserve la vue administrative et retire ses données privées
avant la réponse du service ; le verrouillage efface aussi cette présentation.
Le protocole et la persistance sont décrits dans [Applications](applications.md).

Les listes rendent seulement les lignes visibles et utilisent des données du registre : nom, couleur, identité et origine des champs. Le journal permet de consulter toutes les décisions encore conservées, avec les identités réelles des applications. Les noms longs sont bornés ; la bibliothèque d’apps utilise deux lignes centrées avec ellipse finale. Chaque nœud d’une scène native possède son propre clipping. Une notification partage exactement sa surface dessinée et sa zone de capture tactile ; elle ne transmet aucun appui au contrôle recouvert. Son remplacement ne change pas la révision des pages ou du fond : seul le chrome est redessiné. À l'expiration, le renderer restaure la région couverte ; les chemins régionaux applicatifs ne peuvent ignorer cette modification du chrome. Les sources GPU admises et le flou conservent leurs clés complètes. Le verrouillage efface toujours la notification.

Le menu d’application est une surface transitoire de 304 unités logiques, avec des lignes tactiles de 56 unités. Il s’ancre à l’icône effectivement touchée, se place au-dessous ou au-dessus selon l’espace et reste dans les marges de l’écran. L’apparition combine un fondu de 180 ms et un déplacement local de 8 unités ; le mode animations réduites est immédiat. Le lanceur reste immobile et légèrement atténué. Une version floutée de la scène réelle est calculée à l’ouverture puis réutilisée dans le menu uniquement ; le reste de la page reste net. Sur GPU, les textures SCENE et MODAL existantes conservent ces deux versions. Sur CPU, la réserve historique des miniatures conserve la version nette et le cache modal reçoit le flou. Cette propriété est exclusive, les copies sont effacées à la sortie et aucune réservation mémoire supplémentaire n’est nécessaire. Les gestes et le clavier sont capturés ; aucun appui extérieur ne traverse vers un raccourci système. Les flèches/Tab sélectionnent une action et Entrée valide uniquement une sélection explicite. Le menu ne devient jamais une destination de retour. Ouvrir réutilise le cycle de vie applicatif et l’icône source ; autorisations ouvre la fiche existante ; désinstaller est réservé aux apps installées avec stockage sécurisé disponible et mène toujours à une confirmation. Le registre décide des actions disponibles, jamais la vue graphique.

`Effect::AppRule` porte l’`AppId`, la ressource, le mode et la durée. Le service résout et valide l’identité dans le registre avant de modifier la politique ; consulter une fiche ne modifie ni l’app au premier plan ni la sélection de la console. Une révision du registre annule les captures tactiles, recalcule l’ordre et ferme la fiche d’une app supprimée. Le dessin est limité aux lignes visibles et les tableaux restent bornés à la capacité du registre, sans allocation. Les raccourcis physiques `1`, `2`, `3`, `D` sont limités à la fiche d’une autorisation ; ils ne s’appliquent pas à une sélection cachée. Les dialogues capturent ces raccourcis.

```mermaid
flowchart LR
    Driver[Pilote clavier et pointeur] --> Viewport[Coordonnées logiques HAL]
    Viewport --> Gestures[Gestes et navigation]
    Gestures --> Desktop[Bibliothèque, alias favoris et plan des widgets]
    Gestures --> Adapter[Actions de confiance EL1]
    Adapter --> Shell[Permissions et publications]
    App[Application EL0] --> SVC[Syscalls avec identité noyau]
    SVC --> Shell
    Shell --> Views[Vues en lecture seule]
    Desktop --> Views
    Views --> Renderer[Compositeur et caches]
    Renderer --> Surface[Surface HAL]
```

## Fluidité et coût

Les réponses applicatives sont acceptées indépendamment de leur invalidation
visuelle. Une scène identique conserve la révision de composition ; une ressource
SVG remplacée invalide néanmoins immédiatement les anciennes images. Une
modification de contenu local produit une région conservatrice sur CPU. Le
compositeur redessine tous les nœuds qui intersectent cette région, dans leur
ordre initial, ce qui préserve les superpositions et efface l'ancien texte.
Clavier, transitions, chrome changeant et sécurité conservent les replis complets.

Les mesures typographiques des nœuds actifs sont préparées à l'admission d'une
scène ou à l'édition d'un champ, puis empruntées par le dessin et le placement
du curseur. Elles conservent les avances fractionnaires et les limites UTF-8,
sans pixels ni seconde copie du texte. Les aperçus d'autres scènes et les
réponses applicatives décalées par rapport à la saisie locale utilisent le
chemin portable lorsque leurs mesures ne correspondent pas. Le décalage du
contenu devant le clavier est calculé une seule fois par dessin et hit-test.

Une application GPU stabilisée possède temporairement la surface `SCENE`
existante. Deux présentations consécutives identiques admettent sa mise en
cache ; les contenus changeant continuellement gardent le chemin direct pour
éviter une passe et une copie supplémentaires par image. Le clavier et le
chrome sont composés séparément. La clé couvre les révisions du contenu,
les ressources, le contexte graphique, le focus, le curseur, les appuis et
la géométrie du clavier. Les autres propriétaires retirent cette source avant
de réutiliser `SCENE`. Seule une soumission acceptée valide ces métadonnées.

Les fenêtres natives et Paramètres s’ouvrent depuis leur icône avec une
transition de 320 ms. Chaque tâche conserve son parent de lancement, le
dossier, le défilement et l’origine visuelle. `Action::Launch` ouvre depuis le
raccourci courant ; `Action::ResumeTask` reprend l’instance et son parent
existant. Une reprise depuis l’accueil ne transforme donc pas un lancement
depuis Applications en retour vers l’accueil. Paramètres conserve également
sa route interne, par exemple Confidentialité.

`composition::WindowPresentation` projette une seule pose pour la surface,
son ombre et l’icône publique. Le contenu reste opaque jusqu’à 65 % de la
réduction géométrique, puis un court fondu croisé donne le relais à l’icône.
À 80 %, le contenu et son ombre ont entièrement disparu et l’icône est visible
à pleine opacité ; elle poursuit seule le mouvement jusqu’à son emplacement
final. Les opacités complémentaires partagent une unique courbe douce, sans
image vide entre la fenêtre et l’icône ni nouveau minuteur. Le dessin
ne rééchantillonne plus la surface privée une fois son opacité nulle. L’icône
reste circulaire, centrée et dans le budget de taille commun, y compris vers
la capsule Communication. L’ouverture parcourt cette même présentation en
sens inverse. Le suivi du doigt, le relâchement et l’annulation dérivent de
la largeur réellement affichée et de l’origine propre à la tâche : aucun
second minuteur ne relance les fondus. Les profils et l’accessibilité conservent
leur réduction de mouvement ; l’apparence ne change ni le moment du retour
effectif ni les droits de l’application. `--navigation-demo` exporte les
séquences `settings-return` et `window-return` pour inspecter le relais.

La sortie par le bord inférieur confirme le retour après une levée d’au moins
48 unités logiques. Vitesse, pause et rapports coalescés conduisent au même
parent. La zone étendue mesure 44 unités, dont les 20 dernières sont exclusives
au système ; les appuis du clavier et des commandes restent utilisables. Un
geste annulé reprend la fenêtre depuis sa position visible et conserve les
droits du premier plan jusqu’à la confirmation. Le retour inverse utilise le
même fond CPU/GPU et ne traverse pas un accueil intermédiaire.

L’accueil présente les applications ouvertes avec leur nom. La transformation
vers Applications ou Widgets les range dans le rail correspondant.
`open_tasks::Projection` emprunte les identités vivantes, dans la capacité du
registre, et fournit les mêmes rectangles au dessin et au hit-test. Le
défilement conserve un ancrage par identité pendant la transformation et les
fermetures. Une zone libre du rail revient à l’accueil ; elle n’est jamais
confondue avec une app partiellement découpée. Le menu d’une app ouverte
permet de fermer cette instance. Le bouton de fermeture du groupe sur
l’accueil émet une suite bornée de fermetures individuelles ; elle ne remplace ni les validations ni
l’effacement de chaque instance.

Il n’existe plus de destination Récents, de cartes d’aperçu ou de geste de
révélation différée. Les scènes applicatives restent possédées par le cycle de
vie des tâches ; aucun bitmap par icône ouverte n’est créé. La transition d’une
fenêtre utilise la surface existante, invalidée par le contenu, la géométrie,
le profil et l’époque de sécurité. Verrouillage, révocation, désinstallation
et fermeture retirent les données privées et rejettent les réponses tardives.
Les plafonds graphiques restent définis dans les
[contrats d’efficacité](performance-contracts.md).

Le parcours QEMU cohésif utilise les vrais événements de pointeur, six apps
natives, la recherche, les contrôles, Communication et le verrouillage.
Il remplace les anciens scripts séparés de navigation et de carrousel.
`smoke_tasks.py` ajoute les cycles vérifié/résident/évincé de deux ELF signés
sur un disque jetable, les retours de Paramètres et le retour natif enfant.

```sh
source scripts/env.sh
python3 scripts/smoke_launcher_space.py --graphics ramfb --screen 480x800 --gic 3
python3 scripts/smoke_exit_gestures.py --screen 800x1280 --layout classic --graphics ramfb
python3 scripts/smoke_tasks.py --gic 3 --screen 480x800 --graphics ramfb
```

Le design system natif impose les matériaux de `crates/ui/src/materials.rs` : carte, champ en retrait, menu, clavier, touche, contrôle, fenêtre et notification. Les vues sélectionnent un rôle ; elles ne choisissent ni couleur RGB ni opacité de fond. La teinte reste neutre (écart maximal de dix niveaux entre canaux), avec une opacité de 104 à 176/255, donc au moins 29 % du fond filtré reste visible. Les ombres sont réservées aux surfaces flottantes ; les touches et cartes restent plates. Les petites commandes héritent du verre de leur parent. Les accents identifient les glyphes, l’état actif, la progression et le danger, avec un voile très léger si nécessaire ; ils ne remplissent pas les grandes surfaces.

Les exceptions sont explicites : papier peint et transitions d’écran déjà définies, identité de la lentille, marques applicatives, retour inverse des touches et contraste renforcé. Ce dernier utilise un fond neutre opaque pour garantir la lisibilité. Le voile Widgets à 30 %, le centre de contrôle à 45 % et les effets de défilement gardent leurs contrats. `Surface::Glass`, `Inset` et `Accent` du SDK passent tous par ces matériaux système ; une application ne fournit ni RGB, ni shader, ni opacité.

Les tests `material_policy` font partie de `make test` et `make verify`. Ils rejettent les nouvelles couleurs RGB locales et les appels directs au matériau libre dans les vues, vérifient les commandes de dessin des apps et des panneaux, ainsi que la réutilisation du flou. Les tests du matériau contrôlent aussi qu’un fond non uniforme reste visible et que le mode contraste s’en affranchit. Toute nouvelle exception doit être justifiée ici et couverte par un test ciblé ; elle ne doit pas être ajoutée pour contourner une régression visuelle.

Pour revoir l’ensemble avec le vrai rendu Rust :

```sh
cargo run --locked --offline -p gen-simulator -- --materials-demo --output artifacts/materials-review/frame.ppm
python3 scripts/export_ui_preview.py artifacts/materials-review
```

L’export comprend les apps intégrées, les menus, les dossiers, le clavier, ses accents et le fondu inverse de 450 ms, ainsi que le contraste renforcé. Les images brutes sont supprimées après conversion.

Le fond aurora est calculé une fois. Les surfaces combinent un fond réellement flouté, une teinte sombre, un reflet fin et une ombre. Le filtre réduit l’image au quart de ses dimensions logiques (120 × 200 en mode historique), effectue deux flous séparables à fenêtre glissante et agrandit par interpolation bilinéaire. Les glyphes et icônes sont dessinés après le filtre. Le cache modal est invalidé après une modification pertinente du fond, des données ou des autorisations ; taper une lettre ou changer la luminosité ne relance pas le flou du fond. Le changement de seconde invalide les fonds Widgets et Accès, qui contiennent des données temporelles. Un changement de minute de l’horloge civile invalide le cache pour éviter une heure périmée sous un panneau ; les autres secondes ne recalculent pas ce flou. Les échéances de publication et de permission gardent leur temps monotone.

Les transitions de page et du panneau durent 240 ms. Le swipe suit le pointeur puis poursuit son mouvement depuis la position atteinte au relâchement ; un geste trop court ou annulé revient depuis cette même position. Le même axe est conservé pendant le suivi et au relâchement. Le défilement des applications ouvertes possède sa zone ; le fond libre garde le geste Communication. Un déplacement supérieur à 72 px ou un lancer d'au moins 28 px à 650 px/s, encore récent au relâchement, change de page. Une nouvelle pression peut reprendre une page en mouvement depuis sa position affichée ; les coordonnées finales sont traitées même si le périphérique n'émet pas de dernier événement de déplacement. Un calcul commun donne l’offset des pages et leur position fractionnaire : l’assombrissement Widgets progresse de 0 à 30 % et le flou Applications de 0 à 100 % du fond filtré, sans teinte ni assombrissement supplémentaire. Les icônes et le texte restent nets. Aucun filtre n’est recalculé à chaque étape du swipe.

Le bouton Rechercher partage les matériaux communs et se transforme avec le lanceur. Son premier appui ouvre le champ et le clavier ; les résultats locaux bornés occupent leur grille défilante et découpée. Le contexte Applications est limité au niveau courant de l’arborescence ; Widgets filtre les tags locaux et Communication ses projections locales. Le contrat de fournisseur conserve ses réponses typées et reçoit le contexte sans transfert automatique de données privées.

Le dessin et les appuis utilisent `LauncherLayout`. Après acquisition, la capture tolère le tremblement du doigt, mais cède au swipe horizontal reconnu. Un rafraîchissement du catalogue ne vole pas un appui sur le bouton système ; une navigation ou un verrouillage l’annule. Le centre de contrôle suspend le clavier et restitue le champ avec son texte à la fermeture. Une réponse asynchrone ne peut pas changer le propriétaire du geste.

Le clavier ne possède pas le texte et ne connaît ni les applications ni le réseau. Il retourne des commandes `Edit` au champ actif, qui possède son `TextBuffer<64>`. La géométrie des touches est partagée avec le rendu. La saisie valide une lettre au relâchement et permet de corriger sa cible en glissant vers une autre lettre. Le maintien ouvre les accents français ou répète l'effacement toutes les 65 ms après 380 ms, avec au plus un effacement par image même après un retard. Une annulation, une sortie de touche ou une perte de focus arrête les répétitions. Les flèches, la barre d'espace et un appui dans le champ placent le curseur sur une frontière UTF-8 ; le texte défile horizontalement pour le garder visible. Effacer retire un caractère complet. Les limites de capacité et les caractères de contrôle ou de format invisibles sont rejetés sans modification partielle.

Les caractères utilisent des touches carrées de 44 unités (48 sur les pavés
numérique et hexadécimal), avec un rayon de 8 ; les commandes et la barre
d’espace prolongent ce contour en largeur. `keyboard::layout::keycap` fournit
leur silhouette à l’intérieur de cellules tactiles rectangulaires plus grandes,
sans déplacement au toucher. Les rangées de lettres se touchent par leurs
cellules, même dans l’espace visuel entre les touches. Le zéro numérique est
centré sous les trois colonnes ; les commandes supérieures conservent les mêmes
emplacements dans tous les pavés. Chaque cible mesure au moins 44 × 44 unités.
Les touches héritent du verre de leur panneau,
sans flou ni ombre par touche. Le bandeau indique la disposition réellement
utilisée et sa casse ; un cadenas signale un champ sensible. Les aperçus inversés
et la sélection d’accents suivent la même forme adoucie. Maintenir une lettre
sans glisser conserve la lettre de base, même si le menu est décalé par le bord
de l’écran ; dessin et sélection partagent la projection des accents.
Ces géométries sont calculées sans état supplémentaire ni tampon de pixels.
Les tests `keyboard` couvrent AZERTY/QWERTY, tous les plans et pavés, les bords
tactiles, le rendu CPU/GPU et l’absence d’allocation ou de nouveau flou pendant
la frappe, dans les trois profils et en contraste renforcé.

Le fondu ne retarde jamais l’insertion du caractère. Un seul aperçu est conservé : une nouvelle pression remplace immédiatement la précédente, sans traînée de bulles ni blocage des touches. Le caractère affiché est figé avant la consommation d’une majuscule temporaire. Le dernier rendu efface la bulle à l’échéance, y compris après une image retardée ; les calculs réutilisent le fond flouté existant, sans allocation ni nouvelle surface de cache. Annuler, masquer le clavier, changer de vue ou activer la réduction des mouvements efface ce retour visuel. Le menu d’accents garde son propre comportement de sélection.

Le texte saisi reste local, sans historique ajouté au clavier ni journalisation des requêtes. En mode simple, la validation ouvre seulement un résultat local correspondant à une requête non vide. Masquer le clavier conserve le focus pour un clavier physique ; fermer la recherche ou changer de vue supprime la capture et les maintiens. L'éditeur et la méthode de saisie sont séparés et partagés entre la recherche, le déverrouillage et les champs des applications natives. Les accents précomposés sont pris en charge ; la segmentation avancée en graphèmes, les méthodes de saisie multilingues, la prédiction et la dictée restent à développer.

Au repos, la loupe n’entretient plus d’animation décorative. `FrameDamage`
distingue les mises à jour globales et régionales ; les changements de contenu,
de minute ou de batterie gardent leurs invalidations et leurs échéances. La
réserve historique de 160 × 160 pixels reste comptabilisée mais ne déclenche
plus de préparation de lentille. La luminosité n’est appliquée qu’une fois.

Le minuteur conserve les plafonds du backend pendant les gestes et transitions,
puis les échéances utiles des vues temporelles. Aucun réveil continu n’est
ajouté pour la nouvelle recherche. Une fréquence de préparation hôte ou de
soumission QEMU n’est pas une fréquence physique mesurée. La luminosité reste
un réglage logiciel tant que le pilote de rétroéclairage n’est pas raccordé.

Les entrées disposent de leurs propres interruptions : elles réveillent immédiatement la boucle du superviseur, indépendamment du minuteur graphique. Chaque file virtio-input comporte 64 descripteurs dans la page DMA déjà réservée. Cette réception évite qu'une rafale de mouvements de souris remplisse la petite file précédente et fasse perdre le clic suivant. Le décodeur et l'UI restent exécutés dans la boucle principale ; le gestionnaire d'interruption acquitte uniquement le périphérique et signale le travail à traiter.

Le centre de contrôle possède un mouvement distinct des fenêtres modales : sa surface rectangulaire part du header et révèle le contenu vers le bas, sans arrondis inférieurs. Le logo, la batterie, l’heure et les raccourcis suivent la géométrie de `ControlsLayout` jusqu’à leur emplacement dans le panneau ; ils ne sont pas redessinés une seconde fois dans le header. L’effet s’étend sur la totalité du geste et converge vers une opacité noire maximale de 45 %, y compris en contraste renforcé. Le compositeur mélange la source avec cet unique état final ; il n’empile pas deux voiles noirs lorsque le panneau s’ouvre sur Widgets. Une ouverture inférieure à 60 pixels se replie, une fermeture dépassant 65 pixels se termine vers le haut. Une perte du pointeur restaure l’état initial du geste. Le réglage de réduction des mouvements conserve le suivi direct et termine le relâchement immédiatement.

Depuis l’accueil, le fond public accompagne le déplacement du lanceur. Au-dessus d’une application, de Communication ou d’une page système, le compositeur conserve le contenu réel, immobile, puis le mélange progressivement avec sa version filtrée. Le contenu net n’est jamais redessiné par-dessus le flou ; les commandes et le header emploient la même paire de sources. Le verre transmet uniquement le contenu filtré pour éviter la superposition de textes. Maximum et Équilibré réutilisent leurs filtres existants ; Low et le contraste renforcé utilisent le repli public sans flouter de contenu privé. Le mélange suit l’ouverture et la fermeture sans seuil supplémentaire. La source est reconstruite uniquement lors d’un changement de contenu, de profil ou de sécurité ; sa géométrie exclut le déplacement du panneau pour garantir une reconstruction identique en milieu de geste. Aucun tampon supplémentaire n’est réservé. Les surfaces privées sont effacées au retour vers l’application et lors du verrouillage.

`library_layout` projette le catalogue et les rangées circulaires sans allocation. La hauteur découle du catalogue replié/déplié et des catégories, jamais d’une tuile d’ajout. `LibraryPlacement` fournit les mêmes rectangles au dessin, aux appuis et aux origines des fenêtres. Le clipping précède le dessin ; le header reste fixe. La surface des groupes appartient à la composition du lanceur, hors du clip de la colonne d’applications.

Le contrôle de dépliage existe uniquement lorsque le catalogue dépasse ses douze places visibles. En édition, une seule validation termine la session, au bord extérieur du titre Applications selon la main préférée. L’ajout de catégorie occupe le bord du sous-titre ou sa place secondaire si le dépliage est nécessaire. Les titres réservent ces emplacements. Une catégorie vide affiche une invitation à déposer des applications ; toute sa rangée est une destination, avec la même projection pour le dessin et le dépôt.

Les raccourcis Appels, Contacts et Messages passent par le dispatch commun de lancement pour ouvrir leur onglet Communication, depuis le catalogue, un groupe, la recherche ou le menu d’application. Ils ne créent pas de fenêtre autonome parallèle. Les éditeurs natifs conservent leurs propriétaires, autorisations et scènes dans le montage Communication ; le retour restaure le contexte du lanceur. L’horloge et le titre partagent un retrait de 36 unités, reflété selon la main préférée. Les onglets principaux conservent 18 unités sous le titre puis 8 unités avant leur contenu. Les touches et le champ du numéro gardent leurs dimensions et restent disjoints.

La vue Supervision (route interne `Widgets`) est un tableau continu : le contenu suit le doigt en pixels, puis ralentit pendant 200 ms au relâchement. Le moteur `Scroll` est partagé avec la bibliothèque d’applications ; la géométrie de la grille, les zones tactiles et les destinations de dépôt utilisent le même décalage. Les cartes sont découpées dans le viewport sous le titre. Le bouton d’ajout apparaît uniquement en mode édition, à gauche de « Terminé ». Il reste dans la barre de titre, hors du viewport défilant ; les cellules gardent exactement leur disposition. Les anciens points de pagination verticale sont remplacés par une barre proportionnelle, visible pendant le geste puis estompée. Une nouvelle pression arrête l’inertie sans ouvrir un éditeur ; les bords ne conservent aucune distance invisible à rattraper lorsqu’on inverse le geste.

La hauteur suit la dernière rangée occupée du plan, identique en lecture et en édition au repos : une grille courte ne défile pas vers des emplacements vides et ne capture pas un faux défilement vertical qui empêcherait de revenir à l’accueil. Pendant le déplacement d’un widget, sa destination reste ancrée et les voisins en collision avancent vers les cellules libres. Les bandes supérieure et inférieure déclenchent un défilement automatique ; deux petites rangées supplémentaires sont accessibles après le contenu projeté, exclusivement pendant la capture et dans la capacité existante du plan. Cette marge permet de déposer sous la dernière rangée sans agrandir le stockage ni ajouter de surface graphique. Le déplacement maximal par image est limité même après un retard. Annuler conserve la disposition persistante et restaure le défilement et sa limite de départ ; terminer recalcule la limite d’après le contenu réel. Ouvrir un panneau ou quitter la page annule la capture en cours. Aucun défilement ne modifie les consentements ni les échéances des données.

La personnalisation des raccourcis du centre de contrôle commence uniquement lorsque ce panneau est entièrement ouvert. Un maintien de 450 ms sur un contrôle de la grille le saisit. Des contours circulaires discrets montrent les cellules visibles de la grille et les cinq favoris ; la destination survolée reçoit un contour renforcé et un voile léger. Les repères réutilisent les primitives communes, sans flou local ni animation décorative au repos. Un dépôt dans une case vide laisse les autres positions intactes ; sur une case occupée, les deux contrôles échangent leur position, y compris entre grille et favoris. L’icône saisie n’est dessinée qu’une seule fois.

`gen_desktop::controls::Arrangement` possède cinq favoris et une grille de 64 cases facultatives. Chaque contrôle occupe exactement une position ; les trous sont conservés. Retirer un favori sans destination le replace dans la première case libre. Pendant le geste, `state::controls` garde un candidat public : seul un dépôt valide modifie Desktop et sa révision de sauvegarde. Les poses sont interpolées en 180 ms par le chronomètre commun `navigation::Motion` ; changer de cible repart des positions visibles, et Low/animations réduites conservent le suivi direct avec placement immédiat. Une bande de 32 unités aux bords de la grille défile à 240 unités/s ; chaque mise à jour est limitée à 32 ms, même après un retard. Les cellules de moins de 44 unités visibles ne sont pas des destinations.

Un dépôt hors des destinations, une annulation, une fermeture, une restauration de préférences ou un verrouillage conserve la disposition persistante ; l’annulation restaure aussi le défilement initial. Un appui long sur un raccourci déjà épinglé le retire dès 450 ms et consomme le relâchement, ce qui empêche une activation involontaire du contrôle.

Sous le logo de 64 unités, l’heure, la date et la batterie de 168 unités,
une surface de verre commune regroupe les cinq favoris sur une seule ligne.
La grille restante choisit quatre ou cinq colonnes selon la largeur et la
typographie, et défile dans son propre viewport. La luminosité est horizontale ;
Confidentialité mesure 68 unités de haut, soit 20 de plus, et garde son ancrage inférieur ; la luminosité et la limite de grille remontent d’autant. La fermeture passe par le geste ascendant. Le dessin, les
appuis et les dépôts partagent `ControlsLayout`. La batterie part directement
de sa position réelle dans le header, sans détour latéral. Un glissement vers le haut
depuis un espace libre du panneau, y compris entre les lignes de contrôles,
le replie. Un geste commencé sur une icône de la grille garde le défilement
de cette grille ; luminosité, boutons et maintien conservent leur capture.

Sur les contrôles ordinaires, une pression déplacée de plus de 14 unités logiques cesse d’être un clic. La loupe utilise la rétention dédiée décrite ci-dessus. Selon le contexte, elle devient un swipe ou, après maintien, un déplacement d'objet. Une perte du rapport d'entrée annule la capture. Pendant une transition de page, une nouvelle pression peut reprendre le déplacement sans activer une cible en mouvement. Les transitions modales ignorent les nouvelles actions sur leur contenu mobile. Les panneaux interceptent les actions situées derrière. Le header reste accessible, sauf pendant un menu d’application, le déverrouillage, la confirmation de suppression et le consentement d’installation ; ses raccourcis sont alors atténués. Échap quitte le défi vers l’écran verrouillé et annule toute authentification en cours ; il ne révèle jamais la session. Toucher le champ du défi permet de reprendre un clavier replié. Les raccourcis Caméra et Position couvrent respectivement avant/arrière et approximatif/précis ; une coupure partielle est signalée. Le corps des publications est rendu comme du texte brut, borné dans sa carte ; les grands nombres adaptent leur corps typographique.

Le clavier suit la même propriété de capture : les raccourcis administrateur sont limités à Accès et au panneau de permission. La recherche accepte le texte et Entrée ouvre son premier résultat local. Les autres panneaux n'activent aucun raccourci masqué ; les frappes pendant leur fermeture sont ignorées. Des coordonnées hors écran annulent aussi le geste dans l'UI, indépendamment du filtrage du pilote. Le relâchement d'un swipe repart de son déplacement effectivement affiché, y compris à sa limite de déplacement.

| Réservation graphique | Octets |
| --- | ---: |
| Image logique 480 × 800 × 4, mode historique | 1 536 000 |
| Trois images de cache, deux surfaces de travail, tuile 160 × 160 | 4 902 400 |
| Réservation historique des miniatures, réutilisée pour les sources privées nettes des menus | 3 691 776 |
| Cache optique mutable partagé, quatre entrées | 53 376 |
| Atlas A8 de 992 glyphes, huit styles (horloge limitée aux chiffres) | 236 604 |
| Logo du header RGBA 28 × 28 | 3 136 |

Ces valeurs correspondent au mode historique. Le mode adaptatif augmente la hauteur logique selon le format : 480 × 1068 pour les profils de téléphone 20:9, soit 13 546 432 octets pour l’image et ses caches, contre 10 183 552 en mode classique, réserve partagée des sources privées comprise. La hauteur maximale est de 1200 unités. Le clavier, la capsule Communication, les panneaux et la recherche partagent leurs projections de mise en page avec le hit testing ; les listes gagnent de la hauteur. Les buffers restent en BSS cacheable. Le framebuffer du pilote est distinct et non cacheable ; sa définition et sa réservation DMA sont calculées par le [contrat d’affichage](display.md). `Viewport` fournit la même transformation au dessin et aux entrées, et rejette les clics dans les marges. Seul un swipe horizontal de page déjà capturé peut continuer dans ces marges, en bornant ses coordonnées au bord logique. Une entrée hors de l'écran physique ou une annulation explicite reste rejetée. Le clavier réutilise le cache de flou existant et n'ajoute aucune surface graphique réservée. L’agrandissement natif utilise un filtre bilinéaire entier, calculé par bandes avec 3,5 Kio de buffers temporaires et réemploi des lignes. Le chemin 1:1 reste une copie exacte. Les mises à jour partielles incluent les pixels voisins nécessaires au filtre, sans couture ni nouvelle image de cache.

## Observations matérielles

L’heure et la date viennent de `Platform::status()` en UTC (RTC PL031 sur QEMU), puis sont converties avec le fuseau IANA sélectionné dans Général → Date et heure. Elles ne servent jamais aux échéances de permission, qui utilisent toujours le temps monotone ARM. Un pilote physique pourra fournir date et batterie via `DeviceStatus`. Une batterie inconnue est affichée `–` avec un pictogramme vide ; aucun pourcentage fictif n'est injecté. Références du protocole : [carte virtuelle QEMU](https://github.com/qemu/qemu/blob/v10.2.1/hw/arm/virt.c), [registres PL031](https://github.com/qemu/qemu/blob/v10.2.1/hw/rtc/pl031.c). Le pilote Rust lit les registres documentés sans importer leur implémentation.

## Aperçu et essais

Pour exporter seulement les six apps, les Paramètres, l’éditeur Contacts et Notes avec clavier, en utilisant leurs vrais modèles Rust et des données de démonstration isolées :

```sh
source scripts/env.sh
cargo run --locked --offline -p gen-simulator -- --apps-demo --output artifacts/builtin-apps/frame.ppm
python3 scripts/export_ui_preview.py artifacts/builtin-apps
```

Les tests `native_uix`, `gen-uix::contract` et `builtin-apps::apps` vérifient les scènes versionnées, les limites de composition, les anciennes données, les parcours, le clavier et le budget GPU. `python3 scripts/smoke_builtin.py --graphics ramfb --screen 480x800` exerce les six apps EL0 intégrées, la saisie et les gestes système ; `--graphics virgl --screen phone-qhd --gic 3 --secure` ajoute le rendu natif 1440 × 3200 et la restauration chiffrée après redémarrage sur disque temporaire.

```sh
source scripts/env.sh
make demo
make run GIC=3 SCREEN=800x1280
```

`make demo` exporte les vues et les étapes de personnalisation dans `artifacts/ui-preview/`, ainsi que les images intermédiaires des transitions. Pillow est facultatif et assemble les GIF `permission-motion.gif`, `control-center-motion.gif`, `widgets-motion.gif`, `apps-motion.gif`, `search-motion.gif`, `keyboard-motion.gif` et `keyboard-preview-fade.gif`. Ce dernier conserve la durée réelle de 450 ms du fondu, avec des pauses avant et après pour inspection. Les séquences utilisent les événements et le moteur Rust. L’export retire les PPM après conversion réussie ; `--keep-frames` permet de les conserver explicitement. L’option simulateur `--widgets-demo` génère uniquement le défilement vertical d’une grille de démonstration, exporté en `widget-scroll-motion.gif`. Pour générer seulement le clavier : `cargo run --release --locked --offline -p gen-simulator -- --keyboard-demo --output artifacts/ui-preview/frame.ppm`. `make verify` vérifie les gestes, l'appui long immobile sur un favori, les publications et les permissions dans QEMU GICv2 et GICv3, avec des captures `artifacts/desktop-gic3-*.png`. Les scénarios `keyboard-gic*-*.png` exercent la saisie tactile, les accents, les symboles, le curseur et le masquage/reprise. Les scénarios `launcher-input-gic*-*-search.png` répètent des rafales de 120 mouvements sans pause, suivies du premier et du second appui rapides, de la saisie et de la fermeture/réouverture. La matrice inclut aussi les tests EL0 et les swipes dans les marges de la seconde résolution.

Commandes de présentation : `ui home`, `ui widgets`, `ui apps`, `ui controls`, `ui search`, `ui settings`, `ui account`, `ui data`, `ui add-widget`, `ui privacy`, `ui activity`, `ui details`, `ui close`, `ui motion`, `ui contrast`. `ui radial` reste un alias historique de `ui search`, sans parcours radial. `ui desktop` décrit les favoris, le dossier actif et ses identifiants, les applications ouvertes, le profil et la disposition sans exposer les contenus publiés ni la requête saisie. `ui display` rapporte définition physique, dimensions logiques, échelle et budgets mémoire. `ui stats` mesure rendu/copie, caches, flous et images partielles (`partial`). `ui license` affiche la notice de police.

`ui details` est un alias de `ui privacy` et ouvre la liste des applications. Les tests `privacy`, `display_layout` et `gpu_scene` vérifient les identités stables, les accès déclarés, le retour, les gestes annulés, les notifications et les budgets de rendu. Le scénario QEMU des contrôles exerce le parcours complet jusqu’à l’application effective des droits.

Les tests `uix_contracts` couvrent les retours imbriqués, la suppression d’une app pendant une consultation, les positions de listes, les réponses tardives du magasin et des scènes natives, le clavier de déverrouillage, la capture des notifications et le clipping du texte. Ils vérifient aussi le budget de commandes GPU avec un registre plein, huit champs par app et une scène native maximale sous le centre de contrôle. `smoke.py` exerce les réveils du service au repos ; `smoke_store.py` vérifie le catalogue HTTPS local, l’accord explicite à l’éditeur, l’installation puis l’ouverture de l’ELF natif sur un disque temporaire.

`python3 scripts/smoke_privacy.py --graphics virgl --screen phone-qhd --secure` vérifie aussi les quatre pages sur GPU en 1440 × 3200, puis installe une application signée sur un disque temporaire, accorde son seul accès déclaré, redémarre et vérifie la conservation puis la révocation du droit. Le test refuse un `GEN_OS_DISK` préexistant et supprime ses disques temporaires.

`python3 scripts/smoke_search.py --graphics virgl --screen phone-qhd` vérifie les clics inertes du header, les appuis dans les bords du bouton Rechercher avec dérive au relâchement, le double appui rapide, les résultats locaux, le glissement du centre de contrôle, la reprise du clavier et le swipe après fermeture. `--graphics ramfb --screen 480x800 --gic 2` exerce le même parcours logiciel. Les tests Rust `inline_search` vérifient tous les intermédiaires géométriques du champ, l’absence de surface/flou modal GPU et les réponses asynchrones obsolètes. `search_session` contrôle l’invalidation lors d’un changement de mode ou de session privée.

L'atlas est dérivé de Lato sous [OFL 1.1](../crates/ui/assets/OFL.txt). Les empreintes de ses sources sont dans `crates/ui/assets/type-manifest.json`. La régénération facultative utilise `scripts/bake_ui_fonts.py` et Pillow ; aucun parseur de police externe n'est embarqué dans le noyau.

Le logo est une ressource fournie par le propriétaire du projet, distincte de la police Lato. `python3 scripts/bake_ui_brand.py` régénère son sprite et `assets/brand/manifest.json`, qui trace les dimensions et les empreintes de la source et du résultat. Le filtrage à alpha prémultiplié conserve un contour transparent propre. Pillow intervient uniquement dans cette préparation facultative ; une compilation Cargo ordinaire utilise les ressources déjà présentes.

Les préférences du bureau sont persistantes et chiffrées lorsqu’un disque est provisionné. Le rendu dispose du backend GPU décrit dans [display.md](display.md), sans horodatage de présentation physique, rotation ni lecteur d’écran. Le clavier sert aussi au déverrouillage et aux champs applicatifs. Le tactile et la batterie de la tablette physique nécessitent leurs pilotes. La session sans disque reste une console administrative de développement.

`python3 scripts/smoke_app_menu.py` vérifie le menu contextuel en rendu logiciel ; `--graphics virgl --screen phone-qhd --gic 3` exerce le même parcours en 1440 × 3200. Les captures `artifacts/app-menu-*-library.png` et `*-dock.png` montrent les deux placements. Les tests Rust `app_menu` couvrent les relâchements, annulations, coordonnées invalides, bords, défilement, recherche, origine des fenêtres, confirmation de désinstallation et réutilisation du fond GPU.

Les tests `launcher_regression`, `tasks`, `window_return`, `exit_gestures`,
`communication` et les contrats du compositeur couvrent les identités, les
retours, les inversions, les réponses tardives et l’effacement. Les anciens
noms de suites conservés ne réintroduisent aucune route Récents. Les quatre
traces `--launcher-demo` documentent visuellement la composition actuelle.

Le parcours `smoke_launcher_space.py` vérifie aussi les appuis de recherche
avec des rafales de 120 mouvements et la trace QEMU de saturation d’entrée.
Il crée une catégorie et un dossier, déplace un widget, change de main,
parcourt les tâches débordantes, puis saisit dans Contacts, Messages et
Téléphone intégrés à Communication. Les cibles viennent des projections
publiques du moteur (`UI_RECT`, `NODE_RECT`, `ORBIT_RECT`, `MENU_RECT`) ; ces
diagnostics n’exposent pas les valeurs des champs. Les captures sont issues
de l’émulateur, et le parcours finit par vérifier l’effacement au verrouillage.
La file HAL reste bornée ; ses tests couvrent le bouclage et l’annulation sûre.
Les variations rapides, lentes, avec pause ou rapport final coalescé du bord
système sont rejouées par `smoke_exit_gestures.py`. Les tests de cycle de vie
conservent les assertions sur les scènes tardives et l’instance reprise.

Le menu public d'alimentation conserve une session déjà authentifiée et capture les entrées. Son annulation revient à l'accueil ; la veille ou l'arrêt confirmé déclenchent les intentions de fermeture. L'expiration d'inactivité continue à verrouiller pendant ce menu. Un défi en cours est annulé et une session verrouillée le reste. Voir les [règles de retrait](security.md).

## Horodatage et continuité des gestes

La collecte HAL et la distribution UI sont deux instants distincts. Les vitesses
des pages, du volet, des listes et du retour latéral utilisent un historique
commun de huit points espacés, avec traitement des inversions et interruptions.
Une entrée retardée garde sa trajectoire ; l’inertie et les transitions
commencent dans l’horloge d’affichage. La sortie d’application conserve une
seule destination, indépendamment des pauses ou du temps passé en file.
Les durées d'authentification et les clics gardent leur
heure de distribution.

Une transition native planifie également sa dernière image lorsqu’elle atteint
son échéance, même si aucune entrée ni actualisation de l’horloge ne survient.
L’ancienne scène est alors libérée et les nouvelles cibles deviennent
interactives. Le test `native_contact_transition_schedules_its_last_frame_before_the_next_clock_tick`
vérifie cet instant puis le retour au repos, sans réveil continu.

Les tests `timed_gestures` et `exit_gestures` comparent livraison immédiate,
retardée et rapports regroupés, avec mouvements rapides, pauses véritables,
annulations et mouvement réduit. Les parcours QEMU rejouent les routes réelles
du menu d'alimentation depuis les trois pages, les paramètres et le bouton
maintenu. `smoke_graphics_visibility.py --observe-scanout` observe aussi les
transitions et notifications pendant leur évolution ; il reste un échantillonnage
de l'émulateur, complémentaire à l'observation sur la tablette.

En édition des applications, la projection publique inclut le flottement :
dessin, cible tactile et origine d'ouverture partagent le même rectangle, y
compris pour les favoris. La prise et le relâchement d'une icône conservent
sa position sous le doigt ; les voisins repartent de leur pose affichée vers
la nouvelle grille. Un appui long conserve aussi l'icône initiale pendant
l'insertion du bouton d'ajout. Les destinations de déplacement suivent les
icônes visibles pendant ce réarrangement, avec une hystérésis bornée. Le
scratch de poses existant est réutilisé, sans allocation ni surface de pixels.

## Icônes système vectorielles

Les symboles partagés utilisent la [famille SVG monochrome](svg.md#famille-dicônes-système), avec masques préparés et atlas GPU commun. Les ressources SVG applicatives ont un propriétaire et une préparation séparés du dessin ; voir les limites et les règles de publication dans [SVG natifs](svg.md).


La personnalisation d’un widget partage `layout/widget_editor.rs` entre dessin
et toucher : panneau centré de 680 unités, aperçu avec le renderer réel du
widget, choix directs de couleur, présentation et largeur, puis « Retirer »
et « Terminé ». Le Board valide et replace les voisins lors d’un changement
admis ; un plan plein est conservé si l’agrandissement est impossible. Aucune
copie de valeur privée n’est ajoutée à l’éditeur. Le choix Texte ne propose pas
une jauge numérique.

`cargo run --release --locked --offline -p gen-simulator -- --launcher-polish-demo --output artifacts/uix-radial-polish/preview/frame.ppm`
exporte le dépôt d’une app dans la cible de fermeture, le flottement des deux grilles et
les réglages de widget. `python3 scripts/export_ui_preview.py artifacts/uix-radial-polish/preview`
convertit les captures et supprime leurs PPM temporaires.

### Surfaces applicatives et centre de contrôle

Les rails Applications et Supervision placent Recherche tout en haut, au-dessus de l’heure puis des applications ouvertes, dans les deux modes gaucher/droitier. La colonne des applications reste ancrée en bas ; la géométrie commune pilote à la fois les morphings et les appuis.

Le centre de contrôle ne montre plus les titres « Favoris » et « Centre de contrôle », ni le bouton de fermeture. Le glissement vers le haut depuis une zone libre replie le panneau ; luminosité et icônes gardent leur propre capture. Le pourcentage (ou la tension si elle seule est connue) se trouve au centre de la batterie agrandie, sans tiret lorsque la mesure manque. Le remplissage atténué conserve la lisibilité du texte et l’indicateur de recharge est décalé à gauche.

`ControlsLayout` ancre luminosité et confidentialité au bas du viewport. La grille remplit l’espace situé entre la rangée de favoris et la marge de 12 unités avant la luminosité. Les cellules restent suffisamment hautes pour l’icône et ses deux libellés ; quatre ou cinq colonnes dépendent des métriques du texte. Les guides et les zones de dépôt couvrent toutes les cases visibles, même vides. Le dépôt libre mémorise le numéro de case ; la largeur détermine ses ligne/colonne et la main préférée sa projection. Un écran plus court permet de défiler vers les cases conservées plus bas, sans compacter les positions. Le candidat n’est enregistré qu’au relâchement valide ; annulation, verrouillage ou mutation concurrente conservent la disposition persistée.


### Retour commun et groupes d’applications

`layout::navigation` réserve la commande Retour à l’extrémité haute droite en
mode droitier et gauche en mode gaucher. `title` et `companion` réservent les
zones adjacentes ; les vues système, l’installation, le déverrouillage, les
éditeurs, les fenêtres natives et les routes internes de Communication utilisent
ces mêmes ancrages pour dessin et toucher. Le header verrouillé ne réserve pas
l’horloge masquée : la batterie suit directement le logo avec un écart de 12 unités.

La bibliothèque reste visible derrière le groupe ouvert dans une surface de
verre centrée. Ses enfants occupent des pages horizontales de neuf entrées.
Retour replie un niveau des anciens dossiers imbriqués ; toucher l’extérieur
referme le groupe sans activer la bibliothèque sous-jacente. La recherche reste
limitée au groupe actif et ne filtre qu’après la saisie. Le défilement de la
bibliothèque et les offsets circulaires des catégories sont conservés.

`library_layout::Projection` emprunte l’arbre sans allocation pour projeter le
catalogue et les rangées. Le propriétaire d’édition possède 84 poses de
réarrangement ; le groupe possède un seul mouvement d’ouverture/fermeture,
réversible depuis la pose affichée. Le dessin, les appuis et l’origine de
lancement des fenêtres partagent cette géométrie. Pendant la fermeture, le
groupe conserve sa page et capture les appuis jusqu’à sa dernière frame.
Aucune capture de pixels n’est conservée.

## Paramètres natifs et découverte locale

L’application Paramètres possède une racine regroupée (compte, appareil,
protection, écosystème) et des routes `Screen::Setting(SettingsPage)` typées.
`settings::ENTRIES` déclare les titres français/anglais, groupes, icônes,
valeurs projetées, destinations et alias de recherche. Le dessin, les appuis,
les cibles de diagnostic et le défilement utilisent ensemble
`layout::settings`. Une nouvelle préférence appartient à ce catalogue ; ne pas
ajouter une ligne dessinée ou une cible tactile parallèle dans une vue.

La navigation conserve l’historique et le défilement des sous-vues, avec les
transitions communes et les ancrages Retour liés à la main préférée. Applications,
publications des widgets et fuseaux IANA sont des listes natives défilantes.
Le détail des droits reste celui de Confidentialité : un accès direct depuis
Applications ou un résultat de recherche revient à son point d’entrée ; un
parcours depuis la liste des droits revient d’abord à cette liste. Cette origine
publique est conservée dans la destination de navigation et la tâche Paramètres.

La recherche Paramètres reste locale. Son index borné est reconstruit à l’édition
ou au changement de catalogue, accepte les accents et les intitulés français et
anglais, et résout les applications en identités stables avant activation. Un
résultat ouvre le réglage à examiner ; il n’accorde pas d’autorisation, ne coupe
pas un capteur et ne verrouille pas le système. Aucun texte de recherche ne
rejoint un fournisseur externe, la persistance ou la télémétrie. La requête est
effacée au verrouillage/révocation et au retour au lanceur. Le filtre de fuseaux
réutilise la capacité existante de l’assistant de configuration, exclusive de
cette vue ; il est réinitialisé à la reprise de la tâche après une sortie.

Langue, clavier, fuseau, format horaire, accessibilité, délai de verrouillage et
profil graphique passent par `SystemPreference` et la commande chiffrée existante
`Command::Save`. En session sécurisée, une seule sauvegarde est en attente et la
valeur effective change à l’accusé de réception de la projection système. Un
échec reste affiché dans la page et permet de réessayer. Luminosité, réfraction,
main et animation de navigation gardent leur propriétaire Desktop actuel. Les
curseurs utilisent `layout::slider` et conservent la capture hors de la piste ;
le geste Retour intérieur leur cède le mouvement.

Les coupures globales Wi-Fi, Bluetooth, mobile et USB sont des autorisations
système, séparées de l’état de connexion. Les services de connexion non portés
sont explicitement indisponibles ; aucun réseau, appairage, état de charge,
espace libre ou santé de batterie n’est inventé. La page Informations distingue
le canevas logique de l’interface des diagnostics matériels. Compte et sécurité
réutilisent les parcours de configuration existants, y compris l’accès local
sans compte et les méthodes de coffre antérieures.

Les regroupements et la recherche s’inspirent des captures et guides Apple
([recherche dans Réglages](https://support.apple.com/guide/iphone/find-settings-iph079e1fe9d/ios),
[confidentialité et permissions](https://support.apple.com/en-us/102515)) ; les
matériaux, commandes rondes et icônes restent ceux d’OGEN. Les références externes
ne sont pas livrées comme assets du système. Aperçus reproductibles :
`cargo run --offline --locked -p gen-simulator -- --settings-demo --output artifacts/settings-refactor/frame.ppm`,
puis `python3 scripts/export_ui_preview.py artifacts/settings-refactor` pour
compresser les images et retirer les PPM temporaires.

## Tags des widgets

La personnalisation d’un widget propose « Ajouter des tags » ; cette même commande édite ensuite ses tags. Le panneau local s’ouvre par un fondu réversible de 180 ms et reste au-dessus du clavier, avec Retour à l’ancrage de la main préférée. « + », Entrée, espace ou virgule valident un mot ; une suggestion ajoute directement le tag. Les puces permettent le retrait, le compteur indique la limite de quatre et les erreurs restent dans le champ. Retour conserve les tags validés et ferme le brouillon. Les formats, couleurs et piles utilisent toujours le même éditeur et la même validation du tableau.

Dans Supervision, le champ indique « Filtrer par tags… ». Jusqu’à quatre suggestions, en deux colonnes, remplacent le titre pendant la recherche ; un champ vide conserve le tableau et son défilement. Chaque tag complété ajoute un filtre, sans ouvrir de widget. Les résultats affichent les cartes réelles, dont les données restent soumises à leur consentement. Entrée complète le mot proposé, puis replie le clavier une fois la saisie terminée ; la zone de résultats suit sa hauteur animée. Fermer ou vider la recherche retrouve le tableau. Les mots restent locaux, y compris pour un compte connecté.

Les traces natives `widget-tags.gif` et `widget-tag-search.gif` sont exportées par `--supervision-demo`. Les preuves de cette passe figurent dans `artifacts/launcher-stamp-snap/tags-visuals/`.

## Continuité entre recherche, édition et panneaux

Le texte de recherche appartient à sa session, indépendamment du champ qui reçoit les touches. Ouvrir un widget depuis un résultat puis saisir un tag ne remplace ni la requête ni les résultats retenus. Le cache de recherche utilise ce propriétaire ; un brouillon et ses déplacements de curseur n’entraînent aucun nouveau filtrage. Une modification réelle des tags invalide normalement la projection.

L’affichage d’une puce ou d’une suggestion suit la durée de présentation de sa vue. Ses actions cessent immédiatement lors d’un repli ou d’une couverture, tandis que ses pixels accompagnent le fondu. Le centre de contrôle utilise aussi la scène complète d’une recherche comme source filtrée, avec les surfaces existantes et leur effacement privé. Le retour préserve le brouillon ; une révocation efface immédiatement le brouillon, les références et l’état du clavier dans le nettoyeur commun, sans supprimer les préférences validées.

Une fermeture de tâche et un changement d’espace se composent : le viewport part de la hauteur actuellement affichée, les icônes retenues rejoignent la destination de leur identité et la vitre conserve sa hauteur de réarrangement pendant son fondu à 25 %. La route cible ne supprime plus ces poses dès le début du geste. Les identités déjà fermées disparaissent avec la vitre ; les tâches restantes poursuivent leur trajectoire dans le rail.

Les aperçus de réglages utilisent les pages natives Affichage et Données des widgets. `--launcher-demo` exporte `continuity-home-reflow.gif` ; `--supervision-demo` exporte aussi `widget-tag-cover.gif`, les puces au début du repli et les retours après couverture. Les cas reproduits et leur validation sont conservés dans `artifacts/uix-review/`.

## Apparence personnalisable

[Verre et fond natifs](appearance.md) décrit les réglages, thèmes, éditeurs RVB,
aperçus réels, parallax synchronisé aux gestes et propriétaires CPU/GPU. Le thème
OGEN et ses valeurs initiales sont conservés. Les mêmes matériaux servent les
icônes, la recherche et les conteneurs ; les textes gardent leurs couleurs
sémantiques et leur netteté.

## Connexions et notifications de service

Les Paramètres Wi-Fi, Bluetooth, Réseau mobile et USB consomment des projections
bornées et émettent des requêtes typées. Les autorisations de confidentialité et
l’état réel d’une radio restent distincts. Un matériel absent apparaît comme
indisponible ; autoriser son usage ne simule ni réseau ni connexion. Les lignes
occupées, erreurs et capacités viennent du service, sans polling dans les gestes
ou le dessin. Le formulaire conserve le nom public après un refus mais efface
son secret ; une répétition exige une nouvelle saisie.

Wi-Fi présente les réseaux détectés et enregistrés, la sécurité et le signal,
la connexion à un réseau masqué, le mot de passe, la connexion automatique et
l’oubli avec confirmation. Les identités BSSID/profil survivent au réordonnancement
d’un scan. Bluetooth présente les appareils, leur liaison, l’appairage avec
comparaison de code, saisie du code à six chiffres ou consentement, et l’oubli.
Les modes USB sont liés à l’identifiant du branchement ; un consentement ancien
ne permet pas de publier des données sur un nouveau câble. Les modes non pris en
charge sont indiqués explicitement. Réseau mobile présente les SIM, leur état
réseau, leur activation, les lignes préférées et les formulaires PIN/PUK ; le
nombre de tentatives provient uniquement de la carte.

Le centre de contrôle ouvre la liste des notifications groupées par son bouton
Message près de la batterie. Les aperçus sont limités à 32 groupes, défilent dans
la géométrie commune et disparaissent immédiatement lors de la révocation. Le
bouton Retour respecte la main préférée. Le service revalide le token lors de
l’ouverture. Les destinations conversation ouvrent actuellement la section Messages ; une
conversation individuelle nécessite encore sa projection détaillée. Une
notification d’appel actif ouvre son panneau public ; un appel terminé renvoie
vers l’historique Appels. Une ouverture de notification ne compose, n’accepte
ou n’envoie jamais implicitement une communication.

Téléphone et Messages transmettent leur intention au service opérateur. Le retour
« Demande transmise au service » confirme seulement la mise en file ; il ne
signifie ni appel connecté ni SMS envoyé ou livré. Les brouillons restent présents,
y compris si la capacité du transport est indisponible ou si l’issue est ambiguë.

Le panneau d’appels publics présente jusqu’à quatre appels réels, sans numéro,
nom, identité d’abonnement ni identifiant de réseau. Les appels entrants ouvrent
ce panneau et peuvent réveiller l’écran sans ouvrir la session. Répondre,
refuser/raccrocher restent accessibles sous verrou ; la mise en attente et la
reprise demandent une session ouverte et une capacité observée. Le retour et le
geste de bord commun réduisent le panneau en bandeau sans changer la navigation
sous-jacente. L’animation réversible utilise le chronomètre commun et respecte le
profil réduit ; aucun succès n’est simulé pendant une commande. Toute action lie
identité d’appel, abonnement et génération modem, puis est revérifiée par le
service. Une notification ou un relâchement d’ancien bouton ne peut ni composer
ni répondre à un autre appel.

L’historique de Communication utilise une page privée de huit entrées, sans
application supplémentaire. Messages conserve l’accès au composeur et au brouillon ;
les appels proposent Tous/Manqués. Les cartes ouvrent leur détail dans la même
composition, avec Retour conforme à la main préférée et le défilement commun.
« Transmis à l’opérateur » reste distinct de « Livraison confirmée » ; un résultat
inconnu conserve cette incertitude et ne déclenche aucun renvoi automatique. Un
fragment SMS reçu est explicitement présenté comme incomplet lorsqu’un UDH réel
indique une concaténation non assemblée. La messagerie vocale reste indisponible
sans fournisseur capable de l’exposer.

Les commandes `History`/`OpenHistory` transmettent un filtre et une identité
opaque validée par le service. La vue ne conserve qu’une page, rejette un résultat
d’une ancienne génération ou d’un autre filtre, et efface les textes à sa sortie
ou au verrouillage. La route animée ne transporte que l’identifiant local de la
carte ; son scope complet est résolu depuis la projection actuelle avant l’effet.
Les curseurs sont liés au scope, à la révision du journal et au filtre ; une
pagination devenue ancienne demande une actualisation, sans mélanger les comptes.

Le bouton Envoyer du composeur SMS dépend d’une interrogation authentifiée
`telephony_pending` pour le contenu exact du brouillon. Une requête en file,
un envoi indéterminé ou l’impossibilité de lire son état retire l’action d’envoi ;
aucun booléen persistant local ne remplace le journal. Une modification du brouillon
ou une issue terminale vérifiée permet une nouvelle action explicite. La réponse
de mise en file conserve le brouillon et n’est jamais présentée comme une livraison.
Les contacts locaux n’imposent pas de connexion cloud : un profil temporaire sans
stockage privé affiche cette limitation et ne propose pas de faux enregistrement.
