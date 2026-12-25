# Verre et fond natifs

**Paramètres → Affichage et luminosité** propose **Effets de verre** et
**Fond et couleurs**. Les pages utilisent le catalogue, les listes, les curseurs,
les retours et les transitions communs. Leurs aperçus sont dessinés par le moteur
réel ; aucune image de maquette ou surface supplémentaire n’est ajoutée.

## Configuration

Les nouvelles installations suivent la capture choisie : réfraction **90 %**,
transparence **100 %**, contour **0 pt**, teinte neutre automatique et concentration
**75 %**. Ces valeurs s’appliquent dès la première configuration.
Les préférences déjà enregistrées restent conservées ;
**Restaurer le verre OGEN** rétablit ces valeurs sans changer le fond, la main
préférée ou le profil graphique. Le fond conserve
exactement ses couleurs : supérieur `080E1B`, inférieur `101327`, orbes `237469`,
`594284`, `263E7E`, lignes `A7C7EF` et grain `B4C9EB`.

OGEN, Océan, Aube et Aurore proposent chacun un ensemble fond/teinte du verre.
Un thème ne modifie ni l’intensité, ni la transparence, ni le contour, ni la concentration, ni le profil
graphique. Un ensemble modifié apparaît comme personnalisé : aucun identifiant
persisté ne peut contredire ses couleurs. Chaque couleur, y compris les détails
du fond, possède un éditeur RVB de 0 à 255 par canal, avec aperçu et valeur
hexadécimale. La teinte automatique se rétablit séparément.

La transparence calibre la densité des rôles : 78 conserve leurs valeurs
historiques, 0 est opaque et 100 supprime la teinte de transmission. Le reflet
angulaire reste une propriété de la réfraction. Les contours gardent leurs
proportions par rôle, avec une largeur de référence réglable de 0 à 4 unités
logiques, affichées en points (`pt`) indépendamment de la densité physique.
Le contraste renforcé garde la priorité opaque ; les fenêtres natives
et le retour inverse des touches restent des rôles distincts du verre.

**Concentration optique** agit sur la largeur de la couronne réfractive,
indépendamment du contour dessiné. À 0, le verre conserve sa courbure Bulle ;
à 100, la déformation et son reflet se resserrent dans un biseau de 2 points,
autour d’une face plate plus grande. « Diamant » désigne ce biseau optique,
sans changer la silhouette ronde du composant. Les positions intermédiaires
ont une précision de 1/256 de point, et non des paliers de pixels entiers.
L’intensité règle toujours l’amplitude, la transparence la transmission et le
contour uniquement le trait : aucun de ces réglages ne remplace l’autre.

Un déplacement horizontal verrouille l’ajustement d’un curseur après 3 points
et après confirmation de sa direction. Un swipe vertical commencé sur sa piste
fait défiler la page. Ce seuil précis appartient au curseur commun ; il ne
réduit pas le seuil des gestes de navigation.
La poignée de 24 unités conserve une cible tactile de 44 unités. La saisir sur
un bord ne change pas la valeur : le déplacement suit l’ancrage initial du doigt.
Toucher ailleurs sur la piste choisit directement la valeur correspondante.
Le placement arrondi de la poignée et sa lecture sont inverses pour toutes les
valeurs RVB ; un appui au même endroit ne peut donc pas faire dériver un canal.
Un léger décalage au relâchement garde l’identité du curseur et la valeur choisie
au début de l’appui ; il ne rejette pas la commande pour un arrondi différent.
La recherche de Paramètres ouvre directement une couleur nommée ; les aperçus
et les canaux génériques sans propriétaire ne sont pas des résultats isolés.
Le plafond de 160 indices reste inchangé, applications incluses.

L’état de Paramètres possède seul la couleur en cours d’édition. Une révocation
efface la requête et les données privées en préservant ce propriétaire public,
comme la route administrative qui reste ouverte. Un changement de propriétaire
sur la même page annule l’ancienne capture tactile et invalide ses préparations
graphiques ; un glissement retardé ne peut pas modifier une autre couleur.

## Propriétaires

