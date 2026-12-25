# SVG natifs et icônes système

OGEN utilise deux profils explicites, sans moteur Web. `ogen-svg-1` reste le
format des emblèmes d'applications historiques. `ogen-svg-2` ajoute un importeur
hôte, un format compilé `OGV2`, un rasteriseur portable et des ressources
applicatives signées. Le noyau ne contient ni analyseur XML, ni lecteur de fichiers
SVG, ni script d'animation. Les sources sont compilées avant signature.

## Profil `ogen-svg-2`

| Fonction | Support |
| --- | --- |
| Géométrie | `path` M/L/H/V/C/S/Q/T/A/Z, absolu/relatif ; rect et coins arrondis, circle, ellipse, line, polyline, polygon |
| Contours | largeur, extrémités butt/round/square, jointures miter/round/bevel, miterlimit, tirets et décalage |
| Composition | groupes imbriqués, opacité de groupe, nonzero/evenodd, transformations affines, `viewBox`, alignements meet/slice/none |
| Peintures | couleurs SVG, `currentColor`, opacités, dégradés linéaires/radiaux, stops, unités et transformations, pad/repeat/reflect, héritage interne |
| Références | `defs` et `use` locaux, cycles refusés ; clipPath userSpaceOnUse avec une forme composée |
| Styles | attributs de présentation et déclarations `style` locales héritées, sans feuille CSS |
| Animation | `animate`, `animateTransform`, `set` ; opacité, couleur, translation, échelle, rotation, chemins compatibles ; linéaire/discrète/spline, délai, répétition, freeze/remove |

Le morphing exige des commandes et sous-chemins compatibles ; les arcs animés
doivent être convertis en courbes cubiques. Les rotations interpolent l'angle,
pas les coefficients d'une matrice. Les contours animés doivent aussi conserver
la topologie de leur représentation préparée, sinon l'import échoue.

Sont notamment refusés : scripts, événements, DOM, ressources externes,
`foreignObject`, images, texte/polices incorporées, filtres, masques, patterns,
CSS global, viewports SVG imbriqués, animations additives/accumulées, skew animé,
timing lié à des événements, animation de clips/dégradés et union de plusieurs
enfants indépendants d'un clipPath. Les
attributs non pris en charge produisent une erreur identifiant l'élément.
Ce profil n'est pas une implémentation complète de SVG 2/SMIL.

