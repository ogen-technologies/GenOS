# Contrats d'efficacité

Ces contrats protègent les optimisations partagées d'OGEN. Les consignes de
[développement](../AGENTS.md) les rendent applicables aux changements futurs ;
les contrôles ci-dessous vérifient les propriétés mesurables. Ils ne constituent
pas une garantie universelle de performance sur un appareil encore inconnu.

## Studio et assistance locale

Les [scènes segmentées](segmented-scenes.md) conservent la scène historique de
32 nœuds/4 Kio ; leur ensemble atomique est limité à 128 nœuds. Studio et chaque
interpréteur admis préparent trois ensembles réutilisables, sans ajouter de
surface de pixels. Les déplacements partagent une publication immutable et une
file de métadonnées bornée ; ils ne reconstruisent pas un manifeste ni un
snapshot système inchangé. Un ensemble encore lu n'est jamais réécrit : seule
la dernière pose attend sa restitution, sans échéance zéro au repos.

Le [document et son historique](native-studio.md), l'[interpréteur](project-data.md)
et les [connecteurs](project-connectors.md) ont des budgets distincts. Le budget
de 4 Mio de l'interpréteur comprend son programme, ses valeurs et ses plans ; il
ne prétend pas mesurer tout le processus ou l'historique de l'éditeur. Le rendu
emprunte les projections préparées. Les compilations, sauvegardes, signatures,
revues et E/S s'exécutent sur leur propriétaire Background, hors du dessin.

La taille des poids d'un [modèle local](assistant-native.md) ne représente ni
son arène privée ni sa consommation résidente totale. Les rapports séparent
chargement, préremplissage, décodage, temps CPU et temps mural. Une réponse JSON
valide ne suffit pas : le résultat métier, la préemption, l'isolation et les
budgets doivent aussi être qualifiés. Un échec maintient l'assistant
indisponible ; il ne relève pas le quota et n'abaisse pas la qualité graphique.

## Propriétaires et limites

| Responsabilité | Point d'extension |
| --- | --- |
| Primitives, matériaux, contours, verre, texte | `crates/ui/src/raster/`, matériaux et composants communs |
| Routines par lignes et plans d'échantillonnage | `crates/graphics/src/cpu.rs` et `cpu/` |
| Surfaces retenues, miniatures, invalidations, dommages | `crates/ui/src/lib.rs`, `gpu_scene.rs`, `task_surfaces.rs`, `composition.rs` |
| Échelle physique, clips et contrat mémoire | `crates/hal/src/display.rs`, `scale.rs` |
| Routines x86-64 SSE2, préemption et restitution des 16 registres XMM | `kernel/src/arch/x86_64/pixel_{rows,context}.*` |
| Routines ARM64 et propriété SIMD | `kernel/src/arch/aarch64/` |
| Registres, panneau, tactile, alimentation, scanout | `devices/<identifiant>/` et pilotes génériques derrière HAL |
| I/O, crypto, persistance et commandes applicatives | services du noyau/runtime, hors de l'UI |

`scripts/check_core_architecture.py` utilise les métadonnées Cargo. Il vérifie
les dépendances des fondations, interdit les dépendances d'un crate OS partagé
vers un portage/outil hôte, et suit les chemins indirects de l'UI vers les
services bloquants. Les dépendances optionnelles, conditionnelles, renommées et
de build sont incluses ; les instruments de test `dev-dependencies` sont exclus.
Ce contrôle ne remplace pas la revue d'un `include!`, d'un appel système ou d'une
nouvelle dépendance tierce : il ne prétend pas analyser tout le code Rust.

La fondation HAL admet `zeroize` sans fonctionnalités par défaut pour effacer
les copies possédées de projections Wi-Fi/Bluetooth à la révocation. Ce contrat
n'introduit ni allocation, ni crypto, ni I/O dans HAL : il donne à l'effacement
la même sémantique volatile que les autres propriétaires privés, sans dupliquer
une primitive sensible dans chaque adaptateur.

Les contrats existants de rendu restent la référence :
[CPU et caches](cpu-graphics.md), [GPU et cadence](display.md),
[préférences graphiques](graphics-profiles.md). La géométrie pure du verre est
locale au renderer et bornée ; elle ne stocke aucun pixel. Une surface privée
possède des règles d'invalidation et d'effacement distinctes. Ne pas fusionner
ces catégories pour augmenter artificiellement le taux de réutilisation.

## Budgets contrôlés

| Ressource | Contrat actuel |
| --- | --- |
| Allocations/reallocations pendant le rendu CPU/GPU | **0** sur les parcours testés, y compris caches froids et transitions |
| Allocation du renderer | **0**, sa mémoire est fournie par l'appelant |
| Frame logique et caches CPU | Mobile : **16 Mio maximum**, hauteurs logiques jusqu'à 1 200 ; PC : **32 Mio maximum** pour les profils PC historiques ; **48 Mio** pour 3440×1440 avec UI 2292×960 à 150 % |
| Présentations privées PC | **8 Mio séparés** pour l'UI, ses scènes, textes, atlas et géométries signées ; aucune prise sur le tas cryptographique |
| Cache optique mutable | **64 Kio maximum**, actuellement 53 376 octets |
| Commandes d'une scène GPU | **8 192 maximum**, dépassement refusé |
| Fond stable pendant les interactions du panneau | aucune nouvelle passe de flou |
| Emblème applicatif SVG1 importé | 96 segments, 128 commandes maximum avec son verre commun, 0 allocation au dessin |
| Identité applicative intégrée | 1 glyphe SVG préparé + 3 commandes de verre maximum ; atlas/masques système existants, 0 allocation au dessin |
| Événement applicatif sérialisé, y compris invocation/résultat d’action | 104 octets maximum ; arguments compacts limités à 96 octets |
| Courtier d’actions | 1 proposition ou exécution ; 64 consentements, 6 278 octets clairs maximum avant chiffrement |
| Parents natifs OGSC/5–7 | Mobile : 12 scènes × 4 apps ; desktop : 12 × 8. Scène actuelle : 4 048 octets sur l'hôte testé, soit 194 304 / 388 608 octets de contenu, plus les références `Arc` |
| Transition native | 1 scène sortante transitoire supplémentaire au maximum ; aucun bitmap supplémentaire |
| Positions de défilement natives | 12 routes × 4 apps mobile / 8 desktop, soit 384 / 768 octets de métadonnées ; aucune donnée de contact ou de brouillon |
| Animation du verrouillage | 184 octets de pose et d’état public, dont 56 pour le retour du schéma ; aucune copie de secret ni surface supplémentaire |
| Paramètres natifs | 448 octets sur ABI 64 bits (plafond testé 512) : requête locale de 64 octets, 165 indices publics, dont les quatre entrées Assistant, et une sauvegarde système en attente ; aucun tampon de pixels ni second index IANA |
| Header, défilement et placement des contrôles | 584 octets sur ABI 64 bits : capture du header, Scroll, deux grilles de 64 cases et treize poses compactes de départ/arrivée ; aucun cache de pixels |
| Édition des widgets | 3 280 octets sur ABI 64 bits, plafond existant de 4 Kio : plans de 12 slots, révision, capture déplacement/redimensionnement et 12 rectangles de départ/arrivée |
| Fermeture et retour des tâches glissées | 992 octets sur ABI 64 bits : au plus 16 poses publiques compactes, leur viewport de départ et l’identité glissée (plafond inchangé de 1 280) ; aucune scène ni surface supplémentaire |
| Retour de Communication | 200 octets sur ABI 64 bits (plafond testé 256) : une destination, positions et identités publiques ; aucun texte privé ni pixel |
| Édition et déploiement de la bibliothèque | 15 640 octets sur ABI 64 bits : un arbre candidat, 84 poses publiques et une capture/inertie de rangée ; plafond existant de 16 Kio, aucune scène ni valeur applicative copiée |

La bibliothèque persistante occupe 10 328 octets en mémoire, la façade Desktop
10 896 dans le relevé historique `navigation-inline`, où l’état UI complet
occupait 109 960 octets. Le relevé desktop actuel mesure 131 040 octets pour
`UiState` et 25 504 octets pour son `Workspace` détenu par `Box` ; les ressources
privées sont comptées séparément dans le budget ci-dessous. Le codec
OGDP/7 partage la table de 64 identités d’OGDP/5 entre dossiers, sections et favoris ;
son document maximal testé occupe 3 482 des 4 096 octets réservés. Les opérations
de glissement réutilisent ces capacités ; elles n’agrandissent ni les textures,
ni les buffers du renderer, ni la profondeur des scènes natives.

La fiche publique Store conserve la description dans les 24 entrées existantes,
soit 2 496 octets supplémentaires sur l’ABI hôte 64 bits (`Text<96>` : 104 octets).
La version du registre local ajoute 512 octets aux 64 entrées du catalogue UI.
Ces métadonnées sont incluses dans le relevé `UiState` ci-dessus ; elles ne
créent ni surface ni téléchargement à l’ouverture d’une fiche. Les états
installé/actualisable proviennent du registre local, jamais du catalogue distant.

Le placement libre des contrôles utilise 64 octets persistants (69 octets pour
`Arrangement`, favoris inclus). Par rapport à l’ordre compact OGDP/6, les trous
coûtent 52 octets de document, 48 octets de Desktop après alignement et 104 octets
pour les deux copies bornées de la transaction de glissement, soit 152 octets UI.
Les poses gardent douze identités et le chronomètre `navigation::Motion`.
L’alternative d’un ordre compact ne peut pas préserver les cases vides demandées ;
une liste ou un cache par icône ajouterait allocations ou pixels inutiles.
Les repères parcourent uniquement les cases visibles, dans une capacité de 64,
plus les cinq favoris ; au plus 69 contours, une surbrillance et cinq glyphes Plus,
sans nouveau flou et dans la limite existante de 8 192 commandes.
`control_reorder` vérifie les allocations CPU/GPU, le flou retenu, les inversions,
les annulations, le verrouillage et le retour au repos dans les trois profils.
Le codec rejette doublons, identités manquantes, inconnues et troncatures ;
OGDP/1–6 migre vers la même disposition visible, sans ajouter de droits.
Les surfaces applicatives utilisent les gradients par lignes existants, sans
cache, allocation, image plein écran ou nouveau shader. Leur opacité est un
choix visuel explicite, indépendant des profils et de leurs réglages d’accessibilité.

La barre d’accueil remplit sa largeur avant de passer à deux rangées : six
cellules de 72 unités dans un conteneur de 448 unités sur le viewport logique
de 480. La projection conserve douze cellules complètes au maximum et jusqu’à
quatre voisins découpés pendant le défilement. La fermeture retient donc seize
poses ; chacune ne contient que l’AppId et le rectangle d’icône nécessaires
au rendu. Les cibles tactiles et libellés sont recalculés par la géométrie
partagée. Cette représentation compacte fait passer les métadonnées de
fermeture de 1 160 à 984 octets, malgré quatre places de plus ; le plafond
de 1 280 octets reste identique. Les surfaces, capacités GPU et allocations
restent inchangées. La surface de verre plus large est un changement visuel
explicite, pas une revendication de gain de cadence.

Le relais fenêtre→icône utilise `composition::WindowPresentation` : 24 octets
de pose sur la pile, sans métadonnée persistante, nouvelle surface ou cache.
Les opacités partagent la courbe de révélation pure de `navigation`, également
employée par le lanceur. Un fondu croisé de 65 à 80 % de la réduction emploie
une seule courbe et deux opacités complémentaires, dont la somme reste 255 :
aucun creux où fenêtre et icône seraient toutes deux invisibles. Le contenu
privé et l’ombre sont absents dès 80 %, puis seule l’icône publique est composée.
Le chevauchement conserve une seule surface privée et une icône publique,
dans les budgets de commandes existants. CPU et GPU ignorent
la préparation et l’échantillonnage de la fenêtre lorsque son alpha est nul ;
une inversion qui la rend visible revalide sa clé avant réutilisation. La
limite d’icône de 256 unités demeure commune, sans agrandir les atlas. Le
cycle de vie et les effacements de sécurité restent indépendants du fondu.
`window_handoff_*` vérifie le seuil, les tailles d’origine, les pixels à froid
et retenus, le rejet d’une surface privée volontairement corrompue après le
seuil et l’effacement au verrouillage. `window_content_to_icon_handoff_*`
mesure les allocations CPU/GPU dans les trois profils. Les tests de recapture
comparent toute la pose visible, y compris quand elle est déjà l’icône.