| Couche | Responsabilité |
| --- | --- |
| `gen_desktop::appearance` | RGB validé, style, palette, thèmes et mutations idempotentes |
| `Desktop` et son codec | Révision, préférences bornées et migrations |
| Catalogue et état Paramètres | Projections, propriétaire de couleur et actions typées |
| `Canvas`, matériaux et icônes | Style commun, contraste et échantillonnage autorisé |
| `gen_graphics::glass` | Profil optique Q14 et modèle CPU/GPU partagé |
| `gen_graphics::wallpaper::Offset` | Pose publique bornée, sans horloge ni pixels |
| Compositeurs | Sources retenues, dommages, clés et effacements privés |
| Hôte et backend GPU | Staging, retrait des lecteurs, upload et récupération |

La normale de la couronne suit `sin(theta) = 0,98 × t × (2 − t)`. La déformation
devient visible sur davantage du bord, avec un centre plat et une couronne
bornée à 18 unités. Sa largeur physique suit
`e = e0 − floor((e0 − 512) × concentration / 100)`, en Q8, avec
`e0 = clamp(rayon / 2, 2, 18) × 256`. Le CPU ne parcourt que la borne entière
supérieure ; le calcul optique garde la largeur sous-pixel exacte. La forme
Bulle à 0 garde les pixels historiques de la primitive pour les mêmes autres
paramètres. Le CPU conserve ses plans et sa LUT Snell/Schlick ; le GPU
emploie le même modèle et un indice 1,5. La table se reproduit avec
`scripts/bake_glass_profile.py --check`.

Le matériau système replie la réflexion neutre air/verre F0, jusqu’à 4 %, dans
ses paramètres de teinte existants : le fond reçoit de la lumière plutôt qu’un
simple voile sombre. Ce calcul se fait par matériau, avant les pixels, sans
commande, passe ou lecture de texture supplémentaire. L’instance GPU conserve
ses 88 octets. Les textes et glyphes sont composés ensuite et restent nets.
Les extrémités plate et entièrement claire conservent leur représentation.

Le fond procédural est mémorisé. Le pager pilote son échantillonnage avec un
décalage maximal de 18 unités horizontales et une trajectoire verticale de 6.
La pose respecte la main préférée, suit les inversions, reste figée sous le
centre de contrôle et conserve le parent réel d’une fenêtre. Elle ne crée aucun
réveil au repos. Low et le mouvement réduit désactivent ce déplacement.

Le verre échantillonne la même pose que le fond. Le CPU garde ses spans SIMD au
centre et répète uniquement les bords clampés ; le GPU déplace les coordonnées
des textures existantes. Les sources composées privées ne reçoivent jamais ce
déplacement. Leur transmission reste filtrée et leurs effacements de sécurité
précèdent toujours leur réutilisation.

## Caches et mémoire

Le fond est régénéré seulement quand sa palette change. Les termes horizontaux
des orbes occupent **5 760 octets immuables** pour la largeur logique 480 ; les
termes verticaux se calculent par ligne. Tous les pixels et arrondis restent
identiques à la formule d’origine pour une même palette.

Les clés couvrent style, palette, pose, contenu, profil et révisions de sécurité.
La clé géométrique ajoute la concentration au rayon et à l’intensité, sans
agrandir les quatre réservations de rayons. Les plans plus concentrés parcourent
une couronne plus étroite. La largeur Q8 entre dans les paramètres de dessin
existants ; l’encodeur normalise les anciennes commandes en unités entières.
Le shader courant décode cette largeur avec un seul produit supplémentaire,
sans nouvelle texture, instance, passe ou table de profil.
La capture commune conserve un octet de valeur initiale ; le curseur historique
l’emploie aussi pour sa réfraction source : le
fond demeure figé, l’aperçu suit la valeur courante et le filtre est reconstruit
au relâchement si la valeur a changé. Un appui sans modification conserve son
filtre. Une reconstruction froide retrouve exactement cette source.
Les icônes lisent le même contexte Canvas que les autres matériaux.