La sémantique est fondée sur les chapitres W3C [chemins](https://www.w3.org/TR/SVG2/paths.html),
[peintures](https://www.w3.org/TR/SVG2/painting.html) et
[animations](https://www.w3.org/TR/SVG11/animate.html). Les tests de référence
comparent les images statiques à librsvg/Cairo ; les différences de couverture
sur les bords ne sont pas présentées comme une égalité bit à bit.

## Propriétaires et limites

`crates/vector` possède les géométries validées, l'horloge, le rasteriseur et
l'atlas. Sa feature `compiler` est réservée aux outils hôte. L'UI ne fait que
placer une ressource déclarée et composer une image complète. Le superviseur
prépare les pixels entre les images, puis publie ensemble pixels et placements
après un transfert réussi ; `Busy` garde l'image précédente.

| Ressource | Borne |
| --- | --- |
| Source UTF-8 / ressource OGV2 | 128 Kio / 256 Kio |
| Ressources d'un paquet | 32 identifiants, 1 Mio au total ; paquet complet 2 Mio |
| Géométrie chargée partagée | 2 Mio, réservation avant décodage, `Arc` compté une seule fois |
| Document | 256 chemins, 4 096 arêtes préparées, 768 commandes, profondeur 8 |
| Animation | 16 pistes/document, 64 clés/piste, 8 instances animées visibles |
| Atlas applicatif | 256 × 128 RGBA ; 32 placements maximum ; erreur si le placement ne tient pas |
| Pixels CPU de l'atlas | deux images RGBA + tuile de travail : 384 Kio |
| Scratch | 179 448 octets sur cible 64 bits, plafond 256 Kio ; réutilisé, sans allocation pendant préparation/dessin |
| Pixels GPU applicatifs | une texture privée de 128 Kio, sans nouveau framebuffer |
| Pas de préparation | 4 lignes, géométrie et intersections bornées ; aucune publication partielle |

Le placement a sa taille logique déclarée, sans réduction automatique de
résolution. Le rasteriseur autonome accepte jusqu'à 512 × 512 ; le contrat de
scène applicatif est plus petit pour partager l'atlas. Une réservation
conservatrice du décodeur peut refuser un chargement proche du plafond de 2 Mio.
Le refus ne réutilise jamais des pixels appartenant à une autre ressource.

Le scratch conserve un seul plan de géométrie entre les tranches de quatre
lignes : une référence `Arc<Resource>` garde l'identité immuable vivante, et la
clé inclut dimensions, temps échantillonné, couleur courante et réduction des
mouvements. Un document statique ignore seulement le temps. Changer une entrée,
utiliser l'API de document emprunté ou effacer les pixels invalide ce plan. Il
partage la charge de géométrie existante ; il ne crée ni surface supplémentaire,
ni cache global. La préparation ajoute une matrice inverse de peinture et quatre
bords par commande, dans le plafond de scratch de 256 Kio déjà comptabilisé.
Ces données évitent les inversions par pixel et les parcours hors géométrie,
sans modifier les arrondis ni la couverture des bords.

Une republication de scène dont les vecteurs sont inchangés conserve le travail
en cours et l'image prête à transférer. Le contrôle compare propriétaire de
ressource, nœud, placement, horloge, génération et apparence ; une modification
réelle recommence la préparation. L'horloge ne se réancre pas lorsque la visibilité
reste identique. Le superviseur lit la prochaine échéance après la publication,
qui peut terminer l'animation, et retire alors le réveil devenu inutile.

Les animations sont rasterisées incrémentalement sur CPU, puis composées par le
backend CPU ou GPU existant. Ce n'est pas une tessellation de chemins par le GPU.
Une échéance nominale de 16 ms n'est pas une garantie de 60 FPS : le coût dépend
de la géométrie, de la surface et du matériel. Les images statiques n'entretiennent
pas de réveil ; masquage et pause arrêtent l'horloge. Réduction des mouvements
fige les boucles décoratives et choisit l'état final des animations finies
conservées. Aucun paramètre de sécurité ne dépend de ces choix.

La géométrie du paquet est publique et immuable ; les surfaces préparées dans le
contexte d'une application sont privées. Verrouillage/révocation effacent les
images, la tuile et les lignes de scratch. Le pilote natif réserve l'atlas dans
ses régions privées et conserve les barrières de fin de lecture avant transfert.
Le rendu CPU ne redessine que la région des nœuds vectoriels lorsqu'aucune autre
transition ne change ; un test compare ce résultat à une recomposition complète.

## Applications et SDK

L'ABI 4 ajoute `NodeKind::Vector`, `vector::AssetId` et huit commandes d'animation
au maximum. Les anciens ABI 2/3 et OGSC/1–5 restent lisibles. OGSC/6 transporte les
références et commandes, jamais du XML, des pixels ou un shader applicatif.

Dans le manifeste JSON :

```json
{
  "abi": 4,
  "vectors": [{"id": 1, "name": "activity", "svg": "icons/activity.svg"}]
}
```

Ce fragment complète les champs ordinaires du manifeste. Les chemins restent
sous son répertoire, y compris après résolution des liens symboliques.
`gen-app-tool pack` compile les sources, inscrit leurs empreintes dans le
manifeste CBOR/4 et crée GAPP/2. Sa signature lie l'en-tête, le manifeste,
l'empreinte de l'ELF et celle de toute la table de ressources. GAPP/1 conserve son
encodage et sa vérification. Le Store utilise le même validateur Rust borné et
ne publie pas de balisage SVG dans son catalogue Web.

```rust
use gen_app_sdk::{vector::{AssetId, Control}, uix::{Bounds, View}};
// `scene` appartient à l'application ; `generation` change pour chaque commande.
let mut view = View::new(&mut scene, "Activité");
view.vector(3, AssetId::new(1)?, Bounds::new(208, 40, 64, 64), "Chargement");
view.animate_vector(3, generation, Control::Pause);
view.finish()?;
```

Contrôles : Play (repart de zéro), Pause, Resume, Seek(ms), Stop. Une génération
non nulle évite de réappliquer une commande lors d'une republication de scène.
Les références sont validées contre le paquet de l'instance, pas contre une
bibliothèque globale d'identifiants. L'exemple complet est dans
`user/counter/manifest-vectors.json` et la feature `vectors` du compteur : le
bouton alterne pause/reprise. Les icônes de lancement `icons.dark/light` gardent
leur profil SVG1 et leur verre/couleur ; `vectors` désigne le contenu des vues.

## Famille d'icônes système

Les 38 sources originales sont dans `crates/ui/assets/icons/system/` : grille 24,
contour de 1,75, extrémités et jointures rondes, silhouettes monochromes. La
teinte reste celle du rôle sémantique (normal, actif, désactivé, contraste élevé).
Les sept identités applicatives utilisent les mêmes sources, avec leur accent
propre et leur cercle de verre commun. Il n’existe plus de second dessin Rust
pour ces applications : modifier le SVG puis le régénérer met à jour ses
différents points d’entrée et les actions correspondantes.

Le dessin réutilise `icons::draw` : masques CPU immuables aux tailles 16, 20, 24,
28, 32, 36, 48 et 56 ; un glyph par icône sur GPU avec les densités 1×/3×/5×
existantes. Les autres tailles sont échantillonnées dans le masque disponible.
Les informations variables comme le niveau de batterie restent des primitives
pilotées par leur état. Il n'y a ni XML, ni flou, ni construction de chemin par
icône et par image.

Les atlas A8 combinés sont stockés en RLE et décodés une seule fois au chargement
GPU. La validation des longueurs précède toute écriture. Le changement ne modifie
pas le format alpha ni les coordonnées des anciens glyphes. Coûts supplémentaires :
371 488 octets de masques CPU, 245 760 / 1 409 024 / 3 489 792 octets GPU selon la
densité, plus 131 072 octets pour les ressources applicatives. Au maximum, cela
reste sous le plafond de 4 Mio supplémentaires de pixels GPU.

Sur MT6763, la réservation exacte passe de 42 164 224 à 43 708 416 octets :
1 409 024 d'icônes 3×, 131 072 d'atlas privé et 4 096 de tables. Les trois sorties
scanout, gardes et effacements sont conservés ; les tests du BSP recomputent la
réservation exacte. La compression des ressources garde le noyau ARM64 dans son
budget de chargement existant, sans relever ce budget.

## Régénération et validation

```sh
source scripts/env.sh
cargo build --offline --locked --release -p gen-vector-tool
python3 scripts/bake_system_icons.py
cargo fmt --all
make verify-core
python3 scripts/check_svg_reference.py
python3 scripts/smoke_vectors.py --gic 3
```

`bake_gpu_fonts.py` appelle aussi le générateur d'icônes. Les builds ordinaires
consomment les fichiers vérifiés du dépôt. Les tests `icons::tests` de `gen-ui`
recompilent les sept SVG applicatifs sur l’hôte et comparent exactement leurs
OGV, leurs huit masques CPU et les pixels des trois atlas GPU. Une modification
de source sans régénération échoue donc dans `make verify-core`. Le rendu ne
charge jamais ces sources. La refonte des identités ne change ni les dimensions
des atlas, ni les 371 488 octets de masques CPU, ni les réservations du BSP.
Le comparateur nécessite librsvg,
PyGObject, Cairo et Pillow sur l'hôte ; il conserve son rapport dans
`artifacts/svg-v2/reference.json`. Le smoke utilise un disque jetable et ne
contacte aucun périphérique physique. Son option `--graphics virgl` nécessite
un nœud graphique hôte accessible. Les tests hôte ne mesurent pas les FPS ni
la présentation du panneau d'une tablette.

Pour mesurer uniquement le rasteriseur sur l'hôte, conserver le binaire avant
modification puis compiler `cargo build --offline --locked --release -p gen-vector
--features compiler --example raster_cost`. L'exemple reçoit le chemin du rapport
JSON. Il couvre cinq contenus, trois tailles et les états froid, chaud et animé,
avec 24 images par cas, quatre lignes par appel et empreintes des pixels hors
chronométrage. Comparer les binaires en ordre référence/candidat/candidat/référence
sur le même CPU, sans compilation concurrente ; conserver médiane, p95, maximum
et arêtes préparées. Les empreintes et pixels couverts doivent rester identiques.
Les rapports de l'optimisation retenue sont dans `artifacts/svg-v2-hardening/`.