Le centre de contrôle au-dessus d’une fenêtre partage le propriétaire des
surfaces de panneau : `task_pixels[..PIXELS]`/`SCENE` pour la source nette et
`modal`/`MODAL` pour son état filtré. Aucune capacité de pixels, texture ou
commande n’est augmentée. La clé couvre contenu, géométrie, profil, classe de
fond et révisions de sécurité/publication via `BackdropKey` et l’invalidation
de profil existante. La source exclut translation et fondu des contrôles ;
une inversion ou une reconstruction à froid ne change donc pas le fond.
Maximum et Équilibré filtrent une seule fois par source ; Low et contraste
renforcé emploient le repli public. Le CPU réutilise le mélange par lignes
fusionné, le GPU deux textures retenues et un voile, sans lecture GPU→CPU,
filtre par bouton ou cache supplémentaire. La transmission du verre composé
reste filtrée et les effacements privés précèdent la réutilisation ou le
verrouillage, y compris après une soumission GPU refusée.
Les tests `controls_private_*`, `controls_over_native_windows_*` et les
comparaisons CPU froid/chaud couvrent ces bornes, les inversions, les trois
profils, le contraste renforcé et le verrouillage. Le simulateur
`--controls-demo` exporte aussi `controls-contacts-motion` et
`controls-settings-motion` avec les scènes natives réelles.
`scripts/smoke_control_backdrops.py --gic 3 --graphics ramfb --screen 480x800`
exerce les gestes réels sur Contacts, Notes et Paramètres, puis compare les
pixels du contenu avant et après fermeture du panneau dans un QEMU jetable.

Sur le bureau PC, Supervision possède un fond global public : les fonds
`wallpaper`/`frost` existants sont mélangés par le parcours par lignes CPU ou
les textures GPU selon la motion Controls. Les fenêtres privées s'effacent par
leur fondu existant ; aucune capture ou nouvelle surface filtrée n'est créée.
Le verre des widgets et contrôles emprunte temporairement le seul fond filtré,
puis rend au header/dock leur paire publique ordinaire. La réouverture, le
profil et le thème ne créent pas de propriétaire de cache supplémentaire.
`pc_controls_global_backdrop_*` contrôle zéro allocation et aucun filtrage
additionnel pendant les poses/inversions CPU et GPU, dans les trois profils.
L'oracle PC compare les régions à une recomposition complète, le pixel de fond
hors cartes, le changement de thème, le contraste renforcé et le verrouillage.

L'extension du header PC et la migration de ses cinq favoris sont des géométries
pures dérivées de la motion Controls existante. Aucun état, tampon ou chronomètre
n'est ajouté. La surface unique remplace le panneau et le cadre des favoris ;
la grille et le pied sont clippés avant dessin à sa taille intermédiaire. Les
icônes migrantes sont peintes une fois au-dessus du header fixe, avec le même
rectangle pour les appuis. `pc_controls_paints_each_*` vérifie l'unicité des
glyphes GPU pendant le mouvement ; `pc_controls_extend_*` contrôle continuité,
bornes et alignements. Les tests de survol/ancien emplacement, l'oracle de pixels
et le parcours sans allocation couvrent aussi cette extension. La largeur bornée
des widgets est une décision de présentation PC ; ce n'est pas une baisse de
résolution ni une revendication de FPS physiques.

Le groupe de recherche PC projette six rectangles et une progression depuis
la motion existante : aucune capacité persistante, surface ou minuterie n'est
ajoutée. L'heure et le champ reçoivent le même instant de rendu. Le bouton de
clavier et la fermeture réservent leur place avant apparition ; une infobulle
dont la géométrie ne correspond plus est retirée par le propriétaire de survol
existant. `pc_search_keeps_one_*` vérifie l'identité de la loupe GPU et ses
bornes à l'ouverture/fermeture, `pc_header_search_*` le focus, les actions et
la réouverture en Accueil, Applications et Supervision. L'oracle compare aussi
ces poses CPU à froid/chaud, les inversions, le clavier et le verrouillage dans
les trois profils ; le test sans allocation inclut le champ de Supervision.

Le retour d’authentification ajoute 56 octets de métadonnées publiques à la
présentation du verrouillage (184 octets au total). Le propriétaire conserve
un état et un `navigation::Motion<i32>` ; aucune coordonnée ou sélection privée
n’est copiée. Les neuf points sont recalculés depuis la grille publique. Cette
borne remplace l’alternative d’une capture du champ, qui retiendrait des pixels
de schéma et ajouterait une surface. Les arcs entiers réutilisent le vocabulaire
de l’installation ; le verre échantillonne le fond public existant. La limite
GPU de 8 192 commandes, les capacités de pixels et les effacements privés
restent identiques. Les tests `authentication_feedback` couvrent froid/chaud,
succès rapide, refus, annulation et comparaisons avec reconstruction complète,
sans allocation au rendu ou pendant les gestes. Le chronomètre de présentation
ne modifie aucune échéance ni aucun paramètre d’authentification du superviseur.

Le déverrouillage rotatif est retiré de `gen-system`, de la dérivation locale,
de l’installation et du verrouillage UI, ainsi que des outils et aperçus. Le
schéma reste la méthode native ; PIN et phrase conservent la lecture des profils
existants. Les identifiants persistés 0, 1 et 3 sont inchangés ; 2 est réservé
et refusé avant KDF, sans conversion automatique d’un ancien volume. Le
chiffrement, ses paramètres, les enveloppes de récupération et les effacements
restent identiques. La table géométrique de 800 octets appartient désormais à
`components/orbit_points.rs`, pour les arcs communs, sans duplication ni nouveau
tampon. Les reconnaisseurs et buffers de saisie du mécanisme retiré sont supprimés.
Les tests contrôlent le refus de l’identifiant retiré, la rotation PIN→phrase
et PIN→schéma avec conservation des données, l’accès aux anciens profils et
le parcours QEMU de création/confirmation/récupération/redémarrage par schéma.

Les plafonds CPU excluent le framebuffer physique, les ressources GPU et les
scènes applicatives : ces ressources possèdent leurs propres budgets. Le plan
HAL et le budget réellement demandé par l'UI doivent être égaux ; les essais
de démarrage comparent aussi le calcul Python au résultat Rust. Toute extension
de budget doit mettre à jour les propriétaires concernés et expliquer le coût
sur le matériel le plus contraint. Ne pas compter une nouvelle surface seulement
dans le simulateur, en oubliant la réservation du noyau.

Les métadonnées d'intégration signées sont allouées à l'import/restauration,
jamais au rendu. Pour chaque app : deux sources SVG de 1 536 octets maximum,
deux listes de 96 segments de 24 octets, huit déclarations d'action et trois
paramètres par déclaration. Le manifeste complet conserve son plafond de 4 Kio.
Les segments utilisent une croissance bornée à 96 éléments ; les instantanés
du registre et la projection UI partagent les extensions immuables par `Arc`.
Les parents natifs ont un propriétaire séparé, `state/native_routes.rs` :
Les clés lient AppId, empreinte de paquet et génération d’instance (4 608 octets
de clés dans le catalogue UI borné à 64 apps). Le contenu représente
48 scènes maximum sur mobile, 96 en mode desktop explicite, de 4 048 octets sur
la cible hôte testée, et au plus une scène sortante temporaire hors des parents
lors d’un retour (4 064 octets avec les compteurs `Arc` sur 64 bits). Les scènes
courantes existantes ne sont pas comptées deux fois. Le cache est LRU sur quatre
apps mobile ou huit desktop, alimenté uniquement aux changements
de scène validés ; dépassement de profondeur ou parent inconnu supprime l’aperçu
plutôt que de fabriquer un écran. `PrivateScene::drop` efface son contenu, et
verrouillage/révocation effacent les historiques. Une simple mise à jour de
contenu ne remplace pas la clé d’identité de la route. Les positions de défilement
retenues utilisent la même clé d’app et de génération, avec 12 couples
`(route u16, position i32)` par app (384 octets mobile, 768 desktop).
Elles sont remises à zéro avec les historiques lors d’une révocation et ne
contiennent aucun texte privé. Le montage Communication réutilise ces scènes,
leurs transitions et le défilement commun ; il ne crée aucun tampon de pixels.
Ses projections conservent les plafonds de 3 Kio, requête 64 octets et scène
4 Kio / 32 nœuds. Les routes typées sont des états de présentation en mémoire ;
les formats persistants et l’ABI restent inchangés.

`action_navigation_budget` mesure les scènes pleines (tous les nœuds/96 caractères)
à 12 niveaux : **0 allocation/reallocation** pendant suivi/annulation/dessin CPU,
**0 flou supplémentaire** sur un fond stable. Le coût maximal retenu est une
capacité, pas une réservation systématique pour toutes les apps. Ces contrôles
ne mesurent pas un gain de FPS matériel.

Il n'y a ni texture par app ni nouvelle surface plein écran. Les autres objets
répétés (événements, actions tactiles et files) gardent leur budget antérieur.
`app_icons` teste aussi le centrage Q8, les bornes CPU/GPU et l'absence
d'allocation de ce nouveau chemin, indépendamment de la définition.

`crates/ui/tests/performance_contracts.rs` instrumente l'allocateur **hôte de
test uniquement**, avec compteurs par thread. Les buffers et les scènes
applicatives sont créés avant la mesure ; les fonctions de rendu sont mesurées
à froid puis pendant les transitions, dans les trois profils. Le test couvre
accueil, widgets, catalogue, clavier, contrôles, rails des tâches vivantes, paramètres et veille.
Les tests d'invalidation et de comparaison avec reconstruction complète restent
dans `compositor_tests.rs`. Ajouter une nouvelle branche coûteuse exige d'étendre
le parcours correspondant, sans déplacer son travail hors de la zone mesurée.

## Compilation des tests hôte

Le profil `test` conserve le code OGEN sans optimisation, les assertions de
debug et les contrôles de débordement. Ses dépendances externes sont compilées
avec `opt-level = 2`, **également avec assertions et débordements contrôlés**.
Cela évite que les migrations et restaurations multiplient le coût de boucles
cryptographiques non optimisées pendant la validation. Aucun algorithme,
paramètre, nombre de tours, coût KDF, délai de sécurité ou assertion de test
n'est réduit. Les profils de production et la configuration des images ne
changent pas.

Les métadonnées `cargo test --no-run --message-format=json` permettent de
vérifier ces options effectives par dépendance. Une durée de test ainsi réduite
est un gain d'outillage, pas une mesure de CPU, de GPU ou de FPS d'OGEN. Les
tests de budget de travail, de pixels et d'effacement restent obligatoires.
Une grosse fixture doit toujours séparer ses phases possédées plutôt que
relever la pile du harness ; l'optimisation des dépendances ne remplace pas
cette règle.

## Validation selon le changement

**Présentation CPU régionale.** Le bureau conserve sa référence privée dans
le tampon modal existant. Une ligne identique coûte une comparaison en RAM.
Sur une ligne modifiée, la comparaison des extrémités peut élargir le transfert
de 31 pixels logiques par côté. Le filtre inclut ensuite ses voisins bilinéaires.
La limite reste 16 régions, avec reconstruction complète en cas de dépassement.
La liste temporaire des rectangles natifs occupe 512 octets sur une cible
64 bits. Un périphérique à transfert asynchrone reçoit une seule soumission
englobante ; le BSP GOP synchrone traite les régions séparément. Le test
`pc_window_motion_snap_feedback_and_security_match_full_recomposition`
reconstruit l'écran depuis les seuls pixels annoncés à chaque pose et le
compare à la composition froide, jusqu'au verrouillage.

Le filtre horizontal partagé exploite les phases Q8 périodiques aux densités
exactes 3:2 et 9:4. Les bords, les fragments de groupe et les autres densités
utilisent la carte globale. Les noyaux d'architecture conservent la priorité.
`gen-hal/tests/scale_kernel.rs` vérifie les arrondis par canal et les clips
décalés par rapport à la phase d'origine.

```sh
source scripts/env.sh
make verify-core
make fmt
# Clippy ciblé ; make lint couvre aussi les noyaux de test GICv2/GICv3.
cargo clippy --offline --locked -p gen-ui -p gen-hal -p gen-graphics --all-targets -- -D warnings
```