Un thème remplace WALLPAPER dans sa réservation après retrait des lecteurs en
vol. VirtIO et le backend tablette exigent des dimensions, un format et un
mapping identiques ; `Busy` ne modifie pas la texture. VECTOR reste également
actualisable, le logo et la police restent immuables. Le filtre FROST est
invalidé une fois par palette. Les préparations GPU gardent leur validation et
leur commit après soumission acceptée. Une erreur utilise la récupération
normale, sans réinitialisation GPU pour changer de couleur.

Aucun tampon plein écran, texture, capacité de commandes ou cache optique n’est
ajouté. Les allocations restent interdites pendant les gestes. L’optique plus
visible est une amélioration de qualité en Maximum, pas une revendication de
gain algorithmique ; Équilibré et Low conservent leur politique. Les preuves et
la référence compilée figurent dans `artifacts/liquid-glass/`.

## Persistance

OGDP/11 conserve les **27 octets** de style et de couleurs d’OGDP/10 et ajoute
un octet de concentration validé de 0 à 100. Les 64 cases des contrôles
sont compactées en nibbles : 0–11 pour les identités, 15 pour une case vide ;
12–14 sont refusés. Cette économie de 32 octets maintient les trous et échanges
dans la capacité historique de 4 096 octets. La preuve supérieure passe de
4 081 à **4 077 octets**, avec catalogue et widgets maximaux.

OGDP/1–10 reste lisible. La concentration absente vaut 0 ; les autres champs
enregistrés ne sont pas remplacés par les nouvelles valeurs initiales.
Pour OGDP/1–9, les champs d’apparence absents prennent les valeurs historiques,
sans remplacer la réfraction enregistrée, les tags, les placements ou la main
préférée. Les anciennes images limitées à OGDP/10 ne lisent pas ce nouveau record ;
les formats du coffre et d’OGSC ne changent pas. Le service existant regroupe les
modifications et persiste le document authentifié/chiffré avec Gen-Cypher v7,
hors du rendu et des gestes, avec ou sans compte cloud.

## Vérification

```sh
source scripts/env.sh
make verify-core verify
python3 scripts/bake_glass_profile.py --check
python3 scripts/check_gpu_shaders.py --output artifacts/liquid-glass/shader-link.json
python3 scripts/smoke_appearance.py --gic 3 --screen 480x800
python3 scripts/smoke_glass.py --gic 3 --graphics ramfb --screen 480x800
cargo run --locked --offline --release -p gen-simulator -- --glass-demo --output artifacts/liquid-glass/after/frame.ppm
python3 scripts/export_ui_preview.py artifacts/liquid-glass/after
```

Les tests couvrent plages, migrations, deux mains, profils, cache froid/chaud,
sources, annulations, révocation et verrouillage. QEMU utilise un disque jetable
pour vérifier les commandes natives et leur restauration après redémarrage
chiffré. La liaison GL logicielle et les modèles de driver ne mesurent pas la
présentation sur GPU physique.

### Binaire natif de la tablette

Le nouveau shader est compilé deux fois avec le compilateur G71 déjà présent,
avec résultats identiques et provenance complète. `glass-liquid.frag.bin` est
sélectionné par la bibliothèque courante. Le décodage Q8 porte le shader courant
à **2 144 octets**, contre 2 128 pour le modèle Bulle précédent et 2 112 pour
l’ancienne référence diagnostique. Le placement aligné est calculé à la
compilation : l’ensemble utilise toujours **9 408 octets** dans la même
réservation RX de 12 Kio. Le vertex et les cinq autres fragments restent inchangés.

Les anciennes mesures publiques de matériaux conservent leur binaire et leur
source figés (`reference/shaders/glass-v1.frag.tgsi`). Elles ne qualifient pas le
nouveau modèle. `compositor-current.origin.json` lie les sources actuelles aux
programmes courants ; ses drapeaux de qualification matérielle restent faux.
Les tests séparent explicitement bibliothèque active et référence diagnostique,
avec contrôles des ABI, mappings, espaces de padding et limites. Aucune nouvelle
qualification matérielle ni installation accélérée n’est revendiquée.
