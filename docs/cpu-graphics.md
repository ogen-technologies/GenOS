# Routines graphiques CPU

Les [contrats d'efficacité](performance-contracts.md) décrivent les règles à
préserver, les budgets vérifiés et la validation des futurs changements.

Le chemin logiciel compose l’UI en unités logiques, filtre vers le framebuffer
physique puis le présente. Les contrats communs autorisent des routines de
lignes accélérées sans introduire d’ISA ni d’adresse de carte dans l’UI.

`gen_hal::scale::Kernel` traite des lignes avec les mêmes coordonnées globales
et poids Q8 que le filtre portable : arrondi `+128`, RGB identique et octet haut
nul. La géométrie, les marges, les régions et les limites restent validées par
`Surface`. La routine horizontale ARM64 spécialise le rapport exact 8/5 ; les
bords et les autres rapports gardent le calcul portable. La routine verticale
traite tout rapport, avec un préfixe vectoriel et un reste scalaire. Les deux
lignes filtrées sont réutilisées dans des bandes de 256 pixels, sans allocation
par image. La copie contiguë sans changement d’échelle garde son chemin direct.
L’activation SIMD du filtre est amortie sur huit lignes de 256 pixels au plus,
avec réutilisation des deux lignes source entre lots. Le transfert opaque ARM64
utilise des registres entiers et des blocs de 64 octets ; la carte conserve la
responsabilité des adresses validées et de la barrière de publication finale.

`gen_graphics::cpu::Kernel` accélère les mélanges de couleurs et de backdrops.
Le rasteriseur extrait les intérieurs des lignes uniformes des rectangles et
dégradés ; seuls les pixels de bord conservent le calcul de couverture. Les
arrondis, opacités et dégradés restent identiques. Les fonds glass composent les
deux mélanges dans l’ordre d’origine, avec le même arrondi par étape. Les chemins
GPU utilisent les commandes graphiques habituelles.
Les surfaces givrées utilisent également des lignes accélérées pour leurs
intérieurs ; les bords anticrénelés échantillonnent leur propre pixel source.

Le noyau reste compilé en `aarch64-unknown-none-softfloat`. Les routines
Advanced SIMD explicites vivent dans `kernel/src/arch/aarch64`. Au démarrage,
l’accès FP/SIMD est révoqué. Chaque ligne de mélange ou petit lot du filtre
masque la préemption, autorise seulement
EL1, effectue les opérations entières, efface ses registres vectoriels de travail,
révoque l’accès puis restaure le masque d’interruptions. Aucun état vectoriel ne
traverse un changement de contexte ; les applications EL0 restent piégées.
Les registres v8–v15 sont conservés. L’absence de SIMD conserve le repli portable.
Un futur support FP/SIMD pour les applications devra disposer d’une gestion
explicite de propriété/sauvegarde avant de modifier ce contrat.

```sh
source scripts/env.sh
python3 scripts/smoke_cpu_scaler.py --gic 3
```

Le test utilise le code ARM64 compilé en release : image complète à taille
tablette, ratios différents, régions aux bords, buffers avec padding, fractions
verticales, opacités, dégradés, arrondis et backdrops translatés. Il compare chaque
pixel avec le chemin portable et vérifie CPACR/DAIF avant et après, aux entrées
EL1 et EL2. Les tests hôte couvrent aussi les réponses invalides d’une routine.
Cette conformité n’est pas une mesure de débit sur un appareil physique. Les
temps Rendu / Échelle / Transfert dans Paramètres → Appareil servent à mesurer
le gain sur la carte.

Les [profils graphiques](graphics-profiles.md) règlent le coût des matériaux
indépendamment de ces optimisations qui préservent les pixels du profil Maximum.

## Surfaces retenues et composition

Les fenêtres et transitions utilisent un plan horizontal
par bande de 256 pixels. La position verticale est calculée une fois par ligne.
Le chemin 1:1 prélève directement les lignes source. Les poids, les deux arrondis
successifs du bilinéaire, la découpe et les bords anticrénelés restent identiques
au filtre de référence. Deux lignes horizontales sont conservées tant que leur
indice source reste utile. L’interpolation verticale et la composition écrivent
directement dans la destination, avec deux arrondis distincts pour les fondus.
La ligne résultante intermédiaire disparaît : le plan et les deux lignes
occupent 3 584 octets de scratch contre 4 608 auparavant. Les deux lignes privées
sont toujours effacées par `Zeroizing` au retour. Aucun nouveau tampon plein
écran ou allocation par image n’est nécessaire.

Le contrat `gen_graphics::cpu::sampling::Plan` vérifie tous les indices avant
le parcours des lignes. Une routine native ne reçoit que ce plan immuable et
des tranches dont les dimensions sont revérifiées ; elle ne lit jamais un
voisin supposé présent au bord de la source. Le chemin ARM64 interpole quatre
pixels ensemble pour tout rapport d’échelle, y compris les crops et les
bandes découpées. L’échantillonnage produit du RGB : l’octet haut de la source
n’est pas une composante alpha. L’opacité et la couverture du bord restent des
opérations de composition explicites.

Le mélange vertical opaque écrit son résultat directement, sans multiplier
par une opacité identité. Les copies opaques non teintées n’effectuent que le
masquage RGB. Les fondus utilisent une routine fusionnée séparée, avec le
même ordre de troncature que les deux opérations de référence. Le repli portable
précalcule les poids complémentaires ; les canaux masqués, pondérés avec une
somme de 256, restent mathématiquement dans les limites de `u32`.

La composition du fond respecte toujours l’ordre net → flouté → assombri, mais
fusionne les passes en une seule lecture/composition. Les extrémités réutilisent
le noyau à une source. Les mélanges intermédiaires disposent d’une routine ARM64
entière qui conserve l’arrondi avant assombrissement. La compilation softfloat,
les droits EL0 et le rétablissement du masque d’interruptions restent inchangés.

La projection des applications ouvertes compose leurs icônes et noms dans
l’accueil ou les rails ; elle n’utilise plus de cartes ni de `CARD_VIEWPORT`.
Les régions applicatives et vectorielles restent disponibles lorsque leur
propriétaire, le chrome et les sources permettent une reconstruction locale.
Les transitions, notifications, consentements et changements de sécurité gardent
leurs invalidations complètes. Le filtre de sortie élargit les dommages aux
voisins bilinéaires requis. Les anciennes proportions de la bande de cartes ne
décrivent pas le coût de cette projection.

Le tampon de composition possède un propriétaire unique, `CachedSource` :
fond de panneau (`Sheet`), fenêtre (`Window`) ou vide (`Empty`). Les clés couvrent
contenu, géométrie, profil et sécurité. La réserve historique des miniatures
conserve la source privée nette des menus, avec une propriété exclusive et un
effacement à la sortie ; elle ne produit plus d’aperçus par tâche. Les changements
de profil et le verrouillage effacent les caches ; l’entrée/sortie d’une fenêtre
ou d’un panneau change leur propriétaire. Ces transitions sont comparées à un
rendu sans réutilisation, en invalidant uniquement les caches du renderer.

Les ombres sont un matériau extérieur au rectangle arrondi. Le CPU saute son
intérieur et le GPU reçoit quatre bandes disjointes, avec une décroissance
quadratique. Aucune image pleine ni passe de flou n’est créée pour une ombre.
La fenêtre en mouvement possède son ombre, qui disparaît progressivement avant
le retour à son icône d’origine.
Sur les bords droits, la distance ne nécessite aucune racine carrée. Le milieu
des bandes supérieure et inférieure utilise une opacité constante par ligne ;
seuls les coins conservent le calcul de distance complet. Le résultat est
comparé au champ de distance initial, y compris sous clipping et translation.

## Reconstruction des flous et optique

L’agrandissement d’un fond flouté réutilise deux lignes horizontales pendant les
quatre ou huit lignes de sortie qui en dépendent. Il emprunte le scratch déjà
alloué au filtre après la dernière passe. Le nombre de passes, les échantillons,
les arrondis, les extrémités et la résolution restent identiques. Les variantes
`*_with_kernel` acheminent l’interpolation verticale vers le noyau ARM64 existant,
avec repli portable et vérification bit à bit aux entrées EL1 et EL2.

L’optique des matériaux 1:1 est évaluée seulement dans la couronne réfractive.
L’intérieur, délimité par des lignes arrondies érodées, utilise le mélange de
surface commun. Les crops redimensionnés, les sources hors limites et les bords
anticrénelés gardent l’échantillonnage original. Aucun réglage visuel ou seuil
d’animation n’est modifié par ces optimisations.

La couronne réfractive mesure `clamp(rayon / 2, 2, 18)` unités logiques. Cet
élargissement visuel est explicite : un rayon de 32 utilise 16 unités, tandis
que le centre conserve son mélange sans déformation. L’intensité sauvegardée
continue de régler l’épaisseur optique ; zéro désactive réfraction et reflet.

La composition classe explicitement chaque fond comme papier peint public ou
contenu composé. Le premier conserve le mélange du rôle de matériau ; le second
utilise un filtrage de transmission de 255/255, y compris à intensité zéro.
La couronne réfracte ce fond filtré et conserve son reflet net. Un argument de
source incompatible avec un contexte composé se replie sur son endpoint filtré,
jamais sur des pixels nets privés. Low remplace d’abord les deux endpoints par
son repli public ; le contraste renforcé garde sa priorité opaque explicite.
La classe appartient aux clés des sources et préparations GPU. Elle ne change
pas la clé géométrique rayon/intensité, ni les filtres retenus, leurs effacements
de sécurité ou les capacités : aucune passe, surface ou allocation supplémentaire.

La comparaison ABBA du 14 novembre 2026, sur i7-11800H avec un même cœur et
une définition logique de 480 × 800, mesure ce changement de qualité : sur les
quatre parcours `continuity-v1`, le coût CPU moyen en Maximum passe de
1,47–1,76 ms à 1,85–2,21 ms (+24,9 à +25,5 %). Le pire p95 mesuré atteint
4,94 ms. Équilibré et Low varient de −1,1 à +1,5 %. Les douze parcours, tous
profils confondus, restent identiques pixel par pixel entre caches retenus et
reconstruction complète. Ce surcoût optique n’est pas un gain algorithmique
ni une mesure de FPS GPU. Les échantillons froids, p99, maxima, empreintes et
compteurs sont conservés dans `artifacts/continuity-audit/cost/`, avec les
binaires de référence déjà compilés dans `artifacts/continuity-refactor/candidate/`.

La géométrie optique dispose d’un cache local au `Renderer`, fourni par son
arène préallouée et comptabilisé dans le budget commun. Quatre entrées LRU
contiennent les déplacements Q8, les normales entières et les coefficients
de réflexion pour les rayons 2 à 64. La clé comprend le
rayon et l’intensité : aucun pixel, couleur, identifiant d’application, position
ou droit d’accès n’entre dans ces données. Chaque dessin lit son fond actuel,
puis applique sa teinte et son opacité. Le cache reste donc valide entre les
changements de scène et les verrouillages sans conserver de contenu privé.

Un seul coin est stocké sous forme de bandes compactes ; les trois autres sont
reconstruits par symétrie, avec leurs coefficients d’éclairage distincts. Chaque
rayon tient dans deux mots : deux déplacements de 13 bits, deux normales de
11 bits, un alpha Fresnel de 7 bits et l’éclairage du quadrant supérieur gauche.
La réflexion et les autres éclairages retrouvent les arrondis entiers originaux
depuis ces normales ; aucune quantification supplémentaire n’est introduite.
Un coin exige au maximum 1 576 rayons, dans une réserve de 1 600. Les bords droits
partagent de petits plans séparés. Les rapports de crop s’appliquent
après les mêmes troncatures Q8 que le calcul initial. Le mélange des quatre
échantillons RGB conserve les deux arrondis successifs du filtre bilinéaire.

Le budget mutable est fixe : **53 376 octets**, sans allocation pendant le
rendu et sans copie d’image. Les clés sont publiées après la construction complète
d’une entrée. Un emprunt réentrant, un rayon hors plage ou un défaut de capacité
utilise le calcul exact sans cache. Une intersection rectangle/clip de moins de
512 pixels peut utiliser une entrée
existante, mais ne provoque pas de construction coûteuse.
Ce seuil concerne uniquement l’admission dans le cache, jamais la qualité visuelle.
Une géométrie transitoire réutilise également les plans présents et calcule
directement les absents, sans remplacer les entrées à chaque image.

## Contours vectoriels, halos et texte

Les modules `raster/stroke`, `raster/halo` et `raster/glyph` séparent la géométrie
de couverture, le matériau radial et le prélèvement dans l’atlas typographique.
Ils utilisent les mêmes couleurs, opacités, coordonnées Q8 et arrondis que le
rendu de référence. Aucune tessellation plus grossière ou simplification des
icônes n’est appliquée.

Le générateur partagé de lignes rejette les formes entièrement hors du clip dès
la géométrie initiale. Les pages voisines et les éléments défilés hors écran ne
parcourent donc pas de lignes invisibles ; une bande d’un pixel reste traitée.
Les contours arrondis de rayon 1 à 64 utilisent aussi une table immuable de
**8 320 octets**, calculée à la compilation avec la formule entière originale.
Elle partage les symétries haut/bas et gauche/droite. Les grands rayons conservent
le calcul direct ; aucun rayon n’est arrondi vers une valeur de cache. Cette table
sert aux cartes, boutons, claviers et ombres dans les trois profils graphiques.

Les cercles calculent deux intervalles par ligne : contour extérieur et centre
à ignorer. Les traits diagonaux limitent leur parcours à une bande conservatrice,
calculée avant les projections par pixel. La marge de deux unités Q8 couvre les
troncatures des deux coordonnées de projection. Les extrémités, les segments de
longueur nulle et les limites d’anticrénelage gardent leur calcul exact. Les tests
comparent ces parcours aux formules scalaires précédentes, y compris les grandes
coordonnées, les orientations inversées et les faibles épaisseurs.

Les halos composent leur intérieur constant par lignes et calculent la décroissance
seulement sur la couronne visible. Le texte découpe chaque glyphe une fois avant
de mélanger les lignes visibles de son masque A8. Les avances fractionnelles,
le remplacement des caractères absents et les coordonnées saturées sont conservés.
Ces chemins n’allouent ni image intermédiaire ni cache supplémentaire. Le backend
GPU reçoit les mêmes primitives et conserve ses shaders existants.

## Mesures et contrôles reproductibles

```sh
source scripts/env.sh
cargo run --offline --locked --release -p gen-ui --example render_cost -- artifacts/render-cost.json
cargo run --offline --locked --release -p gen-ui --example render_cost -- artifacts/render-retained.json --retained
cargo run --offline --locked --release -p gen-ui --example render_cost -- artifacts/render-verified.json --retained --verify-pixels
cargo run --offline --locked --release -p gen-ui --example material_cost -- artifacts/material-cost.json
python3 scripts/check_gpu_shaders.py --output artifacts/shader-link.json
python3 scripts/smoke_launcher_space.py --graphics ramfb --screen 480x800 --gic 3
python3 scripts/smoke_tasks.py --graphics ramfb --screen 480x800 --gic 3
```

Le banc hôte mesure cinq répétitions de 240 images par scénario et par profil.
Le mode par défaut force les invalidations de scène pour comparer le rendu
complet à un binaire de référence conservé. `--retained` rejoue les gestes sans
ces invalidations et mesure aussi les dommages publiés. Les entrées, la création
des modèles et les captures restent hors chronométrage. Ces coûts excluent la
mise à l’échelle, le scanout et le matériel de la tablette.
`--verify-pixels` calcule une empreinte de tous les pixels de chaque image hors
chronométrage, pour comparer les binaires avant/après. Le banc `material_cost`
isole flous, optique stable et à paramètres continuellement variables, ombres,
surfaces opaques/en fondu, aperçus redimensionnés,
texte, anneaux, traits et halos : 20 passages de chauffe, puis
200 mesures, avec remise à zéro de l’entrée hors chronométrage. Les coûts de
ces primitives ne s’additionnent pas aux gains des parcours complets.

Le contrôle des shaders emploie la bibliothèque VirGLRenderer installée et EGL
surfaceless avec llvmpipe. Il traduit les sources TGSI et vérifie six programmes
GL réellement liés, sans téléchargement ou GPU physique. Ce test ne remplace pas
la comparaison visuelle d’un périphérique GPU. Les références de son protocole
sont les [déclarations de l’API](https://chromium.googlesource.com/chromiumos/third_party/virglrenderer/+/refs/heads/master/src/virglrenderer.h)
et le [protocole VirGL](https://chromium.googlesource.com/chromiumos/third_party/virglrenderer/+/refs/heads/master/src/virgl_protocol.h).

Depuis la refonte de continuité, `render_cost` émet les quatre traces distinctes
`continuity-v1` (contrôles, rails, Téléphone embarqué, recherche de dossier).
Le schéma 2 ajoute p99, maximum et coût à froid. Les anciennes scènes Récents
restent attachées aux binaires conservés et ne sont pas renommées en rails
pour une comparaison artificielle. Seules les treize primitives inchangées
peuvent être appariées à l’ancienne référence `material_cost` ; la nouvelle
microcharge de grille possède son propre nom. Le bilan courant est
**PENDING**, selon les [contrats d’efficacité](performance-contracts.md).

## Apparence, génération et mouvement du fond

Le [modèle d’apparence](appearance.md) conserve le cache optique et les surfaces
existants. La nouvelle LUT renforce la déformation à qualité Maximum ; le reflet
neutre est replié dans la teinte avant rasterisation. La génération des orbes
réutilise 5 760 octets de termes X immuables et calcule les termes Y par ligne,
avec preuve pixel à pixel des arrondis historiques pour toutes les palettes.
Pendant un swipe, seuls les indices de lecture changent : les intérieurs
utilisent les spans communs, les bords sont clampés sans tampon supplémentaire.