`make verify-core` lance les contrôles de dépendances, les tests des fondations
graphiques, les tests de ressources et les tests des outils de contrôle.
`make verify` les inclut via le contrôle d'architecture et ses suites hôte
complètes. Ces commandes sont hors ligne et réutilisent le cache Cargo habituel.
Elles servent aussi de points d'entrée pour une CI ; aucun service CI distant
ou protection de branche n'est configuré automatiquement.

| Changement | Vérification complémentaire |
| --- | --- |
| Algorithme de pixels, interpolation, cache | référence portable, clips/extrémités, source changeante, froid/chaud, comparaison CPU avant/après |
| SSE2 x86-64, transfert GOP ou cadence PC | `cargo test -p gen-hal --test x86_native`, `python3 scripts/smoke_pc.py --el0 --features device-deadline-selftest` et transitions réelles Applications / centre de contrôle selon [le protocole PC](pc-desktop.md) |
| SIMD ARM64, routine native, échelle HAL | `python3 scripts/smoke_cpu_scaler.py --gic 3` : pixels et état CPU aux entrées EL1/EL2 |
| Rails, surfaces, fenêtres, gestes | `scripts/smoke_launcher_space.py`, `scripts/smoke_exit_gestures.py` et `scripts/smoke_tasks.py`, avec `--gic 3 --graphics ramfb --screen 480x800` |
| Géométrie ou comptabilité mémoire | `python3 scripts/smoke_displays.py --gic 3` ; inclure une définition haute et les bords du viewport |
| Shaders, enregistrement GPU | `scripts/check_gpu_shaders.py`, comparaison GPU `scripts/compare_composition.py`, essais du backend concerné |
| Politique graphique, énergie ou verrouillage | `scripts/smoke_graphics_modes.py`, `scripts/smoke_system_power.py`, tests de sécurité concernés |
| Portage ou transfert physique | contrôles du BSP, puis Rendu/Échelle/Transfert sur ce périphérique ; preuve conservée dans son dossier |

Choisir les vérifications pertinentes et les compléter lorsqu'un échec ou une
modification le justifie. Les tests QEMU utilisent des sessions jetables, avec
`GEN_OS_DISK` et `GEN_OS_NETWORK` non définis. Les tests génériques n'effectuent
aucune opération USB et ne déclenchent aucune installation sur matériel.

Les parcours UI attendent `BOOT_READY` avant de lire la géométrie publique avec
`GuestUi`. Ils utilisent le catalogue courant de Paramètres et les positions
projetées des contrôles et widgets. L’accessibilité est une page native ;
l’isolation des raccourcis se vérifie sous le véritable panneau qui la recouvre.
La grille à quatre colonnes se teste en mode édition, avec poussée des cartes
occupantes, plutôt qu’en réutilisant les coordonnées et permutations de l’ancienne grille.

## Comparaison CPU reproductible

Avant une optimisation, compiler et conserver les binaires de référence
`render_cost` et `material_cost`, sans recopier tout `target/`. Noter les options
de build, la définition logique, la révision des sources et la machine. Compiler
ensuite le candidat avec les mêmes options. Exécuter les binaires conservés en
alternant **référence, candidat, candidat, référence**, sur le même CPU si
possible, sans compilation ni QEMU concurrent pendant la mesure.

Chaque exécution de `render_cost` reçoit un chemin JSON puis
`--retained --verify-pixels`. L'empreinte de chaque image est calculée hors
chronométrage. Exemple de comparaison des quatre rapports obtenus :

```sh
python3 scripts/compare_cpu_reports.py \
  --baseline artifacts/perf/before-0.json artifacts/perf/before-3.json \
  --candidate artifacts/perf/after-1.json artifacts/perf/after-2.json \
  --output artifacts/perf/comparison.json
```

Le comparateur conserve le schéma 1 historique avec les trois profils et les
quatre scènes `library`, `keyboard`, `recents`, `window`. Le schéma 2
`continuity-v1` exige les quatre nouvelles scènes décrites plus bas, ainsi que
des dimensions logiques et un `scene_invalidation_owner` identiques. Les deux
formats ne peuvent pas être mélangés ; aucun nom de scène n’est traduit. Dans
les deux cas, les rapports doivent être retenus
(`forced_scene_invalidations=false`), avec les mêmes paramètres de charge et
des empreintes de pixels présentes et identiques entre toutes les répétitions.
Une référence instable, une scène manquante ou une
augmentation des pixels endommagés fait échouer le contrôle. Une diminution du
travail est admise si les images finales sont conservées. Ce contrôle exact
concerne les optimisations algorithmiques ; une refonte visuelle intentionnelle
nécessite une référence revue pour les scènes modifiées.

Le rapport conserve la médiane des temps moyens et des p95 de chaque répétition,
ainsi que les empreintes SHA-256 des fichiers d'entrée. Une hausse de plus de 5 %
de l'un des deux temps est signalée pour examen. Ce seuil n'efface ni les valeurs
brutes ni les plus petites variations ; il n'est pas une promesse de FPS. Sur
une machine de benchmark contrôlée, `--fail-on-regression` en fait aussi un
critère bloquant (`--threshold-percent` règle sa tolérance). Les tests ordinaires
n'échouent pas selon la charge momentanée de l'ordinateur.

Ne pas reconstruire la référence après modification, choisir seulement le
meilleur essai, comparer des profils différents ou additionner les gains de
primitives avec ceux de scènes qui les utilisent déjà. Les chiffres hôte
excluent le transfert et l'affichage physique ; les mesures de l'appareil sont
nécessaires pour annoncer un gain utilisateur sur cet appareil.

### Préparation GPU et mouvements horodatés (GPU20)

Une couverture publique ordinaire invalide les métadonnées privées et émet
leurs effacements ordonnés, sans invalider le flou public du fond. Une perte
GPU, un changement de profil ou une nouvelle époque de sécurité conserve
l'invalidation complète. Le fond est chargé une fois à l'initialisation du
backend ; tout futur remplacement doit invalider sa clé.

Le superviseur prépare au plus une scène pendant que le backend termine ses
images précédentes. `PreparedScene` possède une copie bornée des métadonnées de
`SceneRenderer`, sans pixels ni scène applicative. La même arène de 8 192
commandes est réempruntée à la soumission. Seul `submit` réussi valide les caches
et les effacements ; `Busy` conserve la préparation. Une nouvelle entrée,
publication, révision de contenu, époque de sécurité ou qualité rend cette
préparation obsolète. Une animation préparée depuis plus d'une période est
recomposée avant soumission. L'attente ne réenregistre pas la scène à chaque
passage. Le verrouillage abandonne immédiatement la préparation et conserve
l'ordre d'effacement existant.

Le présentateur natif distingue la sortie disponible pour **rendre** de
l'autorisation de **changer l'adresse affichée**. Pendant un échange vivant,
les deux lecteurs, ancien et nouveau, restent réservés ; seule la troisième
sortie peut recevoir un rendu. Une seule exécution GPU est active, deux images
au plus sont soumises, et un résultat terminé peut attendre le présentateur.
La publication reste sérialisée, avec les deux événements de fin d'image frais
requis avant réutilisation. Révocation, arrêt et incertitude retirent ces droits.
Aucune nouvelle texture, surface de sortie ou arène GPU n'est créée.

Les fonds retenus suivent leurs sources : heure civile, politique, publications,
secondes des widgets, catalogue et préférences. La composition Home/rails ne
conserve plus de bitmap de page aplatie ; elle réorganise directement les
éléments. Les fonds de panneaux et vues privées conservent leurs clés complètes ;
les effacements de sécurité ne dépendent jamais de la réutilisation graphique.

`InputSample` transporte l'heure monotone de **collecte**, si le pilote la
connaît. Un lot VirtIO sans horloge capteur partage une seule heure : aucune
vitesse n'est inventée entre rapports simultanés. Les pilotes anciens peuvent
rester non horodatés. La file garde 64 événements et sa voie prioritaire
alimentation/annulation ; elle n'est pas agrandie pour cacher une saturation.
Seule la reconnaissance de mouvement utilise cette heure. Les actions,
l'authentification, les délais de sécurité et les départs d'animation restent
liés à l'heure de distribution.

La primitive `motion::History` conserve huit points espacés d'au moins 16 ms,
plus le dernier, sur une fenêtre de vitesse de 100 ms. Les pages, le volet,
les listes et le retour latéral l'utilisent. Un temps identique ne crée pas de
vitesse ; une inversion abandonne l'ancienne direction et une interruption de
plus de 100 ms abandonne l'élan. La sortie d’application confirme un retour au
parent d’origine après 48 unités de levée, quelle que soit la vitesse ou la
pause ; aucun délai ne révèle une autre destination. Les événements coalescés
conservent cette même destination. Un balayage vertical de panneau de 28 unités et
650 unités/s peut atteindre sa destination ; les seuils lents de 60/65 unités,
les clics, annulations et mouvements réduits gardent leurs contrats.

Budgets fixes, mesurés sur l'ABI hôte 64 bits : `PreparedScene` 1 200 octets
(`SceneRenderer` 1 104), `InputSample` 32 et `EventQueue<64>` 2 120 octets.
Chaque historique commun occupe 160 octets ; les sept propriétaires de défilement,
la pression de page, le retour latéral et le volet en contiennent au plus dix.
Ce sont des métadonnées intégrées aux propriétaires, sans allocation par frame
ou mouvement. Les deux histogrammes supplémentaires coûtent 304 octets ;
les compteurs de travail sont des entiers bornés. Les vérifications ELF ARM64
et de pile portent sur l'image compilée, indépendamment de ces tailles hôte.

`GRAPHICS_WORK` expose les préparations abandonnées, le temps écoulé de préparation, les
commandes, effacements, flous et la somme des rectangles logiques clippés
(avec recouvrements). Cette somme n'est pas un compteur de fragments GPU.
`GRAPHICS_DISTRIBUTION` conserve p50/p95/p99 par bornes d'histogramme et maximum.
La comptabilité des commandes est calculée une fois pendant la préparation ;
sa validation après soumission ne parcourt plus les commandes. Le temps de
cette validation est conservé séparément. L'âge de préparation correspond à
l'attente avant la soumission, pas au délai jusqu'à l'affichage. Le comparateur
rapporte **toute** préparation aux images soumises, y compris le travail
spéculatif abandonné. Les compteurs mesurent du temps monotone écoulé, incluant
les interruptions et l'ordonnancement de l'hôte QEMU, pas des cycles CPU purs.
L'ancienne référence ne mesure pas séparément la validation après soumission :
son absence ne vaut pas un coût nul comparable. La complétion d'une soumission
n'est pas son affichage physique ; GPU20 la mesure depuis la soumission, alors
que l'ancien compteur incluait aussi la préparation.

Les résultats hôte et QEMU restent dans `artifacts/gpu20/` et les rapports
comparatifs `artifacts/*gpu20*.json`. L'observation RFB pendant les interactions
cherche les captures noires mais n'observe pas toutes les frames ; son intervalle
maximal est enregistré. Elle complète les pixels de référence, les contrats de
propriété et les essais de fermeture. Les FPS et la stabilité sur tablette
exigent toujours une qualification Device Lab de la candidate figée.

Comparaison hors ligne du 13 novembre 2026, référence GPU19 conservée avant
modification, 480×800, High/120 Hz aux deux extrémités de chaque mesure : cinq
répétitions alternées par parcours, sans compilation ou autre QEMU concurrent.
Les nombres ci-dessous sont les médianes des étapes communes instrumentées
(préparation, encodage, transfert et publication), en microsecondes par soumission.
La comptabilité supplémentaire du candidat reste visible dans le rapport brut.

| Parcours | GPU19 | GPU20 |
| --- | ---: | ---: |
| Balayages du lanceur | 230 | 252 |
| Clavier de Notes | 572 | 591 |
| Défilement des six applications récentes | 390 | 422 |
| Deux ouvertures/fermetures tactiles du menu d'alimentation | 383 | 374 |

La moyenne des quatre médianes augmente de **4,1 %** ; ce résultat ne démontre
pas un gain global de temps CPU. Les cadences de soumission restent comparables.
Le menu évite deux recalculs de flou sur trois dans chacune des cinq répétitions.
Le coût supplémentaire de préparation et de métadonnées est conservé pour
permettre la préparation transactionnelle et le chevauchement natif ; son
bénéfice sur les FPS de la tablette reste à qualifier. Les distributions et
les cas défavorables sont conservés dans
`artifacts/pipeline-gpu20-final-480x800-gic3.json`.

Les douze scènes réellement déverrouillées et positions intermédiaires ont
les mêmes pixels stables que GPU19 (écart maximal 0/255, hors les zones
dynamiques explicitement exclues). Les 37 parcours interactifs de sécurité,
notifications, contrôles et alimentation passent sous QEMU. L'observateur RFB
ne relève aucune capture noire sur 1 256 captures, avec un intervalle maximal
de 38,34 ms : cette observation ne couvre pas toutes les images et ne remplace
pas la vérification physique. Les premiers rapports de comparaison qui avaient
mesuré une couverture verrouillée sont marqués invalides ; seuls les rapports
`gpu20-final` portent cette conclusion.

### Mises à jour applicatives et Gen-UIX

Le cache typographique actif est borné à **32 Kio**, sans allocation au dessin
ni dans les mises à jour gestuelles. Sur l'ABI hôte 64 bits, ses 32 emplacements
et son propriétaire occupent **22 584 octets** ; les compteurs applicatifs
occupent 48 octets et la région en attente 20 octets supplémentaires. Les
avances, coupures de ligne et positions dérivées sont privées : leur destruction
les efface avec `zeroize`. Le cache est libéré au retrait de la scène, au
verrouillage et à la révocation. Les atlas de polices sont immuables ; largeur,
texte et style invalident les mesures correspondantes. Les profils actuels ne
modifient pas les métriques de police.

La rétention applicative GPU n'ajoute aucune image. L'admission après deux
présentations correspondantes et la clé de propriétaire portent `SceneRenderer`
à **1 344 octets**, `PreparedScene` à **1 440 octets** sur cette ABI, soit 240
octets supplémentaires chacun par rapport aux tailles GPU20 documentées plus
haut. Les effacements privés, la validation transactionnelle et les limites de
8 192 commandes restent inchangés.

`ui stats` expose `APPLICATION_WORK` : scènes reçues, identiques, locales,
structurelles, préparations/réutilisations de mesures et constructions/
réutilisations de la surface GPU. Les réutilisations de texte comptent celles
de l'admission, pas chaque glyphe dessiné. `ui stats-reset` remet ces compteurs
à zéro sans invalider les caches.

`application_cost` complète `render_cost` avec les scènes identiques et les
mises à jour répétées de texte/progression. Il force 96 présentations par
scénario pour comparer le coût du même travail ; en fonctionnement normal, une
scène identique n'impose pas de nouvelle frame. Les empreintes de chaque image
sont calculées hors chronométrage. Comparer en ABBA sur le même CPU, sans
compilation ou QEMU concurrent ; conserver moyenne, p95, p99, régions et commandes.
Ces microcharges ne mesurent ni le temps des services, ni les fragments GPU,
ni les FPS du panneau physique.

Les tests de composition comparent les régions au rendu complet pendant les
remplacements de texte superposé, la saisie UTF-8, le défilement devant le
clavier, le curseur, les notifications, l'alimentation et la révocation. Les
tests de préparation comparent aussi l'ordre exact des commandes du corps
applicatif entre chemin direct et surface retenue, y compris l'abandon sur
`Busy`. Un retour gestuel maintenu ou une réponse parent encore attendue ne
peuvent pas être remplacés par une surface applicative figée. Une scène
identique au repos ne réveille pas le rendu. Les contrats d'allocation couvrent
saisie, curseur et préparation GPU.

La comparaison hôte du 14 novembre 2026 conserve les exécutables antérieurs et
les rapports alternés dans `artifacts/uix-fluidity/` ; `summary.json` relie les
mesures, les empreintes et les journaux. À 480 × 800, pour chacun des trois
profils et 96 présentations forcées, les 864 empreintes CPU par passage sont
identiques avant/après :

| Microcharge | Temps CPU moyen, variation | Commandes GPU, avant → après | Pixels redessinés CPU, avant → après |
| --- | ---: | ---: | ---: |
| Texte local changeant | −94,16 à −94,30 % | 40 476 → 40 476 | 36 864 000 → 2 025 600 |
| Progression locale | −90,18 à −90,30 % | 39 743 → 39 743 | 36 864 000 → 2 025 600 |
| Scène identique, rendu forcé | −1,05 à +0,78 % | 42 816 → 2 158 | 36 864 000 → 36 864 000 |

La préparation CPU des commandes de la scène identique diminue de 85,29 à
86,71 %. Ce résultat ne mesure pas leur exécution GPU. Le p99 reste sensible
aux images complètes nécessaires aux changements globaux : sa réduction est
de 21,58 à 35,53 % pour le texte, de 14,49 à 26,11 % pour la progression.
Ne pas lui attribuer le gain du temps moyen.

Les douze parcours `render_cost` existants gardent aussi leurs pixels et
compteurs de travail. Deux p95 défavorables du deuxième passage candidat sont
conservés ; une paire référence/candidat complémentaire donne des médianes sur
trois passages sans dépassement du seuil de revue de 5 %. Tous les extrêmes
restent dans les rapports. Les vérifications QEMU utilisent RAMFB ; la liaison
des shaders utilise llvmpipe. L'absence de nœud `/dev/dri` empêche ici la
comparaison des pixels du backend VirGL. FPS, latence GPU et consommation
physiques restent à mesurer ; aucun périphérique n'est flashé par ces contrôles.

### SVG2 et atlas système

Les limites nouvelles et leur coût exact sont décrits dans [SVG natifs](svg.md).
Le plan de rasterisation retient au plus une ressource immuable dans son scratch,
avec toutes les entrées de préparation dans sa clé. La publication d'une scène
inchangée ne doit pas affamer les travaux de quatre lignes, ni réactiver une
animation réduite/statique. Les tests de `crates/vector/tests/retained.rs` couvrent
les changements de source, taille, temps, couleur, visibilité et révocation ;
`repeated_app_scenes_keep_vector_progress_and_reduced_motion_idle` vérifie ce
contrat à la frontière UI, allocation de scène exclue de la cadence graphique.
Le test `signed_vector_preparation_and_cpu_gpu_frames_allocate_nothing_after_admission`
couvre préparation incrémentale, publication, dessin CPU/GPU sans allocation,
dommages locaux comparés à une reconstruction complète et révocation. Le
scratch est réservé à l’entrée de la vue, pas dans les gestes. Les nouveaux
champs OGSC/6 ajoutent 96 octets par scène : 192 384 octets pour les 48 parents
maximum, hors compteurs Arc ; aucun nouveau bitmap de transition.

### Composition continue du lanceur et Communication

`launcher_space::LauncherLayout` est le propriétaire commun des rectangles
de dessin et d’interaction. Le suivi Q10 horizontal et vertical ne retient
aucun bitmap supplémentaire. Les caches GPU des anciennes pages aplaties sont
retirés ; atlas, matériaux, surfaces applicatives et leur révocation sont
conservés. Le profil mobile conserve 16 Mio pour le compositeur CPU et son image,
64 Kio pour le cache optique et 8 192 commandes GPU. Les dossiers superposent
au plus deux niveaux pendant leur transition ; les tests couvrent deux niveaux
pleins, pas uniquement une bibliothèque vide.

La projection Communication appartient à l’UI, porte huit contacts au maximum
et reste sous 3 Kio ; chaque requête typée reste sous 64 octets. La complétion
possédée peut être allouée hors cadence graphique. Les générations monotones
rejettent les réponses périmées. La projection et les enregistrements temporaires
effacent leurs données à la révocation/destruction ; les données persistantes
restent accessibles exclusivement par le service de leur propriétaire.
Le codec OGBA conserve son tampon de 2 Kio. Les fonctions de chargement et
d’enregistrement EL0 restent hors ligne (`inline(never)`) afin que ce tampon
ne reste pas empilé avec la composition de scène dans la pile gardée de 16 Kio.

La primitive commune de masque redimensionné garde un scratch fixe de 256
échantillons par ligne. Elle clippe avant de lire la source, conserve le chemin
1:1, les proportions et les arrondis de référence. Les tests CPU confrontent
les masques non carrés, les clips et les opacités à la référence bilinéaire ;
les scènes GPU gardent leurs limites. Les tests d’allocation couvrent les caches
froids, les inversions de geste, les réponses tardives et le verrouillage.
Les pixels retenus sont comparés à une reconstruction fraîche de la même scène,
y compris pendant Communication et le retour du centre de contrôle.

Les références compilées antérieures et les journaux sont conservés dans
`artifacts/launcher-refactor/`. Le nouveau dessin diffère volontairement de
l’ancien : les empreintes avant/après ne sont donc pas un critère d’identité
visuelle du lanceur. Les mesures hôte restent séparées des parcours ARM64
`smoke_launcher_space.py`, `smoke_tasks.py`, des résolutions,
des profils et de l’alimentation. Aucune de ces mesures n’établit les FPS d’une
tablette physique.

Le relevé antérieur `artifacts/launcher-refactor/performance-pinned-summary.json`
compare deux passages par version,
dans l’ordre ABBA, sur le cœur hôte 2, à 480 × 800, avec les trois profils,
les mêmes options et sans compilation concurrente. Les primitives inchangées
conservent toutes leurs empreintes de pixels (coût moyen entre −4 % et +2 %).
Les récentes conservent également leurs pixels et un coût moyen entre −0,2 %
et +2,3 %. La nouvelle composition a un coût : selon le profil, bibliothèque
+7 à +50 %, recherche/clavier +41 à +50 %, ouverture/fermeture de fenêtre
+18 à +26 %. Les moyennes mesurées vont de 0,37 à 1,43 ms par rendu ; le p95
maximal vaut 2,24 ms. Ces résultats ne constituent pas un gain de vitesse
du lanceur et ne mesurent ni le temps GPU ni la présentation physique. Le test
appelle explicitement le rendu à chaque pas ; il ne représente pas les réveils
au repos, où la nouvelle recherche ne maintient plus d’animation décorative
continue. Les premiers passages non épinglés et leurs variations restent
conservés, sans sélection des seuls résultats favorables.

Les scénarios QEMU de données utilisent exclusivement des disques jetables.
Un coffre local sans compte OGEN vérifié reste une session invitée : les
brouillons survivent à la fermeture d’une app, mais pas au redémarrage de la
session. Le test matériel simulé vérifie cet effacement ; la persistance et
l’isolation entre comptes vérifiés sont exercées dans les tests du runtime.


### Continuité de l’accueil, des rails, des contrôles et de la recherche

La référence de cette passe a été conservée avant édition dans
`artifacts/continuity-refactor/baseline/`. La refonte remplace le parcours
Récents par la projection des tâches vivantes et change les surfaces de
recherche, Communication et contrôles. Ces images ne sont pas comparables
pixel à pixel aux anciennes scènes comme une optimisation à rendu constant.
Les relevés historiques ci-dessus décrivent leurs versions de référence.

`render_cost` émet désormais le contrat **`continuity-v1`**, schéma 2, avec
quatre identités distinctes : `controls-morph-v1`, `launcher-rail-v1`,
`communication-direct-v1` et `folder-search-v1`. Chacune comprend 240 pas de
16 ms, répétés cinq fois dans les trois profils. Les ouvertures, fermetures et
inversions utilisent les APIs ordinaires ; la complétion d’une scène possède
son allocation hors de la section chronométrée. Le froid est rapporté
séparément. Moyenne, p50, p95, p99 et maximum restent accompagnés des images
rendues, pixels endommagés et passes de flou. L’empreinte optionnelle de chaque
image est calculée hors chronométrage. `--retained` conserve la politique de
dommages ; sans cette option, chaque pas invalide uniquement les caches du
renderer par `Renderer::invalidate_scene_cache()`. Les deux traces conservent
le même état de geste. `UiState::invalidate()` est une annulation sémantique
des entrées, utilisée notamment par la sécurité : elle ne convient pas à cette
référence de pixels. Le champ `scene_invalidation_owner` distingue ces
conditions de mesure. Le premier comparatif erroné est conservé dans
`cost/invalid-input-cancellation/`, exclu des résultats de validation.

`material_cost` garde les treize primitives historiques sous
`material-primitives-v1`. La microcharge supplémentaire
`continuity-controls-cluster-v1` couvre les matériaux de la grille 4 × 3 et
de la batterie de 168 unités. Son coût n’est ni celui du panneau complet,
ni une économie à ajouter aux temps de `render_cost`. Un comparateur doit
apparier le nom et le contrat de trace, le profil, la définition et les
options. Le comparateur historique ne peut pas renommer les nouvelles scènes
pour les faire passer pour les quatre anciennes.

| Vérification de cette passe | État de mesure |
| --- | --- |
| Comparaison CPU ABBA des treize primitives historiques | Onze empreintes inchangées ; les deux verres changent volontairement de pixels. Rapports `cost/material-{a1,b1,b2,a2}.json` conservés |
| Coûts absolus `continuity-v1`, trois profils, froid et chaud | Mesurés sur la candidate finale ; voir tableau et `cost/render-retained.json` |
| Pixels retenus contre reconstruction complète, inversions et verrouillage | 12/12 empreintes complètes identiques ; état du geste et effacements privés vérifiés séparément dans les tests du compositeur |
| Parcours interactif QEMU et cycles de vie signés | Réussis en ARM64/GICv3, RAMFB ; grands formats 1 200 × 2 600 et 1 600 × 4 000 également exercés |
| GPU/VirGL et présentation physique | Non mesurés sur cet hôte sans `/dev/dri` |

Les quatre passages de matériaux sont épinglés au CPU 2 d’un i7-11800H,
sans compilation ni QEMU concurrents, avec 20 échauffements et 200 échantillons
par primitive. Sur les onze primitives à pixels identiques, les médianes des
moyennes varient de −1,26 % à +7,92 %. Le texte présente le cas défavorable :
0,064 à 0,069 ms en moyenne, p95 de 0,067 à 0,095 ms (+41,85 %). Les anneaux
présentent +3,61 % en moyenne et +5,65 % au p95. Le premier passage, conservé
dans `cost/pre-final-build/`, avait aussi un p95 des cartes à +10,10 % ; ces
variations restent visibles et aucun gain global n’en est déduit. Les deux
charges de verre finales passent de 2,479 à 2,848 ms et de 3,200 à 3,688 ms
en moyenne (+14,88 % et +15,24 % ; p95 +13,11 % et +15,63 %).
C’est le coût du rendu optique enrichi dans ces microcharges ; leur résultat
visuel change et elles ne démontrent pas une optimisation à pixels constants.
Ces temps ne s’additionnent pas aux coûts des vues complètes et ne mesurent
pas les FPS présentés par un GPU.

| Profil, 480 × 800 | Moyenne par rendu des quatre traces | P95 des quatre traces | Maximum conservé |
| --- | --- | --- | --- |
| Maximum | 1,458–1,703 ms | 2,192–3,868 ms | 5,607 ms |
| Équilibré | 0,644–0,709 ms | 1,045–1,492 ms | 1,861 ms |
| Low | 0,466–0,558 ms | 0,637–0,854 ms | 1,385 ms |

Ces charges appellent explicitement le renderer à chaque pas ; elles ne
simulent pas la cadence au repos du noyau. Les 14 400 pas chronométrés par
mode de reconstruction conservent leurs compteurs, p99 et maxima, avec
60 démarrages à froid rapportés séparément. Les fonds stables n'ajoutent
aucun flou pendant les traces. Le comparateur `compare_cpu_reports.py`
accepte les rapports retenus `continuity-v1` de même définition et contrat,
tout en gardant la lecture des rapports historiques sans les mélanger.

Les plafonds restent **0 allocation répétitive**, **64 Kio optiques**,
**16 Mio pour image logique et caches CPU mobiles** et **8 192 commandes GPU**. La
projection Home/rails emprunte les identités et n’alloue aucune miniature.
La projection locale de recherche occupe **5 168 octets** sur l’ABI hôte
64 bits, bornée à 6 Kio : 76 identités typées au maximum, clé de révision,
métadonnées publiques de douze widgets, capture tactile et contexte/défilement
de retour. Elle ne conserve aucun pixel et ne se reconstruit pas pour un
simple déplacement de curseur ou rafraîchissement système. Le token de session
séparé rejette la restauration d’une requête devenue obsolète.
L’ouverture des contrôles réutilise les caches existants ; l’heure, la
batterie, le logo et les raccourcis en mouvement ont une géométrie partagée et
un seul propriétaire visuel. Une clé de source couvre le contenu, le dossier,
la recherche, le montage applicatif, le profil et l’époque de sécurité dont
les pixels dépendent. Les tests doivent exercer un remplacement de source,
une inversion et un verrouillage pendant le geste, sans reporter le travail
hors de la zone mesurée ni supprimer l’effacement privé.

Les animations et la galerie sont produites séparément par `--launcher-demo`
avec les données synthétiques de `continuity-fixtures.json`. Leur export
supprime les PPM après conversion. Les traces QEMU sont jetables, sans compte
personnel ni périphérique physique. Une compilation, un GIF ou un temps CPU
hôte ne mesure pas les FPS présentés, la consommation ou la latence du tactile
sur une tablette.

Les outils GPU `benchmark_pipeline.py` et
`compare_application_composition.py` restent reproductibles avec leurs noyaux
conservés sous le contrat `legacy-recents-v1`. Ils refusent une candidate dont
le diagnostic n’expose plus la route historique. Ils ne peuvent pas produire
un rapport prétendument équivalent en exécutant l’accueil à la place d’une
commande disparue. Le présent chantier ne crée pas de nouvelle mesure GPU en
l’absence du backend matériel hôte.


## Refonte adaptative : verrouillage, édition et communication

Cette passe conserve sa référence compilée avant modification dans
`artifacts/uix-adaptive/baseline/`, la candidate dans `candidate/` et leurs
empreintes dans `measurement-environment.json`. La comparaison ABBA s’exécute
sur le CPU 2, sans compilation ni QEMU concurrents, à 480 × 800, avec les
mêmes options et traces `continuity-v1`. Chaque passage comporte 14 400 pas,
avec contrôle des pixels hors chronométrage et 60 rendus à froid distincts.
Les temps ci-dessous sont la médiane des deux moyennes et des deux p95,
respectivement ; les p99, maxima, froids et compteurs restent dans
`artifacts/uix-adaptive/design-cost-comparison.json` et ses huit rapports bruts.

| Profil | Trace | Moyenne candidate | Variation moyenne | P95 candidat | Variation P95 |
| --- | --- | --- | --- | --- | --- |
| Maximum | Contrôles | 1.939 ms | -14.40 % | 3.477 ms | -10.43 % |
| Maximum | Accueil/rails | 1.797 ms | -5.42 % | 2.783 ms | -3.04 % |
| Maximum | Communication | 2.683 ms | +40.29 % | 5.498 ms | +9.76 % |
| Maximum | Recherche/dossier | 2.218 ms | +4.54 % | 3.323 ms | +9.67 % |
| Équilibré | Contrôles | 0.658 ms | -8.47 % | 1.267 ms | +1.70 % |
| Équilibré | Accueil/rails | 0.603 ms | -19.32 % | 1.086 ms | -23.59 % |
| Équilibré | Communication | 0.958 ms | +16.26 % | 1.749 ms | -11.47 % |
| Équilibré | Recherche/dossier | 0.815 ms | +2.29 % | 1.230 ms | -8.18 % |
| Low | Contrôles | 0.530 ms | +3.74 % | 1.110 ms | +21.49 % |
| Low | Accueil/rails | 0.569 ms | +13.53 % | 0.892 ms | +34.34 % |
| Low | Communication | 0.526 ms | +10.56 % | 1.132 ms | +38.15 % |
| Low | Recherche/dossier | 0.641 ms | +10.39 % | 0.988 ms | +17.04 % |

Les pixels de ces douze scènes diffèrent volontairement de la référence :
la composition, les dates, la recherche et les propriétaires natifs ont changé.
Ces variations sont donc le coût de la nouvelle expérience, pas une preuve
d’optimisation à pixels constants. Communication en Maximum et les traces Low
coûtent davantage ; aucun gain global de fluidité matérielle n’est déduit.
Le plus grand p99 candidat vaut 8,033 ms et le maximum conservé 12,580 ms.
Les fonds stables ajoutent **zéro passe de flou** pendant ces traces.

Pour la candidate, les **12 empreintes retenues sont identiques à la
reconstruction intégrale** (`candidate-full-render.json`). Les quatorze
microcharges de primitives gardent aussi leurs pixels avant/après ; leurs
moyennes varient de −10,81 % à +0,92 %. Elles ne représentent pas le changement
de politique de transmission du verre composé, qui est testé séparément dans
les vues réelles. Aucun comparateur exact n’a été assoupli pour admettre la
refonte, et les variations des primitives ne s’additionnent pas à celles des vues.

Validation finale de cette passe :

- `make verify-core` : 591 tests Rust et 26 tests Python, sans test ignoré ;
  les suites Desktop, App Contract et Builtin Apps ajoutent 52 tests Rust.
- `make fmt`, Clippy sur les cinq packages modifiés et noyau ARM64/GICv3.
- QEMU RAMFB 480 × 800 : édition, création de catégorie/dossier, déplacement
  de widget, miroir des espaces, recherche, six identités EL0, défilement des
  tâches, Contacts/Messages/Phone intégrés et effacement privé au verrouillage.
- QEMU RAMFB 1440 × 3200 : verre, réglages de réfraction, capture du curseur
  hors de sa piste et contraste renforcé.
- QEMU avec coffre jetable : extinction, réveil verrouillé, isolation des
  entrées, annulation d’une authentification en cours et déverrouillage réussi.
- Deux régressions découvertes par les interactions sont couvertes : clic du
  rail Applications vers l’accueil et dernière image des transitions natives,
  sans dépendre du changement de seconde ni d’un nouveau geste.

Les journaux se trouvent dans `artifacts/uix-adaptive/`. Les galeries PNG/GIF
utilisent le vrai renderer et des données synthétiques ; leurs PPM ont été
supprimés après conversion. Les limites de métadonnées sont comptabilisées
plus haut ; aucun framebuffer ni cache plein écran n’est ajouté. Les surfaces
privées gardent leurs effacements au verrouillage/révocation. Cette validation
ne mesure ni les FPS présentés sur la tablette ni le backend VirGL matériel,
indisponible sur cet hôte.


## Recherche vide, communication interrompue et barre des tâches

Les transitions internes de Communication conservent au maximum seize identités
et leurs poses dans `ContentMotion`, avec l’horloge `Motion` commune. Le propriétaire
`Hub` occupe 432 octets pour cette option sur la cible hôte 64 bits ; lors de
cette passe initiale, `UiState` occupait 108 016 octets, soit 368 de plus que la
passe adaptative. Le budget actuel figure dans le tableau en début de document.
Aucun pixel, scène applicative ou payload privé n’est recopié dans cet historique.
Les scènes natives gardent leurs propriétaires, capacités et effacements.
Le test d’interruptions parcourt les huit fiches et les huit routes principales
ou natives à dix millisecondes d’intervalle : zéro allocation de rendu, zéro
flou supplémentaire du fond et un pic de 741 commandes sur les 8 192 disponibles
pour cette fixture. Ce chiffre concerne cette charge synthétique, pas les FPS
présentés sur matériel ni toutes les scènes applicatives possibles.

La barre horizontale d’accueil emprunte les 64 identités existantes. Le
défilement commun aligne les cellules de 72 unités ; le passage aux rails
verticaux conserve l’ancrage par identité. Le rail Applications inverse uniquement le rang de destination, calculé dans la projection commune ; le rail des widgets garde son ordre. La progression signée distingue les deux orientations pour restituer l’ancrage, y compris lors d’un passage direct entre les rails et après un bornage de défilement. Aucun tableau de tâches n’est inversé ou copié, aucune capacité ni surface n’est ajoutée. Le dessin et les appuis partagent
les poses interpolées, y compris pendant le retour d’une icône ou le déplacement
des voisines après une fermeture. Un glissement descendant capture une seule
identité ; la capsule Communication devient sa cible sans changer de rectangle.
Un dépôt hors cible annule, et le verrouillage efface la capture. Les deux
directions horizontales parcourent la barre, tandis qu’un geste montant ouvre
Communication même lorsque la barre déborde. Les tests couvrent les 64 capacités,
les deux latéralités, les cibles clippées, les retours et les interruptions.

Les dossiers se déploient dans une projection empruntée de l’arbre existant :
une pile locale de sept niveaux conserve le chemin, sans cloner le contenu.
Le propriétaire d’édition conserve aussi les poses du déploiement, avec 84
opacités de deux octets et la position de défilement. Les enfants entrants et
sortants suivent le même chronomètre ; une inversion repart de la pose visible.
Le coût du propriétaire passe de 14 840 à 15 000 octets après réorganisation,
sans deuxième arbre, scène, cache de pixels ou surface plein écran. Conserver
des vues complètes par dossier aurait dupliqué contenu et surfaces ; remplacer
toute la vue aurait perdu les repères visibles demandés.

La recherche latérale vide laisse le propriétaire du contenu actif. La position
source est retenue au début du filtrage, puis restituée à l’effacement ; aucun
cache ni tampon n’est ajouté. Les appuis utilisent la même géométrie que le
dessin, y compris pendant l’insertion du champ et après retour d’une app.

Validation de la passe initiale : `make verify-core`, tous les targets des tests UI,
`make fmt`, Clippy UI/simulateur, les quatre tests Python des profils et les
parcours QEMU/GICv3 RAMFB lanceur, gestes de retour et tâches signées en
480 × 800, puis géométrie/admission mémoire en 1440 × 3200. Les captures et
le détail se trouvent dans `artifacts/uix-search-communication/validation.json`.
L’aperçu `preview/continuity-communication-content.gif` couvre les changements
rapides avec le vrai renderer et des données synthétiques. Deux défauts des
outils ont été corrigés sans modifier leurs assertions : attendre la fin du
passage de sécurité avant de naviguer dans le test de sortie, et aligner le
préflight mémoire Python sur le cache optique Rust existant (rayons de deux
mots, bord de 18 unités, 1 600 échantillons de coin). Aucun budget de pixels
n’est augmenté par cette correction. Ces contrôles ne mesurent pas les FPS
d’un périphérique physique.


Le flottement d’édition et le dépôt d’une tâche sont exercés par
`edit_float_and_task_drop_use_existing_buffers_without_per_frame_blur_or_allocation` :
mêmes surfaces, zéro allocation au dessin, aucun flou supplémentaire sur fond
stable, et scènes sous la borne commune de 8 192 commandes dans les trois
profils. `inline_folder_reversal_reuses_backdrop_and_bounded_public_poses`
contrôle les mêmes bornes pendant le déploiement et son inversion. Les compteurs
de ces scénarios décrivent leur charge, pas des FPS sur un appareil. Le mouvement
d’édition utilise l’horloge UI et un polynôme continu ; seuls ses rectangles
finaux sont arrondis au pixel logique. Il ne crée pas de réveil hors édition.

Le relevé `artifacts/navigation-inline/validation.json` distingue la version
compilée testée des modifications simultanées de Paramètres. Sur cette version,
le dépôt synthétique atteint 62, 52 et 46 commandes en Maximum, Équilibré et Low ;
le déploiement/inversion des dossiers atteint respectivement 191, 183 et 171.
Ces deux parcours n’allouent pas et ne recalculent pas le flou du fond stable.
Les tests de ressources conservent les contrôles d’annulation et de verrouillage.

### Catalogue et navigation de Paramètres

La passe `settings-refactor` ajoute 440 octets d’état UI sur l’ABI 64 bits,
mesurés par `state::settings::tests` (UI totale de 110 400 octets sur ce relevé).
Les 78 déclarations occupent 19 968 octets de données en lecture seule sur cette
ABI, plus les chaînes statiques ; elles sont partagées par un seul catalogue.
La capacité de recherche de 160 indices doit couvrir ce catalogue et les 64 apps
maximales, avec assertion à la compilation. L’alternative d’un catalogue possédé
et d’une liste de résultats allouée ajouterait des copies et allocations sans
bénéfice pour ces réglages compilés. Toute extension doit conserver la couverture
des indices et comptabiliser ses données statiques et son état modifiable.

La recherche ne relit pas le catalogue pendant le dessin : l’index est actualisé
à l’édition ou au changement de révision des applications. Les pages utilisent le
Scroll et les transitions communs, et clippent les listes avant leur parcours
visible. Les fuseaux réutilisent l’index existant de première configuration ;
l’assistant et Paramètres ne le présentent pas simultanément. Aucun bitmap,
cache de flou ou chronomètre de transition supplémentaire n’est réservé. La
requête privée est remise à zéro lors d’une sortie au lanceur ou d’une révocation,
sans retirer les effacements de surfaces du compositeur.

`settings_navigation` vérifie le rendu CPU/GPU froid puis chaud des 24 sous-vues
dans les trois profils, la limite de commandes et l’absence d’allocation, ainsi
que la recherche, les erreurs de sauvegarde, les changements de source et les
retours/reprises de tâches. `scripts/smoke_settings.py --gic 3 --screen phone-fhd`
exerce le parcours réel sous QEMU ARM64, sans disque personnel ni réseau. Ces
résultats bornent les ressources et valident les interactions ; ils ne mesurent
ni les FPS d’une tablette physique, ni un gain de performance algorithmique.

## Gestes adaptatifs et reprise de la vue précédente

Le relevé `uix-adaptive-flow` ajoute 16 octets au propriétaire de fermeture des
tâches pour animer le conteneur de départ, et 200 au Hub pour retrouver le
contexte précédant Communication. Le nombre d’identités, les scènes, les
surfaces CPU et les textures GPU restent inchangés. L’état UI complet mesuré
sur l’ABI hôte 64 bits est de 110 616 octets ; ce total comprend aussi les
évolutions des paramètres présentes dans l’arbre commun, indépendamment de
ces 216 octets. Le relevé `navigation-inline` plus haut reste historique.

La barre répartit au maximum dix icônes sur deux rangées visibles et fait
parcourir les 64 identités dans la même capacité. Les poses publiques et la
surface suivent le même chronomètre après une fermeture. Le choix tactile
par centre le plus proche résout les chevauchements de marges pendant ce
réarrangement, en un parcours borné à 64 identités, sans allocation. Chaque
activation actualise le contexte de retour, sans reconstruire la scène native
ou effacer son brouillon.

Le header, les cinq favoris et les rangées du centre de contrôle dérivent
leurs poses du seul progrès du geste. L’écartement vertical précède
l’élargissement horizontal ; les rangées visibles suivent un décalage borné
à 36 unités. Aucun minuteur par icône n’est ajouté. Les deux compositeurs
utilisent une seule composition du fond public, au lieu d’un second voile
clippé dont le bord traversait l’écran. Cette évolution visuelle modifie
volontairement les pixels ; elle ne revendique pas un gain de FPS matériel.
Les tests comparent le rendu conservé à une reconstruction froide, les
paramètres CPU/GPU, les inversions et l’effacement privé au verrouillage.
Les relevés et captures reproductibles restent dans
`artifacts/uix-adaptive-flow/`.

Validation de cette passe : `make verify-core` (669 tests Rust et contrôles
Python), Clippy sans avertissement sur UI/système/simulateur/apps intégrées,
formatage et tests des apps intégrées ; QEMU ARM64/GICv3 en RAMFB pour le
lanceur, les gestes de sortie et les tâches signées, puis 1440 × 3200 adaptatif.
Le parcours d’interruptions de Communication atteint 981 commandes sur 8 192,
avec zéro allocation de frame et zéro flou supplémentaire du fond. Ce compteur
décrit cette fixture ; aucune mesure de FPS sur tablette n’a été réalisée ici.


## Catalogue, catégories circulaires et Supervision (GWP/3)

Le catalogue replié projette au plus douze apps. Une catégorie montre cinq
colonnes ; sept positions suffisent au raccord circulaire et sont clippées
avant dessin. Le catalogue déplié reste borné aux 64 identités existantes.
Les groupes exposent neuf entrées par page et au plus douze enfants, dans les
quatorze emplacements physiques déjà réservés à chaque niveau de Tree.
Aucune liste d’icônes répétées ni aucun tampon plein écran n’est ajouté.

La capture conserve un seul arbre candidat et les poses publiques nécessaires
au réarrangement. Sur la compilation hôte x86_64, `LibraryEdit` occupe 15 640
octets, dont 10 328 pour Tree ; une pose occupe 56 octets. Sa limite de test est
16 Kio. `WidgetEdit` occupe 3 280 octets, plan inclus, sous sa limite existante
de 4 Kio. GWP/3 conserve douze identités ; les 96 cases sont des positions de
packing, pas 96 widgets ni 96 surfaces. OGDP/8 ajoute deux octets par widget
persisté, soit 24 octets au pire, dans la capacité de préférences de 4 Kio.

Avant les tags, le redimensionnement a ajouté 232 octets à `WidgetEdit` : la capture conserve
son rectangle initial et son intention ; le réarrangement conserve douze
rectangles complets au lieu de seules positions. Il couvre donc tailles,
déplacements et annulations avec le même chronomètre de 180 ms. Le placement
réserve la destination puis pousse les collisions ; deux essais bornés de
douze identités sur 96 cases remplacent tout retour arrière non borné. Le
repli dense utilise des bandes de 4 × 2, sans allocation, et conserve les
liaisons et identités de piles. Une destination ou taille inchangée ne relance
pas le packing à chaque frame. Les poignées de 44 unités emploient le matériau
commun et deux traits arrondis clippés, sans atlas ni filtre supplémentaire.
`widget_resize`, `widgets_reflow` et `live_widget_resize_*` couvrent les six
formats, les destinations d’un tableau plein, les deux mains, les piles,
l’extension du défilement, le dépôt, l’annulation et le verrouillage.

L’horloge réutilise les glyphes et le `Canvas` CPU/GPU : seule une pose locale
de groupes est calculée, sans pixel ni état retenu supplémentaire. La loupe
et le fondu du conteneur des apps sont projetés depuis le progrès existant.
L’admission différée d’une app depuis Applications ajoute un `u64` public par
tâche (au plus 512 octets pour 64 tâches sur ABI 64 bits), lié à sa génération
par son propriétaire. Son échéance de 500 ms rejoint le réveil explicite
existant des vecteurs ; elle ne maintient pas un redraw continu. Fermeture et
verrouillage effacent ces métadonnées avec les tâches. Le cycle de vie, les
requêtes de service et tous les délais de sécurité restent immédiats/inchangés.

Le verre d’une pile est dessiné une seule fois ; les contenus voisins glissent
sous son clip. Le déplacement part du rectangle saisi, avant l’animation de
flottement, et non du rectangle recalculé à la première détection de mouvement.
Le défilement automatique est borné par mise à jour à 32 ms ; les rangées
circulaires utilisent des offsets modulo leur longueur. Une annulation restaure
le plan et les offsets de départ. Aucune attente de service ni I/O n’est ajoutée.

Le relâchement des rangées réutilise `state::motion::History`, `Coast`
(16 octets) et sa composition `AlignedCoast` (48 octets). Le crantage ajoute
24 octets à `LibraryEdit`, qui reste à 15 640 octets sous son plafond de 16 Kio.
Un seul historique et une seule continuation sont retenus, sans minuteur par
rangée/icône. La décélération est projetée depuis le temps absolu, sans
intégration par frame ; sa vitesse reste limitée à 1 800 unités/s, sa durée
totale à 280 ms et son déplacement à deux colonnes. Jusqu’à 200 ms et une
colonne et demie sont réservées à l’inertie, puis 80 ms et une demi-colonne
à l’alignement. L’alternative d’une simple décélération laisse des icônes
coupées au repos ; aucun ajustement ne réduit la qualité ni la définition.
La révision Desktop lie la continuation à son organisation ; une révision
externe, une couverture, un changement de contexte ou le verrouillage la
suppriment avec une position alignée. Low et mouvement réduit rejoignent
directement cette position. La dernière frame est demandée même si son
échéance est dépassée, puis l’ordonnancement retrouve le repos.
`library_scroll` couvre les deux mains, le raccord circulaire, le relâchement
coalescé/différé, la pause, l’arrêt sans activation, la reprise des deux axes,
l’annulation et le verrouillage. `circular_shelf_coasting_*` mesure zéro
allocation et zéro passe de flou supplémentaire pendant geste et inertie,
dans les trois profils, sans nouveau pixel ni modification des clés privées.

Les deux chevrons ajoutent quatre traits par catégorie visible, au maximum
32 commandes pour huit catégories, en réutilisant le trait arrondi clippé du
Canvas. Le clip des icônes reste inchangé ; seules les marges de douze unités
de la composition et de la capture gestuelle s’élargissent pour les repères.
La barre des apps distingue son verre de son viewport : une hauteur de 80/152
unités est conservée pendant le fondu, tandis que les icônes utilisent la
colonne complète. La morphose de recherche fournit aussi l’opacité de cette
barre. Le regroupement des commandes basses utilise le même progrès que la
croix. Conserver visibilité et survol au relâchement ajoute huit octets publics
à `ClosingTasks` (992 sous son plafond existant de 1 280), aucun pixel.
Le header ne retient ni texte ni animation supplémentaire : il projette le
geste du lanceur ou la couverture géométrique de la fenêtre, avec le format
de date déjà partagé. Les clips et l’opacité sont restitués après le fondu.

`header_context`, `adaptive_search`, `library_scroll`, `library_edit`,
`open_tasks_layout` et `open_tasks_scroll` couvrent les interruptions,
les deux mains, l’alignement circulaire et les destinations de retour.
`home_search_bar_and_drop_morphs_*` mesure zéro allocation et zéro flou
supplémentaire en CPU/GPU dans les trois profils, avec un pic de commandes de
222/210/171 sur 8 192 dans sa fixture. La fixture des rangées atteint
384/376/363 commandes dans ces mêmes profils. Ce sont des budgets de travail,
pas une mesure de FPS sur la tablette. Les preuves de cette passe sont
conservées dans `artifacts/launcher-stamp-snap/`.

Le parcours instrumenté de douze widgets, avec une pile miniature, mesure
zéro allocation et zéro flou supplémentaire pendant le geste, dans les trois
profils. Le maximum est de 242 commandes sur 8 192 en Maximum, 234 en Équilibré
et Low. Les groupes atteignent 200/188/188 commandes dans leur fixture ; ces
comptages ne sont ni des FPS physiques ni une comparaison de temps CPU.
Les pixels changent volontairement avec les nouvelles dispositions.
Les rapports et captures sont dans `artifacts/launcher-supervision/` ; la
référence de simulateur avant modification y est conservée. Les tests de
migration, dépôt/annulation, verrouillage, reprise, cache et plans invalides
complètent ces comptages.

Validation de cette passe : `make verify-core`, tests Desktop et des gestes,
rustfmt et Clippy sans avertissement sur Desktop/UI/simulateur ; QEMU ARM64
GICv3 en 480 × 800 pour le lanceur, les sorties d’applications et les tâches
signées, puis rendu adaptatif en 1440 × 3200. Les essais utilisent une session
jetable, sans réseau ni coffre personnel. Aucune tablette n’a été flashée et
aucun gain de FPS matériel n’est revendiqué.

## Tags locaux : GWP/3 et OGDP/9

Un widget ajoute 32 octets de tags possédés, donc 384 octets par plan de douze slots. Les trois plans/candidats existants portent `WidgetEdit` de 2 128 à 3 280 octets, toujours sous sa limite de 4 Kio. Le plan complet occupe 890 octets. L’éditeur transitoire de tags possède 192 octets (plafond testé 256), dont un seul brouillon de 64 octets effacé à sa destruction, une motion commune et quatre références. Le filtrage ajoute 24 octets à la projection locale (curseur et références), aucun texte ni pixel dupliqué. L’état UI total mesuré sur ABI 64 bits est de 113 640 octets.

Le codec conserve sa capacité de 4 096 octets : sa preuve statique supérieure est de 4 081 octets avec catalogue, grille et douze widgets maximaux. OGDP/9 ajoute un octet de longueur puis jusqu’à 32 octets par widget présent, pas un tampon ni un dictionnaire par tag. OGDP/1–8 migre avec des tags vides. La frontière `Board::apply` accepte les géométries historiques sans recycler leur numéro de version pour des tags nouveaux.

Le catalogue de complétion est une projection de quatre références vers au plus 48 tags. Il est reconstruit seulement quand saisie/curseur, contexte, révision Desktop ou sécurité l’exigent. La sélection valide propriétaire, génération et révision avant d’agir ; aucune E/S ni requête de service n’est ajoutée à la saisie. Le plan et le broker continuent de posséder les cartes et les autorisations. La hauteur des résultats utilise le progrès existant du clavier. Les puces, textes et cartes empruntent le Canvas, les matériaux, le clipping et les caches déjà présents. Aucun nouveau tampon de pixels n’est réservé.

`widget_tag_typing_and_completion_*` mesure zéro allocation et zéro flou supplémentaire pendant la saisie et la complétion dans les trois profils. Sa fixture atteint 244/240/240 commandes dans l’éditeur et 300/292/292 dans la recherche, sur le plafond inchangé de 8 192. Les changements de données gardent leurs invalidations normales ; ces compteurs ne prétendent pas mesurer les FPS matériels. Les tests couvrent la forme UTF-8 canonique, les bornes, les migrations GWP/1–2 et OGDP/8, les doublons, le mot au curseur, les références périmées, la restauration des préférences, les inversions d’animation et le verrouillage. Les rapports préfixés `tags-` dans `artifacts/launcher-stamp-snap/` conservent cette validation.

## Vérification des interactions simultanées

Le réarrangement d’une barre de tâches peut chevaucher la migration vers un rail. `Layout::with_home_reflow` compose son viewport depuis la surface Home retenue ; `project_home_icon` réutilise la destination canonique de l’identité. Un entier transitoire conserve la hauteur de la vitre, sans état UI, pixel ou cache supplémentaire. Les poses de fermeture restent dans les 992 octets existants et expirent à leur échéance ou à la fin de leur présentation. Une identité déjà fermée suit le fondu de la vitre, sans réactiver sa scène privée.

Le texte de recherche est désormais explicitement lu auprès de sa session, plutôt qu’auprès du champ actif. `tag_drafts_and_caret_moves_*` vérifie zéro reconstruction du cache pendant le brouillon et une reconstruction à sa validation. Les références visuelles des tags restent distinctes des actions interactives et liées à la révision Desktop ; couverture et repli désactivent les actions sans retirer brutalement le contenu. Le nettoyage central de révocation détruit l’éditeur et l’état du clavier avant une nouvelle composition.

Une recherche sous le centre de contrôle utilise les surfaces composées privées déjà réservées. Maximum et Équilibré calculent un filtre CPU par source ; Low conserve son repli public sans filtre. L’enregistreur GPU émet une commande de filtre/copie, y compris la copie de rayon nul de Low. Aucun filtre ne se répète pendant le geste à source inchangée. Les pixels à froid/chaud et les effacements CPU/GPU à la révocation et au verrouillage sont vérifiés ; les durées et paramètres de sécurité restent inchangés.

Les tests instrumentés `combined_home_row_collapse_*` mesurent zéro allocation et zéro flou supplémentaire en CPU/GPU : 452/442/442 commandes dans les profils Maximum/Équilibré/Low. `covered_tag_search_*` mesure zéro allocation et une seule préparation de source, avec 319/319/371 commandes sur les 8 192 autorisées. Les différences de pixels corrigent la présentation ; ces comptes ne constituent pas une comparaison de temps CPU ni de FPS. La référence compilée, les reproductions en échec avant correction, les traces et les résultats sont conservés dans `artifacts/uix-review/`.

## Apparence native et palettes

Le [contrat d’apparence](appearance.md) préserve les arènes de pixels, les
53 376 octets de géométrie optique, les 8 192 commandes et les 4 096 octets de
préférences. Le style occupe 40 octets (verre 12, palette 28) ; son extension
wire de 28 octets est compensée par 32 octets gagnés sur la grille persistée.
La preuve supérieure du record complet est 4 077 octets. Les constantes de
termes X du fond ajoutent 5 760 octets immuables, aucun pixel privé. Les clés
retiennent les paramètres visuels complets et huit octets de pose publique ;
la capture tactile conserve un octet de valeur initiale dans Press, partagé
par les curseurs natifs et la réfraction source historique. Les corrections
d’ancrage du doigt et d’arrondi ne changent pas cette capacité ; un changement
de propriétaire de couleur annule la capture et périme la préparation GPU.
Ces métadonnées ne remplacent aucun effacement de sécurité.
La concentration est un octet public de la clé optique complète. Les rayons
conservent quatre slots et 53 376 octets, la largeur physique Q8 reste bornée
à 512–4 608 et l’intérieur conserve ses spans. Les 88 octets d’instance et
la réservation native de 12 Kio restent identiques. Une largeur entière issue
d’un ancien producteur de commandes est normalisée avant l’encodage courant.

`custom_glass_and_wallpaper_parallax_*` contrôle les deux mains et les trois
profils : zéro allocation, zéro filtre et zéro génération supplémentaire du
fond pendant les gestes. Les changements de palette restent du travail de
staging explicite ; chaque nouvelle source invalide son filtre une fois.
Le test de source froide/chaude couvre aussi le curseur historique et le
verrouillage. L’optique plus visible change volontairement les pixels et le
travail de la couronne en Maximum ; les compteurs ne sont pas des FPS matériels.
Les preuves, shaders liés et aperçus sont dans `artifacts/liquid-glass/`.

### Présentation Connexions et notifications

La projection UI de Connexions possède 11 840 octets sur ABI hôte 64 bits
(plafond 16 Kio) : 64 réseaux Wi-Fi, 32 profils sans mots de passe, 32 appareils
Bluetooth, quatre liens, un branchement USB, quatre SIM, quatre appels et seize
états de messages. Un seul formulaire et une seule requête sont actifs ; les
saisies secrètes ont des buffers de 128 et 16 octets, extraits une fois puis
nettoyés dès leur transfert, puis à la réponse, à l’annulation et au verrouillage. Les révisions de
projection, l’époque UI et les identités de réseau/pair/branchement sont vérifiées.
Les propriétaires matériels restent dans le service ; la vue ne les appelle pas.

L’eSIM ajoute à ce propriétaire deux eUICC observées, huit profils sans ICCID,
quatre routes d’autorité réseau, une offre et une opération durable. Les deux
saisies dédiées sont bornées à 516 et 64 octets, sans agrandir les champs Wi-Fi
ou PIN. Le handoff `SecretInput` pèse 608 octets au maximum sur ABI 64 bits : une
variante dédiée effaçable, déjà possédée dans le `Box<Job>` du superviseur, évite
une allocation imbriquée à la soumission. Le supplément UI depuis la projection
Connexions précédente est de 2 168 octets ; le plafond de 16 Kio est inchangé.
Les tests `esim_settings` couvrent eUICC vide, réseau choisi explicitement,
révision de consentement, opérations admises, annulation/reprise, perte d’accès,
cache froid/chaud, clavier, main préférée et verrouillage sans allocation ni I/O.


Le centre de notifications possède 10 768 octets sur cette ABI (plafond 12 Kio),
pour 32 groupes avec titres de 64 et aperçus de 160 octets. Le remplacement et la
révocation effacent les textes par `Drop`. Le défilement garde la liste bornée,
clippe les cartes hors viewport et ne construit aucune surface par notification.
Les activations transmettent un token identité/révision/époque au service, jamais
un index de liste ni une destination arbitraire. Le coût ajouté des deux
propriétaires est donc 22 608 octets hors alignement de leur hôte, sans pixels,
thread ou réveil périodique supplémentaire. Il ne modifie pas les plafonds des
propriétaires graphiques existants.

`connectivity_settings` vérifie l’absence d’allocation dans le rendu et les
saisies/parcours testés, l’absence de connexion optimiste, le refus de résultats
anciens, le changement d’ordre des scans, les codes secrets extraits une fois,
les confirmations liées au branchement USB et l’effacement des notifications.
Les échéances, appels DMA et disponibilités matérielles sont validés séparément
par les propriétaires de service ; ces tests UI ne sont pas une qualification radio.

Le panneau d’appels ajoute 432 octets de métadonnées publiques sur ABI 64 bits,
plafond 512 octets : quatre états d’appel, une capture, une commande en attente
et une interpolation commune. Il n’alloue pas de scène ou de surface et ne
contient aucun numéro, nom, conversation ou identité opérateur. Les tests
`public_calls` couvrent les générations anciennes, changements d’état pendant
un appui, commandes sous verrou, main préférée/retour commun, quatre cartes,
absence d’allocations CPU/GPU et extinction des échéances d’animation.

La page d’historique Communication ajoute 5 360 octets sur ABI 64 bits, plafond
6 Kio, pour huit textes de 512 octets, numéros de 64 octets et identités bornées.
Une seule page possède ces données ; détail et liste ne créent pas un second
cache privé. Les textes et curseurs sont effacés lors du remplacement, de la sortie
et de la révocation. Les routes restent de 16 octets, et le même historique de
transition reste à 432 octets, sous son plafond existant de 640 octets. Le rendu
clippe avant les cartes et paragraphes et réutilise le défilement existant : les
tests `communication_history` couvrent pages/détails, refus de scope/filtre/époque,
retour droitier/gaucher et absence d’allocations au dessin CPU/GPU et aux gestes.
Les 48 octets ajoutés à la page portent l’ancre de conversation et les métadonnées
de temps/continuation ; les buffers de texte restent inchangés. Les 232 octets
ajoutés à Connexions portent la corrélation d’opération et la transition commune
à quatre routes, sans surface retenue. L’index de conversations hors UI est
comptabilisé dans [le journal](communication-journal.md#conversations-et-navigation-exacte).
Son état OGSTv2 est plafonné à 512 octets, avec une seule page source traitée par
quantum ; la taille persistante n’impose plus un tableau RAM proportionnel à
l’historique. Une annulation de navigation ajoute une identité optionnelle de
16 octets au hub. Elle n’ajoute ni scène ni buffer de rendu. Les membres privés
réutilisables sont limités à huit changements atomiques par transaction, 16 Kio
clairs et 32 Kio chiffrés par membre ; leurs buffers sont effacés et leurs clés
AEAD lient scope, collection, membre et révision. Les tests vérifient la reprise,
les ouvertures chaudes sans écriture, l’annulation sans I/O et la révocation en
cas de substitution authentifiée sous une mauvaise clé de membre.
Les pages chiffrées, la pagination filtrée et les requêtes d’état SMS sont chargées
par le service hors cadence graphique ; aucune lecture de journal ne se produit
dans le dessin ou le traitement répétitif d’un glissement.

Le contrat `communication::Projection` possédait auparavant uniquement les
contacts et brouillons (borne 3 Kio conservée pour ces champs). Il possède maintenant
aussi cette page privée : les tests comptabilisent séparément les capacités.
La projection totale mesure **9 464 octets** sur ABI 64 bits : base et alignement
2 168 octets + `Option<HistoryPage>` 5 360 octets + `Option<MmsDetail>` 1 936 octets.
Les tests maintiennent les plafonds respectifs de 3/6/3 Kio et contrôlent aussi
leur somme de 12 Kio ; les discriminants des options ne sont pas oubliés.
Le détail MMS ajoute 1 936 octets sur ABI 64 bits, plafond explicite de 3 Kio :
huit métadonnées de pièces (nom/MIME 64 octets), un sujet 64 octets et un aperçu
texte de 512 octets. `HistoryPage` reste inchangé, `Request` reste 64 octets et
`Route` 16 octets. Aucun blob, URL, image décodée ou surface supplémentaire ne
rentre dans la projection. Les plages sont authentifiées hors UI puis les seuls
textes UTF-8/ASCII admis sont paginés ; les autres formats restent explicitement
sans aperçu. Le rendu réutilise les paragraphes, cartes, clips et défilement
communs. `communication_mms` vérifie rendu CPU/GPU froid/chaud, gestes, lock et
corrélation de message/révision/pièce/offset ; aucun de ces chemins n’alloue.
Le stockage inline garde le contrat sans allocateur utilisable par les cibles
sans `alloc` et évite un propriétaire de pointeur partagé. La requête de service
conserve sa borne antérieure de 64 octets grâce à une représentation compacte du
curseur ; son encodage validé scope/révision/position/filtre reste de 56 octets.


## Présentation desktop et scènes OGSC/7

La capacité de huit fenêtres est indépendante des quatre images ELF résidentes.
Les scènes restent à 32 nœuds/4 096 octets encodés ; le reflow et la virtualisation
sont calculés hors rendu par l'application à partir des métriques de l'hôte.
Les caches textuels, atlas et douze parents par fenêtre restent possédés et
bornés. Le mobile garde quatre historiques et un atlas actif ; seule la
présentation desktop retient les huit ensembles de ressources.

Le profil PC paysage réserve explicitement 32 Mio de pixels CPU et 8 Mio de
présentations privées, séparément du scanout physique et des ressources GPU.
À 1280×800, les pixels du compositeur coûtent 21 147 776 octets ; à la borne
1600×1000, 32 955 776 octets. Le plafond mobile reste 16 Mio. Le scénario hôte
avec huit scènes, huit atlas et textes, et 96 parents natifs retient 5 374 392
octets ; réserver toute la capacité partagée de géométrie signée porte le
compte à 7 466 880 octets. Ce décompte inclut `UiState`, son `Workspace` possédé,
les boîtes de ressources, les allocations de texte et les références des scènes.
L'admission physique compte séparément les autres allocations dans l'arène UI.

Le `Workspace` et les ressources de présentation sont indirects : le premier
est alloué à l'entrée de l'UI, les secondes à l'entrée des seules fenêtres
admises, jamais pour chacun des 64 identifiants de tâche ni pendant le rendu.
Cela conserve la pile Rust de test par défaut, sans relever sa taille pour
masquer les copies temporaires. La boîte de chaque ressource efface son contenu
à la destruction ; le verrouillage conserve aussi le retrait ordonné des pixels.
L'alternative consistant à garder les huit ressources dans chaque tâche ou à
créer un framebuffer par fenêtre augmenterait inutilement pile et mémoire.

`DamageSet` possède seize rectangles publics, 260 octets ; `FrameDamage` coûte
au plus 264 octets sur l'ABI hôte contrôlée. La valeur évite une allocation par
frame. Une saturation impose une composition complète et ne perd aucun dommage.
Le test compare les pixels régionaux aux pixels d'une reconstruction complète.
Le scanout peut transférer leur enveloppe commune ; les pixels intermédiaires
restent ceux du framebuffer logique retenu.

Les déplacements avec huit atlas/textes, les deux peintres et leur préflight
GPU allouent et réallouent zéro fois dans la trace instrumentée. Le préflight
compte les commandes du vrai peintre, avec une marge fixe de 128 commandes de
préparation. Le plafond de 8 192 reste inchangé ; le présentateur sait recevoir
une composition CPU entière lorsque la scène valide dépasse cette capacité.
Le repli utilise une réservation de sortie et les mêmes protections de
sécurité, sans résolution réduite, contenu supprimé ou framebuffer par fenêtre.
Ces preuves sont des mesures de travail et de mémoire ; elles ne constituent
pas une mesure de FPS présentés sur PC physique.

### Shell PC à bureau unique

`Layout::Desktop` sélectionne la composition PC ; les dix scènes de référence
portrait conservent leurs empreintes exactes. Le domaine de fenêtres garde son
placement contenu pour le diagnostic portrait ; le PC emploie un espace public
`(8, 56, largeur − 16, hauteur − 132)` commun à l’admission des applications et
aux manipulations. Le placement PC conserve au moins 272 unités de largeur
visibles (ou toute la petite fenêtre), afin de laisser le titre saisissable
avec les commandes placées selon la main. Les coordonnées peuvent être négatives
mais les pixels sont clippés avant parcours ; les deltas extrêmes saturent.

Le propriétaire PC possède seize routes, les motions du shell et un survol
avec échéance unique : 216 octets de `DesktopShell` sur l’ABI hôte contrôlée,
sous sa borne de 256 octets. Le propriétaire complet des fenêtres, capture,
files, dommage, aperçu, survol et huit motions de géométrie comprises, coûte
3 448 octets, sous sa borne de 4 Kio. Aucun nouveau tampon bitmap n’est ajouté ;
les réservations de 32 Mio / 8 Mio et 8 192 commandes restent inchangées. Les
primitives Canvas, matériaux, icônes et ressources retenues restent partagés.

La visibilité des fenêtres est distincte de la composition du shell : sous le
catalogue ou la supervision entièrement ouverte, les fenêtres masquées ne sont pas
peintes et n’entretiennent pas un travail SVG. L’inversion de la surcouche part
du dernier progrès affiché, puis sa dernière frame est planifiée. Le repos ne
conserve ni boucle d’animation ni polling. Les fenêtres s’estompent pendant l’ouverture de Supervision. Le panneau
Applications glisse à droite au-dessus des fenêtres conservées ; le verre
public ne retient aucun pixel applicatif. Déplacement, redimensionnement et
transitions de fenêtre conservent les dommages ancien/nouveau, ombres et
aperçu d’ancrage compris. Une comparaison régionale/intégrale vérifie les
pixels aux poses intermédiaires dans les trois profils. Les réponses de viewport restent
coalescées et liées à la génération vivante.

Les contrôles ciblés couvrent 800×600 et le Full HD à 150 %, les huit bords/coins,
la capture initiale d’une fenêtre inactive, annulation, reprise d’un titre
agrandi, ancrage/restauration, visibilité SVG, historique et recherche de
Paramètres, et le retour au repos. Le scénario natif `smoke_pc_desktop.py` emploie
un disque jetable : catalogue, fenêtres, Contacts/Messages, dock, supervision,
Paramètres, verrouillage et réveil. Les preuves se trouvent dans
`artifacts/pc-shell/` et `artifacts/pc-uix/pc-shell/`. Ces résultats QEMU et les
temps CPU hôte ne constituent pas une mesure de FPS sur PC physique.

La finition PC conserve les réservations et ne crée aucun bitmap de fenêtre.
Le rendu isolé du verre coûte davantage que les anciennes surfaces opaques ;
les grandes surfaces redondantes ont été retirées, plutôt que de réduire le
profil ou la qualité optique. Les animations locales conservent leurs régions,
les fonds sont filtrés une seule fois et le repos n’introduit aucun polling.
Les rapports avant/après et limites de mesure se trouvent dans
`artifacts/pc-polish/`. Les dix empreintes portrait restent identiques.

### Profil PC ultralarge explicite

3440×1440 utilise 2292×960 unités, soit 45 262 336 octets de composition dans
48 Mio. Le shadow GOP réserve 20 Mio pour 19 814 400 octets utiles, le VGA
virtuel 32 Mio et les présentations privées restent à 8 Mio. Le plan DMA garde
64 Mio ; ses sous-régions dérivent des extents précédents. Le chargeur et le
BSP dérivent la fin des pages possédées du même profil : 0x14800000 en
ultralarge, 0x13800000 pour les profils historiques. La heap cryptographique
reste séparée et inchangée. Aucun tampon par fenêtre n’est ajouté.

Une UI native à 3440×1440 demanderait plus de 96 Mio de composition, et une
densité 200 % agrandirait le header au-delà de la taille demandée. Le profil
150 % explicite garde la lisibilité du Full HD ; les marges d’un pixel par
côté préservent les proportions et les multiples de quatre du filtre.
Les tests HAL/outils vérifient les octets, rejets et coordonnées du `Viewport`.
Le démarrage QEMU vérifie le mode GOP demandé et le plan mémoire réellement
utilisé, avec un disque jetable et un retour verrouillé. Les résultats sont
conservés dans `artifacts/pc-ultrawide/` et `artifacts/pc-uix/pc-ultrawide/`.

## Budget du Terminal

La grille locale réutilise les glyphes existants dans des cellules de 10 × 22
unités logiques. Elle limite le parcours de peinture à 180 colonnes, 60 lignes et
6 000 cellules visibles par fenêtre. Elle emprunte les lignes UTF-8 depuis la fin
du journal et applique le clip avant le dessin. Un onglet réserve 64 Kio de
texte et deux lignes de 512 octets pour le champ et le brouillon. Quatre onglets
au plus peuvent exister. Chaque historique contient jusqu'à 64 lignes de 512
octets dans le service et dans la présentation, soit au total 256 Kio de texte
d'historique hors métadonnées. Les instances sont créées à la demande.
Le collage et la complétion valident la ligne dans un tampon temporaire
de 512 octets de texte sur la pile, effacé en fin d’édition. Le rendu ne
duplique pas la ligne. Le récapitulatif d’administration tient dans trois
lignes de 32 cellules ASCII.

Le service alterne les onglets. Un tour fait progresser une étape ou livre un
fragment de 1 024 octets au plus. Les sorties et documents sont limités à
16 Kio. Les volumes temporaires retiennent au plus 64 entrées chacun, donc
au plus 1 Mio de contenu par volume hors index. Le partage conserve une seule
copie de 4 Kio au plus. Les onglets au repos ne demandent aucun réveil
périodique. Une demande d'autorisation ou un partage ouvert fixe une échéance.
`make verify-core` couvre le langage, la fermeture, les changements de session,
le bureau plein et les lignes multioctets. `make smoke-terminal` complète
ces vérifications sur les deux architectures dans des coffres jetables.
