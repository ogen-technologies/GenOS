# Configuration des écrans

Le [cœur GPU et sa qualification native](native-graphics.md) décrivent la
séparation rendu/présentation, les règles de récupération et l'état des portages.

Le profil choisit la définition du framebuffer QEMU, les dimensions logiques du bureau et la mémoire réservée. Les noms sont des préréglages de développement, sans lien avec une marque ni avec un pilote de téléphone physique. Les outils utilisent Python 3.11 ou ultérieur, notamment son lecteur TOML standard.

```sh
source scripts/env.sh
make displays
make display-info SCREEN=phone-qhd
make run SCREEN=phone-fhd                 # 1080 × 2400
make run SCREEN=phone-qhd GIC=3           # 1440 × 3200
make run SCREEN=1200x2600                 # dimensions personnalisées
make run SCREEN=1080x2400 LAYOUT=classic  # comparaison avec le bureau historique
```

`SCREEN` accepte un nom de [config/displays.toml](../config/displays.toml) ou `LARGEURxHAUTEUR`. Ce fichier contient aussi le profil par défaut : `phone-hd`, 720 × 1600, pour limiter le coût du rendu logiciel. Modifier sa clé `default` change durablement le choix de `make run`, `make headless`, `make sim` et `make demo`. Un argument `SCREEN` le remplace pour une invocation. Les commandes directes `build_kernel.py`, `run_qemu.py` et `run_preview.py` acceptent `--screen` et `--layout`.

Le changement s'applique **au prochain lancement**, après recompilation automatique. Fermer la fenêtre QEMU courante puis relancer la commande. Redimensionner sa fenêtre GTK ne reconfigure pas le framebuffer invité. Il n'y a pas encore de changement de mode à chaud dans Paramètres ; cette vue affiche la définition et le type de disposition en cours.

Les raccourcis `./ogen-qemu iphone`, `mobile` (ou `galaxy`), `tablet` et `pc`
chargent l’environnement et sélectionnent respectivement 1206×2622, 1080×2340,
1600×2560 portrait et 1920×1080 paysage. Les formats mobiles reprennent ceux
de l’[iPhone 17 Pro](https://support.apple.com/en-us/125090), du
[Galaxy S25](https://www.samsung.com/ca/business/smartphones/galaxy-s/galaxy-s25-sm-s931wzdexac/)
et du [Galaxy Tab S9](https://www.samsung.com/uk/business/tablets/galaxy-tab-s/galaxy-tab-s9-wi-fi-graphite-256gb-sm-x710nzaeeub/).
Les presets ne changent pas le BSP en émulation d’un téléphone commercial.

`./ogen-qemu pc` utilise le BSP x86-64 UEFI, ses fenêtres natives et la sortie
GOP CPU Full HD. `desktop` conserve la géométrie 1:1 de 800×600 à 1600×1000 ;
le mode 1920×1080 choisit explicitement une interface 1280×720 à **150 %**.
Le scanout reste en 1920×1080 et l’agrandissement bilinéaire réutilise le scaler
commun. Ce choix de densité est annoncé avant compilation et dans `ui display` ;
ce n’est pas un gain algorithmique ou une accélération GPU.

Ce mode occupe 8 294 400 octets dans le shadow GOP existant de 8 Mio et
19 048 576 octets dans les 32 Mio du compositeur. L’arène privée de présentation
reste à 8 Mio. Aucun nouveau tampon ni agrandissement d’arène n’est ajouté.
L’alternative d’une composition 1920×1080 logique dépasserait les 32 Mio ;
elle nécessite une autre admission explicite. Les régions de dommages et les
coordonnées du pointeur passent par le même `Viewport`, sans géométrie dédiée
dans les vues. Les profils existants gardent leurs dimensions et leurs budgets.

Le raccourci `./ogen-qemu pc-wide` (alias `pc-ultrawide`) sélectionne
**3440×1440**, interface **2292×960 à 150 %**. La géométrie logique reste un
multiple de quatre pour le filtre existant. Le `Viewport` uniforme occupe
3438×1440, avec une marge noire d’un pixel par côté ; la sortie QEMU reste
exactement 3440×1440. Le header de 48 unités reste à 72 pixels physiques.

Ce profil réserve 20 Mio de shadow GOP (19 814 400 octets utiles), 48 Mio de
composition (45 262 336 octets utiles) et conserve les 8 Mio de présentations.
Le VGA virtuel annonce ce mode par EDID et réserve 32 Mio de VRAM. Les enfants
DMA sont disposés successivement dans les 64 Mio existants, sans recouvrement ;
le compositeur et les présentations sont disjoints dans les pages possédées
par le chargeur et le BSP. Seul ce profil agrandit les réserves ; les profils
historiques gardent leur échelle, leurs adresses et leurs budgets. Le coût en
pixels augmente explicitement : ce choix de densité n’est pas une optimisation
algorithmique. La mise à l’échelle, les clips, dommages et effacements privés
conservent leurs propriétaires communs.

## Définition, disposition et netteté

`adaptive` conserve une largeur logique de 480 unités et adapte la hauteur au rapport de l'écran, entre 800 et 1200 unités. Elle est arrondie à un multiple de quatre pour les caches de flou. La recherche suit sa projection contextuelle ; clavier, favoris, capsule Communication et commandes de bas de panneau suivent leurs ancrages inférieurs. Les listes d'applications et de widgets gagnent de la hauteur sans agrandir leurs boutons. Les zones tactiles et le dessin partagent les mêmes projections de mise en page.

`classic` conserve 480 × 800 unités, avec des marges si nécessaire. Les formats plus larges que ce bureau minimum, notamment 800 × 1280, gardent également leurs proportions avec des marges en mode adaptatif. La rotation et une disposition de tablette en paysage ne sont pas implémentées. Les erreurs de format sont explicites ; aucun profil ne remplace silencieusement la définition demandée.

Le mode `GRAPHICS=auto` sonde EGL/VirGL, puis démarre une instance de validation sans disque ni réseau pour vérifier le pilote Rust, les shaders et les budgets du profil. Il sélectionne ensuite le GPU ou annonce explicitement le repli RAMFB. `GRAPHICS=virgl` refuse le démarrage si la validation échoue ; `GRAPHICS=ramfb` force le rendu logiciel. La définition demandée reste identique.

Le chemin GPU rasterise les formes, contours et dégradés dans les pixels physiques. Les glyphes Lato et le logo existent en densités 1×, 3× et 5× précalculées ; le palier adapté est téléversé au démarrage. Le layout et le hit testing restent en unités logiques. Le chemin RAMFB conserve la composition logique et son agrandissement bilinéaire. `ui display` indique un rapport de pixels, pas un DPI physique mesuré.

```sh
make run SCREEN=phone-qhd GRAPHICS=auto
make run SCREEN=phone-qhd GRAPHICS=virgl
make run SCREEN=phone-qhd GRAPHICS=ramfb
```

QEMU doit fournir `virtio-gpu-gl-device`, EGL, Mesa et `libvirglrenderer`. Sur cette machine la bibliothèque publique `libvirglrenderer1` est extraite dans `.tools/qemu`, sans modifier les paquets système. Sur un autre hôte, installer les paquets équivalents à sa distribution. Le cache de shaders Mesa local est plafonné à 64 Mio par défaut. Aucun pilote Linux, Android ou code VirGL n'est lié dans l'invité : le protocole et les shaders du compositeur sont implémentés ici en Rust/TGSI.

GTK utilise `gl=on,zoom-to-fit=on` et le GPU choisi par le compositeur de l'hôte. `--render-node`/`GEN_OS_RENDER_NODE` sélectionne le GPU de la sonde et du mode EGL sans fenêtre. GTK ne propose pas ce paramètre : choisir le GPU de cette fenêtre relève de la configuration graphique de l'hôte.

## Contrats et mémoire

| Profil | Framebuffer | UI logique | Pixels du framebuffer | Réservation DMA |
| --- | --- | --- | --- | --- |
| `dev` | 480 × 800 | 480 × 800 | 1 536 000 octets | 2 Mio |
| `tablet` | 800 × 1280 | 480 × 800 | 4 096 000 octets | 4 Mio |
| `phone-hd` | 720 × 1600 | 480 × 1068 | 4 608 000 octets | 6 Mio |
| `phone-fhd` | 1080 × 2400 | 480 × 1068 | 10 368 000 octets | 10 Mio |
| `phone-qhd` | 1440 × 3200 | 480 × 1068 | 18 432 000 octets | 18 Mio |
| `portrait-4k` | 2160 × 3840 | 480 × 852 | 33 177 600 octets | 32 Mio |

Le contrat Rust `gen_hal::display::DisplayConfig` rejette les dimensions hors de 480..2160 en largeur et 800..4096 en hauteur, les formats non portrait, les rapports dépassant 1:2,5 et les surfaces de plus de 8 388 608 pixels. Ce sont les limites validées de cette composition, pas celles de Rust. Le backend GPU vérifie en plus les capacités négociées et son budget de ressources. Le lanceur Python effectue le même contrôle préalable pour donner une erreur utile avant compilation ; le contrat Rust reste obligatoire, y compris lors d'une compilation directe.

`DmaLayout` place 64 Kio de travail après le framebuffer, sur une frontière de page, puis arrondit la réservation aux blocs de 2 Mio du mapper ARM64. Les adresses restent dans `devices/qemu-virt/bsp.rs`. Les files fw_cfg, clavier, pointeur, bloc, RNG et réseau sont séparées des pixels. Les assertions, le contrôle des débordements et la validation du plan mémoire précèdent l'utilisation des pilotes. La totalité de cette région reste non exécutable et inaccessible à EL0. Le tas cryptographique conserve ses 48 Mio, sans redimensionnement implicite. La carte QEMU utilise 256 Mio de RAM : noyau/piles dans une fenêtre de 32 Mio, tas à `0x42200000`, framebuffer/DMA des services à `0x48000000`, et réservation GPU indépendante de 16 Mio à `0x4c000000`.

Le buffer logique et ses caches restent en BSS cacheable, sans allocation par image : 10 183 552 octets pour 480 × 800, 13 546 432 pour 480 × 1068, et 15 204 736 au maximum logique de 480 × 1200, réserve partagée des anciennes miniatures et cache optique de 53 376 octets compris. Le framebuffer est séparé et non cacheable. La réserve historique de la loupe reste de 160 × 160 unités, sans animation décorative continue ; la copie filtrée utilise 3,5 Kio de travail, indépendamment de la définition physique. Une haute définition augmente le coût des copies complètes en mode RAMFB. Le GPU conserve ces surfaces uniquement pour le repli et la capture explicite ; aucune copie des pixels QHD+ vers le CPU ne fait partie du chemin animé.

## Composition continue et portée des mesures

Le lanceur courant transforme la grille des applications ouvertes en rail,
le champ de recherche depuis sa loupe, et le header vers le centre de contrôle.
Les rectangles logiques de `LauncherLayout`, `ControlsLayout`, `SearchLayout`
et de la projection des tâches sont partagés par le CPU, l’enregistrement GPU
et les appuis. Les textes et icônes conservent leurs proportions. Un ancien
bitmap de page aplatie ne remplace pas ces éléments pendant leur réorganisation.

Les ressources de transition existantes conservent leur propriétaire, leur clé
complète et l’effacement privé. Le nouveau trajet ne réserve ni texture par
application ouverte ni tampon plein écran supplémentaire. La composition
reste bornée à 8 192 commandes ; le plafond image/caches CPU reste de 16 Mio,
avec 64 Kio au maximum pour la géométrie optique mutable. Les capacités ne
constituent pas une mesure du travail effectivement exécuté par le GPU.

Les quatre traces `continuity-v1` et leur galerie sont décrites dans
[UI](ui.md) et les [contrats d’efficacité](performance-contracts.md).
La comparaison intégrée de cette passe est **PENDING**. L’hôte courant n’a pas
de nœud `/dev/dri` ; les captures RAMFB et les tests de commandes GPU ne
prouvent donc pas l’équivalence des pixels VirGL. Les résultats historiques
ci-dessous restent attachés à leurs noyaux et parcours d’origine. Aucun gain
de FPS, de présentation physique ou d’énergie n’est déduit des nouvelles
animations.

## Images et validation

Les profils d'un même GIC et d'une même variante de sécurité partagent le cache Cargo. Seuls les ELF publiés et leur empreinte sont conservés séparément dans `target/boot/qemu-gicN/VARIANTE/DIMENSIONS-DISPOSITION/`. Un verrou couvre compilation et publication pour éviter le mélange de deux compilations concurrentes. La publication remplace les fichiers sans modifier l'inode d'une image déjà utilisée par QEMU. Le lanceur refuse une image absente, tronquée ou associée à un autre profil. Cette vérification de cohérence locale ne remplace pas le démarrage vérifié cryptographique.

`make test-tools` vérifie sélection, rejets et correspondance image/profil. Les tests HAL vérifient budgets, débordements, transformations et mémoire DMA. Les tests `gen-ui --test display_layout` s'exécutent sans modification avec les variables `GEN_OS_DISPLAY_WIDTH`, `GEN_OS_DISPLAY_HEIGHT` et `GEN_OS_DISPLAY_LAYOUT` pour chaque format logique.

```sh
make smoke-displays
python3 scripts/smoke_displays.py --gic 3 --screens phone-qhd
python3 scripts/smoke_displays.py --screens phone-fhd --layout classic
GEN_OS_DISPLAY_WIDTH=1600 GEN_OS_DISPLAY_HEIGHT=4000 \
  cargo test --locked --offline -p gen-ui --test display_layout
```

La matrice démarre les vrais ELF et vérifie les dimensions capturées, les compteurs mémoire Rust, les marges, la loupe, la saisie tactile, les swipes, le centre de contrôle et les actions de permission. Journaux et PNG sont dans `artifacts/display-*`. Les captures brutes PPM sont supprimées après conversion. Le simulateur hôte exporte une image **logique** ; les captures QEMU montrent le framebuffer à sa définition **physique**.

## Composition GPU et cadence

`gen-graphics` définit les commandes bornées, les identités de textures système, les capacités, les tokens d'image, les échéances et les histogrammes sans allocation. Les vues existantes enregistrent ces primitives via `Canvas` ; le backend Rust VirtIO-GPU/MMIO encode des commandes VirGL. Les applications n'ont aucun accès aux ressources GPU, aux shaders ou aux adresses DMA.

Le compositeur conserve trois surfaces de sortie, au plus deux images en cours, un fond, des couches de pages en définition native, un fond de panneau et des surfaces de flou aux divisions 4, 8 et 16. Les surfaces existantes appartiennent aux vues natives, sources et transitions retenues. Le lanceur réorganise sa géométrie directement ; l’assombrissement et le mélange du flou utilisent les fonds déjà filtrés. Les textes de premier plan restent nets. Le flou du panneau est reconstruit quand sa source ou l'époque de sécurité change. Les ressources sont comptées avant allocation et plafonnées à 256 Mio ; les dimensions et formats viennent des capacités VirGL vérifiées.

`gen_graphics::coverage::SurfaceRecorder` conserve le contrat de couverture d’une surface retenue : toutes les commandes sont transmises au recorder, sans allocation ni masquage d’un dépassement. `SurfaceCoverage` porte une grille de 8 × 16 cellules sur 16 octets, réunie en au plus 64 rectangles disjoints et élargie pour le filtrage. Ce mécanisme appartient aux primitives communes ; les swipes du lanceur actuel réorganisent directement les éléments et n’aplatissent plus les pages dans ces surfaces. Les propriétaires qui conservent une surface doivent toujours l’effacer entièrement à sa reconstruction, même si le contenu rétrécit, et invalider couverture et cache avec l’époque de sécurité.

`Primitive::Layer` donne un contrat distinct aux pages retenues : source système autorisée, crop borné, échelle logique 1:1, absence de teinte et alpha prémultiplié. Son shader multiplie directement l'échantillon par l'opacité, sans déprémultiplication ni calcul de contour. Les bords des régions partagent les règles de rasterisation des triangles ; ajouter un anticrénelage indépendant à chaque rectangle créerait des raccords. Le pilote associe chaque programme à son état de mélange dans `PipelineState` : source-over prémultiplié pour les couches, alpha droit pour les autres dessins, remplacement opaque pour le fond validé. Les changements de programme et de mélange sont synchronisés après vidage du lot, y compris autour des passes de flou. La vérification des ressources réelles interdit qu'une couche lise sa destination. Les régions d'une page restent dans un même lot instancié ; aucune nouvelle texture n'est réservée.

`Primitive::Backdrop` fusionne le fond opaque, son mélange avec le flou et son assombrissement en un seul passage. Le shader utilise uniquement les textures système WALLPAPER/FROST déjà allouées ; aux extrémités du mélange, il n'échantillonne que la texture utile. Les arrondis intermédiaires RGBA8 sont conservés dans le calcul. Le contrat refuse les sources privées, opacités partielles, crops et décalages ; le pilote vérifie aussi la taille du canvas et interdit une destination qui serait l'une des sources. Les flous gaussiens, le matériau optique et la définition restent identiques. Aucun framebuffer ni readback supplémentaire n'est ajouté au chemin animé.

Le flou GPU commence par réduire la source dans une surface déjà réservée, puis applique deux passes gaussiennes séparables de 33 coefficients, regroupés en 17 lectures bilinéaires par passe. Cette couverture plus dense supprime les répétitions visibles des lettres produites par les anciens échantillons trop espacés. Le rayon est exprimé en unités logiques, indépendamment de la définition de la texture source. Les passes réutilisent les mêmes textures de destination et de travail ; aucune surface supplémentaire n’est allouée.

Les transferts de sommets VirGL sont asynchrones et non synchronisés implicitement. Chaque image possède un buffer distinct, chaque lot une plage distincte ; leur réutilisation attend la complétion. Les files et la commande complète sont bornées. Un dépassement, une réponse invalide ou un délai GPU dépassé réinitialise le périphérique et demande le verrouillage du service, sans afficher un panneau partiellement construit.

`gen_graphics::instance` définit un format d'instance de **88 octets**, contre 112 auparavant : géométrie et paramètres entiers, deux couleurs RGBA8, limites de découpage et source. Son encodage Rust ne fait ni allocation ni calcul flottant. Les coordonnées Q8 restent exactes jusqu'au programme de sommets ; les divisions par les dimensions des textures sont remplacées par des constantes précalculées à leur création/téléversement. La normalisation s'effectue sur le GPU, sans activer les registres flottants du noyau ARM64 `softfloat`. Le contrat expose des formats neutres ; le pilote seul les traduit en attributs VirGL. Les trois buffers d'instances réservent ainsi 594 432 octets de moins. Les instances sont désormais produites directement dans la commande VirGL avec un écrivain borné : le lot temporaire de 22 Kio et sa copie disparaissent. La longueur publiée n’avance qu’après une écriture complète et valide ; aucun mot provenant d’une ancienne image ne peut remplir implicitement la commande.

Le choix du programme distingue géométrie, textures rectangulaires/glyphes, couches retenues, verre optique et composition du fond. Le programme de textures évite les calculs de distance aux courbes inutiles pour ces rectangles, tout en conservant découpage, anticrénelage, dégradés, teinte et alpha prémultiplié. Les images arrondies gardent le programme géométrique. Les passes gaussiennes, la résolution des atlas et les règles de qualité adaptative restent identiques. Cette spécialisation n'ajoute ni texture ni lecture des pixels par le CPU. Les limites du verre, la validation des glyphes et les débordements des clips sont vérifiés dans le contrat Rust avant encodage ; aucune application ne fournit de programme GPU.

Le compositeur partage le contrat `composition::WindowBase` entre CPU et GPU. Une fenêtre native peint toute sa surface avec `Material::Window`, un fond graphite opaque calculé par lignes, sans échantillonner le wallpaper. L’accueil masqué n’est pas composé sous une app plein écran. Paramètres et les autres pages système peignent le même fond ; leurs cartes héritent de ce fond plutôt que de laisser revenir le décor du lanceur. Les captures retenues, régions partielles et transitions natives utilisent le même matériau ; le header fixe et les fondus restent couverts. Pendant la réduction d’une fenêtre, l’accueil reste dessiné autour d’elle. Le montage Communication conserve son verre et les panneaux superposés leur source filtrée existante. Aucun tampon, texture ou passe de flou n’est ajouté. Cette propriété appartient au rendu de confiance, jamais aux déclarations d’une app. Les effacements des cibles et les invalidations de sécurité sont conservés.

Les paquets VirGL, le changement de surface et son flush sont préparés comme un lot unique. `gen_graphics::virtio` valide les tailles cumulées, la capacité et tous les identifiants de fence avant toute réservation ; le pilote garde l'index disponible privé jusqu'à la préparation complète des descripteurs. Deux barrières ordonnent ensuite la publication et une seule notification MMIO. Ce fonctionnement suit la [publication groupée des files VirtIO, §2.7.13](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html). Aucune allocation ni attente supplémentaire n'intervient par image ; les effacements privés, fences et contrôles de réponse restent appliqués.

La cible en mouvement est 120 images/s. Les échéances sont absolues et arrondies vers le futur en ticks ARM ; les images en retard sont fusionnées, sans rafale de rattrapage. Trois fenêtres défavorables réduisent d'abord la qualité du flou, puis la cadence à 90 et 60 Hz ; le retour exige cinq fenêtres confortables. Au repos, seuls les changements et échéances utiles des vues demandent un rendu ; la recherche n’entretient aucune animation décorative. Une cible de cadence ne prouve pas que le moniteur de l'hôte a présenté autant d'images.

`ui stats` sépare préparation de la scène, encodage GPU, copies DMA, soumission, retard de réveil, délai observé de complétion et entrée-vers-soumission. Les percentiles sont des bornes d'histogramme ; la complétion indique le traitement du rendu et sa détection par l'invité. Le protocole utilisé ne donne pas l'instant de présentation physique : `presented=unknown` reste explicite. `ui stats-reset` ouvre une nouvelle fenêtre de mesure. `ui bench` rejoue dix secondes de glissement continu dans la console de développement.

`GRAPHICS_TIMING` expose aussi le nombre de requêtes et de notifications du transport. `TIMER_STATS` mesure séparément le retard à l'entrée de l'IRQ ARM par rapport à l'échéance d'image : il inclut le délai de livraison et les éventuelles périodes d'IRQ masquées, sans l'attribuer arbitrairement au compositeur. La remise à zéro couvre également ces compteurs.

```sh
python3 scripts/smoke_graphics.py --screen phone-qhd --graphics virgl --secure
python3 scripts/smoke_graphics.py --screen phone-qhd --graphics ramfb
python3 scripts/smoke_graphics.py --screen phone-fhd --gic 3
```

Les mesures JSON, journaux et captures compressées sont enregistrés dans `artifacts/graphics-*`. Le test `--secure` provisionne uniquement un disque temporaire : il vérifie la progression de l'UI pendant le KDF Gen-Cypher, puis l'annulation d'un déverrouillage par une révocation. Les captures GPU utilisent une lecture explicite de la texture via `ui capture` ; cette lecture coûteuse est exclue des mesures animées. Les pilotes GPU et les événements de présentation d'un téléphone physique restent à développer.

## Verre optique natif

La classe de fond est commune au CPU et à l’enregistreur GPU : les recettes de
mélange ci-dessous concernent le papier peint public. Au-dessus d’un contenu
composé, la transmission utilise exclusivement son endpoint filtré (255/255),
sans augmenter la teinte. La réfraction s’applique à ce filtré et le reflet de
couronne conserve le net. La classe est incluse dans les stamps des sources et
des scènes préparées ; le repli d’un contexte composé reste filtré. Low choisit
d’abord son fond public, et le contraste renforcé reste prioritaire. Cette
politique utilise les paramètres optiques existants : aucune nouvelle instance,
texture, passe ou instruction shader.

Dans **Paramètres → Affichage et luminosité → Effets de verre**, « Réfraction du verre » règle l’effet de 0 à 100 %, avec un aperçu et trois préréglages : **Plat (0), Doux (45), Intense (90)**. Les nouvelles installations commencent à 85 ; toute valeur sauvegardée reste respectée. Le contraste renforcé conserve ce choix mais utilise un matériau opaque. Le réglage appartient aux préférences OGDP/7 ; les documents OGDP/1–3 sont migrés avec la valeur 45 et OGDP/4–6 conservent leur valeur explicite. Le stockage chiffré existant est utilisé quand le coffre est provisionné et déverrouillé ; les sessions sans coffre restent temporaires.

Le contrat `gen_graphics::glass::Glass` porte l’intensité, la teinte, son opacité et la proportion de fond filtré. `MaterialBackdrop` fournit explicitement les sources nette et filtrée déjà préparées. Les rôles communs utilisent les couples teinte/filtrage 32/24 pour les contrôles et champs, 56/96 pour les cartes et 80/160 pour les fenêtres, sur 255. `Canvas::optical_glass(bounds, backdrop, crop, radius, material)` dessine un cercle, une capsule ou un rectangle arrondi, puis laisse composer les pictogrammes et textes au premier plan. Les icônes d’applications du catalogue, des favoris et de la recherche, ainsi que les dossiers, passent par ce matériau commun. Les miniatures et les emplacements sans fond fourni gardent le matériau simple. Les glyphes ne sont jamais déformés.

La surface reste plane au centre. Son bord optique mesure `clamp(rayon / 2, 2, 18)` unités logiques ; l’intensité règle l’épaisseur optique effective et le reflet. La même géométrie alimente le CPU et les instances VirGL/Mali, sans formule concurrente dans les shaders. La normale du bord suit `sin(θ) = 0,98 × t²`, où `t` progresse du centre vers le bord. Le décalage de lecture est dérivé de Snell avec un rapport air/verre de `1 / 1,5`. La contribution angulaire de Fresnel utilise Schlick, avec un gain de 1,5 plafonné à 96/255 et une réflexion neutre directionnelle. Ces équations s’appuient sur [PBRT, réflexion et transmission spéculaires](https://pbr-book.org/4ed/Reflection_Models/Specular_Reflection_and_Transmission). C’est une approximation optique de l’image de fond fournie, avec une lumière de design fixe : elle ne simule ni une scène 3D complète, ni des objets hors écran. Sur un fond très uniforme ou fortement flouté, la déformation est naturellement discrète.

Le pilote sélectionne un shader TGSI optique dédié uniquement pour `Primitive::Glass`, distinct des programmes de géométrie et de textures. Chaque surface utilise **une commande de dessin**, une ou deux lectures bilinéaires pour la transmission selon le mélange, et au plus une lecture nette supplémentaire pour le reflet de bord. Le fond est déjà disponible dans les textures système : aucun nouveau framebuffer, flou par icône, readback ou allocation par dessin. Les lots sont regroupés par les deux sources et le programme ; le programme principal est restauré après les passes de flou et au début d’une nouvelle image. Les deux sources sont vérifiées, y compris leurs alias de qualité et toute collision avec la cible. Les instructions du programme suivent le [contrat TGSI de Mesa](https://docs.mesa3d.org/gallium/tgsi.html).

L’élargissement à 18 conserve les instances de 88 octets et le code Mali existant : 2 112 octets pour le fragment de verre, 9 344 octets de code total dans la réservation de 12 Kio. La recompilation épinglée est reproductible et le diagnostic de matériau couvre une couronne élargie ; ces preuves hors ligne ne constituent pas une exécution matérielle.

Le rendu logiciel utilise des coordonnées fixes Q8, des normales Q10 et une table interpolée Q14 de 129 paires (516 octets). Un test compare tous les 1 025 points du profil aux équations flottantes : l’erreur absolue reste sous 0,9 %. Le centre évite les calculs de normale ; les lectures alignées évitent l’interpolation ; un reflet sous le seuil d’un pixel n’est pas calculé. Ce chemin ne demande ni calcul flottant, ni allocation par surface. Le curseur garde la capture hors de sa piste, actualise son aperçu pendant le geste, puis invalide les fonds une seule fois au relâchement ou à l’annulation.

Les dimensions, rayon, épaisseur, intensité et opacité sont bornés avant encodage. Les lectures sont limitées au fond autorisé, les boucles de lecture/écriture sur la même texture sont refusées, et les caches privés conservent leur invalidation par époque de sécurité. La primitive n’est pas exposée dans l’ABI applicative : une app ne choisit ni une texture, ni un shader. L’activation du verre ne modifie aucun droit.

```sh
source scripts/env.sh
cargo run --locked --offline --release -p gen-simulator -- --glass-demo --output artifacts/glass-preview/frame.ppm
python3 scripts/export_ui_preview.py artifacts/glass-preview
cargo test --locked --offline -p gen-graphics --test glass -p gen-ui --test glass -p gen-desktop --test preferences
python3 scripts/smoke_glass.py --graphics virgl --screen phone-qhd --gic 3 --bench
python3 scripts/smoke_glass.py --graphics ramfb --screen 480x800 --gic 2
```

La grille de diagnostic compare la déformation à trois intensités avec le vrai matériau. Le test QEMU vérifie les pixels des icônes, les préréglages, la capture tactile, le contraste et les changements de shader. `--bench` compare deux séquences animées sans capture pendant la mesure et conserve les résultats dans `artifacts/glass-*.json`. La cadence adaptative et l’ordonnancement de l’hôte influencent ces mesures ; elles n’isolent pas le temps GPU du seul shader et ne prouvent pas les images effectivement présentées. Les aperçus sont compressés en PNG et leurs doublons PPM supprimés.

## Mesures de référence

Essais du 5 novembre 2026, QEMU 10.2.1, Cortex-A53 émulé sur un cœur, Mesa Intel UHD Graphics TGL GT1. Chaque mesure rejoue dix secondes de swipe, sans capture pendant la mesure. Les deux essais QHD+ GPU ont été exécutés séparément avec GICv2 et GICv3 ; leur écart ne démontre pas un effet du contrôleur d'interruptions.

| Chemin | Définition | Images soumises/s |
| --- | --- | --- |
| VirGL, composition native | 1440 × 3200 | 70,23 et 76,63 |
| RAMFB, composition logique agrandie | 1440 × 3200 | 15,48 |
| VirGL, composition native | 2160 × 3840 | 48,66 |

Dans l'essai QHD+ GICv2, la préparation, l'encodage, les copies DMA et la soumission prennent ensemble environ 0,82 ms en moyenne dans l'invité. Le réveil arrive en moyenne 8,6 ms après l'échéance demandée. La copie du framebuffer logiciel prend à elle seule environ 50,8 ms par image. Le nouveau chemin supprime ce coût de copie ; il ne supprime pas les délais de QEMU, du pilote et de l'ordonnanceur hôte. Le test de la fenêtre GTK OpenGL et la sonde automatique passent aussi, mais ces chiffres proviennent d'EGL sans fenêtre et ne mesurent pas la présentation physique. Les 120 images/s soutenues ne sont pas atteintes sur cet hôte.

### Passe du cœur : transport, entrées et ordonnanceur

Comparaison QHD+ GICv3 du 5 novembre 2026 : trois démarrages par version, dix secondes de swipe chacun, ordre alterné ancien/nouveau puis nouveau/ancien. Les caches de compilation sont réutilisés ; aucune capture ne perturbe la mesure. Le rapport `artifacts/core-performance-1440x3200-gic3.json` conserve chaque essai, les sommes SHA-256 des deux noyaux et les médianes.

| Mesure médiane | Avant | Après |
| --- | ---: | ---: |
| Envoi à la file GPU, moyenne par essai | 93 µs | 12 µs |
| Copie DMA, moyenne par essai | 19 µs | 10 µs |
| Borne p95 d'envoi à la file | 125 µs | 37 µs |
| Images soumises/s | 85,13 | 85,35 |
| Qualité finale des trois essais | haute / moyenne / basse | haute / haute / haute |

L'envoi coûte environ 87 % de moins dans cette comparaison. Le gain de cadence est négligeable sur cet hôte ; la qualité adaptative reste plus stable. Le nouveau compteur indique environ 6,98 ms de retard moyen dès l'arrivée de l'IRQ, avant le rendu, contre environ 7,07 ms au début du rendu. L'essai isolé du mode TCG à thread unique ne change pas cette limite. Ces observations ne démontrent ni 120 images présentées/s ni la consommation d'un téléphone réel. Les caches privés et la dérivation Gen-Cypher n'ont pas été allégés pour obtenir ces chiffres.

Pour reproduire avec une ancienne image et son manifeste BSP compatible, conservés avant recompilation :

```sh
python3 scripts/benchmark_core.py --baseline /chemin/ancien/gen-kernel --screen phone-qhd --gic 3 --samples 3
```

### Passe du cœur : instances entières et programmes spécialisés

Comparaison du 6 novembre 2026, même cible QHD+ GICv3 et même GPU hôte. Le noyau de référence est conservé avant recompilation ; les essais alternent leur ordre. Le rapport `artifacts/core-integer-high-1440x3200-gic3.json` utilise cinq fenêtres de deux secondes par version, avec qualité **haute** et cible **120 Hz** vérifiées au début et à la fin de chaque fenêtre. Elles s'arrêtent avant les trois fenêtres de surcharge nécessaires à une baisse adaptative. Le test refuse une mesure trop longue ou une qualité différente ; il ne modifie aucune politique du noyau.

| Mesure médiane, qualité haute | Avant | Après |
| --- | ---: | ---: |
| Encodage CPU, moyenne par essai | 343 µs | 125 µs |
| Données par instance | 112 octets | 88 octets |
| Images soumises/s | 80,99 | 80,28 |
| Retard moyen à l'entrée de l'IRQ | 7,28 ms | 7,25 ms |

L'encodage prend environ **64 % de temps en moins** et les instances sont **21 % plus compactes**. La cadence à qualité haute ne progresse pas de façon démontrée sur cet hôte : le retard de livraison des échéances reste dominant. Les fenêtres sont courtes et les essais varient ; ces chiffres ne mesurent ni la présentation physique ni la consommation d'un téléphone.

Le rapport complémentaire `artifacts/core-integer-final-1440x3200-gic3.json` rejoue trois séquences adaptatives de dix secondes par version : médianes de 361 → 126 µs pour l'encodage et de 75,83 → 85,07 soumissions/s. Les qualités finales sont moyenne/haute/haute avant, haute/moyenne/moyenne après. **Ce gain de cadence ne constitue donc pas une comparaison à qualité identique.** La politique d'adaptation n'a pas été changée pour cette optimisation.

Les captures avant/après de quatre zones stables (Applications, Confidentialité, centre de contrôle, clavier) sont comparées hors horloge et indicateur de geste, avec les animations réduites : écart maximal d'un niveau sur 255, aucun pixel au-delà de deux niveaux. Les détails sont conservés dans `artifacts/instance-pixels-1440x3200-gic3.json`. Les tests GPU complémentaires couvrent le verre en FHD+ à échelle fractionnaire, les applications signées et leurs miniatures en QHD+, ainsi que le déverrouillage et l'annulation du coffre. Les tests Rust du contrat couvrent couleurs/alpha, coordonnées signées, Q8, atlas, débordements et restrictions du verre.

```sh
python3 scripts/benchmark_core.py --baseline /chemin/ancien/gen-kernel --screen phone-qhd --gic 3 --samples 5 --window-seconds 2 --label qualite-haute
python3 scripts/benchmark_core.py --baseline /chemin/ancien/gen-kernel --screen phone-qhd --gic 3 --samples 3 --label adaptatif
```

`--label` conserve des rapports et journaux distincts. Les deux images vérifiées sont copiées temporairement avant mesure, puis supprimées ; les caches Cargo existants sont réutilisés.

### Passe du compositeur : réduire le travail par pixel

Comparaison du 6 novembre 2026 avec les bornes des couches et le fond fusionné, référence issue de `d56f38a`. Même écran QHD+ 1440 × 3200, GICv3, cinq fenêtres de deux secondes par version, ordre alterné, qualité haute et cible 120 Hz vérifiées. Rapport : `artifacts/core-compositor-high-1440x3200-gic3.json`.

| Médiane, qualité haute | Avant | Après |
| --- | ---: | ---: |
| Images soumises/s | 94,30 | 116,65 |
| Échéances manquées par fenêtre | 48 | 3 |
| Retard moyen avant préparation | 6,00 ms | 0,35 ms |
| Encodage CPU par image | 116 µs | 111 µs |

Le gain de cadence est d'environ **24 %**, avec la même qualité de flou. Les cinq mesures du nouveau noyau vont de 116,56 à 117,14 soumissions/s. La passe isolant les seules bornes des pages donne 91,47 → 97,68 soumissions/s (`core-coverage-initial-*`). Le gain principal de cette passe complète vient du travail de composition évité ; la variation du temps d'encodage CPU est beaucoup plus faible.

Sur trois séquences adaptatives de dix secondes : **95,81 → 119,32 soumissions/s**, et **239 → 3 échéances manquées** en médiane (`artifacts/core-compositor-adaptive-1440x3200-gic3.json`). Les qualités finales sont moyenne/haute/haute avant, haute/haute/haute après ; seule la série courte ci-dessus impose une qualité identique. Le timer et l'ordonnanceur sont identiques. La baisse concomitante du retard à l'entrée de l'IRQ montre que le retard précédemment observé n'était pas une limite fixe de la cible : alléger la composition permet aussi à l'émulation de livrer ses échéances plus régulièrement. La présentation physique reste inconnue ; ces résultats concernent cet hôte, en EGL sans fenêtre.

`scripts/compare_composition.py` compare les pixels réels des deux noyaux sur six écrans et six positions intermédiaires des swipes. L'horloge RTC est reproductible et les animations réduites uniquement pour cette comparaison d'images. Le header, l'indicateur de geste et les chiffres du temps de session sont exclus. Écart maximal observé : **2/255**, aucun canal au-delà, et au plus 1/255 sur les écrans stables. Les images PNG et les résultats sont dans `artifacts/composition-1440x3200-gic3*`. Les diagnostics explicites d'échec des shaders hôtes sont désormais refusés par les mesures et par la sonde de démarrage, même en présence de `BOOT_READY`.

Validation : 366 tests Rust, 36 tests Python, formatage et Clippy hôte/GICv2/GICv3 passent. Les scénarios GPU couvrent le verre optique, la navigation entre applications, le déverrouillage du coffre et son annulation, ainsi que le verrouillage et l'isolation des entrées. Un premier scénario applicatif a rencontré un dépassement du budget EL0 de 100 ms ; deux relances isolées du nouveau noyau et une exécution de référence ont ensuite réussi. La cause de cet incident reste non isolée et le budget de sécurité est inchangé. Le bilan et le journal de cet incident sont conservés dans `artifacts/core-compositor-validation.json` et `artifacts/core-compositor-initial-app-timeout.log`.

```sh
python3 scripts/compare_composition.py --baseline /chemin/ancien/gen-kernel --screen phone-qhd --gic 3
```

### Couverture des régions occupées et mélange spécialisé

Passe du 6 novembre 2026, référence `17637ce`. Les surfaces restent en définition native ; le nombre de textures, le flou, les animations, l'ordonnanceur et les budgets applicatifs sont inchangés. Le gain déterministe est la surface échantillonnée pour la couche d'accueil pendant le swipe, avant découpage final par les bords de l'écran :

| Disposition logique | Rectangle englobant précédent | Régions occupées | Réduction |
| --- | ---: | ---: | ---: |
| 480 × 800 | 260 942 unités² | 93 680, en 4 régions | 64,1 % |
| 480 × 1068, QHD+ | 370 554 unités² | 107 390, en 3 régions | 71,0 % |
| 480 × 852, 4K | 282 210 unités² | 87 724, en 3 régions | 68,9 % |

Ces surfaces concernent le contenu de la page d'accueil par défaut, pas le fond ni l'intégralité des pixels d'une image. Le test `sparse_home_reduces_sampling_without_overlapping_or_scaling_its_regions` contrôle la réduction, l'absence de recouvrement, l'échelle et la validité du contrat GPU. Les tests de couverture contrôlent aussi les marges de filtrage, cellules partielles, damiers, surfaces vides, coordonnées extrêmes et propagation des dépassements de capacité.

Cinq fenêtres alternées de deux secondes par version, qualité haute et cible 120 Hz vérifiées, avec le noyau final :

| Médiane | Avant | Après |
| --- | ---: | ---: |
| Soumissions/s, QHD+ | 114,51 | 116,55 |
| Échéances manquées par fenêtre, QHD+ | 7 | 3 |
| Préparation CPU, QHD+ | 93 µs | 96 µs |
| Encodage CPU, QHD+ | 119 µs | 118 µs |
| Soumissions/s, 4K | 50,87 | 52,39 |

Les résultats QHD+ du nouveau noyau vont de 116,12 à 117,11 soumissions/s. La série 4K varie fortement : 46,01–70,05 avant et 51,44–76,64 après. Une série exploratoire antérieure, avant la garde supplémentaire des coordonnées extrêmes, donnait 70,85 → 77,91 en médiane. Elle est conservée dans `artifacts/core-sparse-high-2160x3840-gic3.json` ; les mesures finales sont dans `artifacts/core-sparse-final-*-gic3.json`. La réduction de travail est établie, mais ces mesures ne démontrent pas un gain de cadence constant en 4K. La présentation physique et la consommation sur téléphone restent non mesurées.

La comparaison des pixels couvre douze scènes/positions en QHD+ et douze en 4K, avec les mêmes exclusions temporelles que précédemment : aucun canal au-delà de 2/255 en QHD+ et de 1/255 en 4K. Les rapports sont dans `artifacts/composition-sparse-*-gic3.json`. Le préfixe optionnel `--label` conserve chaque comparaison séparément. Les captures diagnostiques volumineuses disposent d'un délai QMP propre de 30 secondes et suppriment leur fichier brut même en cas d'erreur ; cela ne modifie aucune échéance de l'invité.

Validation finale : 371 tests Rust, 36 tests Python, formatage et Clippy hôte/GICv2/GICv3 passent. Deux scénarios complets d'applications signées en QHD+, le verre optique en FHD+ sur GICv2, le verrouillage avec coffre et les 35 sondes EL0 de chaque GIC passent également. Le dépassement applicatif isolé de la passe précédente n'a pas réapparu ; sa cause reste non établie et le budget de 100 ms est inchangé. Le bilan est conservé dans `artifacts/core-sparse-validation.json`. Les copies temporaires des noyaux sont supprimées ; seuls les rapports et les paires de captures à mi-swipe Applications/Widgets sont conservés pour cette comparaison.

```sh
python3 scripts/benchmark_core.py --baseline /chemin/ancien/gen-kernel --screen portrait-4k --gic 3 --samples 5 --window-seconds 2 --label sparse-final
python3 scripts/compare_composition.py --baseline /chemin/ancien/gen-kernel --screen portrait-4k --gic 3 --label sparse
```

### Composition des fenêtres natives

Passe du 6 novembre 2026, référence `09ab613`. L'ancienne composition dessinait le fond et les icônes de l'accueil avant de les recouvrir par la fenêtre native à chaque image, notamment pendant les interactions avec le clavier. Le contrat `WindowBase` supprime ce travail sur les deux moteurs sans surface supplémentaire, nouveau shader ou changement de matériau.

Comparaison QEMU/VirGL, GICv3, 1440 × 3200 : trois sessions alternées par version. L'app Notes est réellement lancée en EL0, puis seize appuis sur Maj redessinent la fenêtre et son clavier sans nouvelle invocation applicative ni écriture privée. La qualité haute et la cible 120 Hz sont vérifiées avant et après chaque séquence. Les captures sont effectuées séparément.

| Médiane des moyennes par session | Avant | Après | Réduction |
| --- | ---: | ---: | ---: |
| Préparation de la scène | 370 µs | 234 µs | 36,8 % |
| Encodage des commandes GPU | 489 µs | 321 µs | 34,4 % |
| Copie vers les buffers DMA | 28 µs | 20 µs | 28,6 % |

Ce scénario mesure le coût des images produites pendant l'interaction ; il ne mesure pas un débit continu de FPS ni la présentation physique. Le rapport `artifacts/window-base-1440x3200-gic3.json` contient les mesures brutes et les empreintes des noyaux. Le gain ne peut pas être extrapolé à toutes les vues ni à un appareil physique.

La comparaison historique de douze scènes GPU, antérieure au contrat `continuity-v1`, couvre les six apps intégrées, le clavier de Notes, le centre de contrôle, les aperçus récents, Paramètres et Confidentialité : **pixels identiques dans toutes les régions comparées**. Seuls le header temporel, l'indicateur inférieur et le curseur clignotant du champ vide sont exclus. Le test logiciel vérifie séparément que chaque fenêtre native remplace intégralement deux fonds initiaux différents, pour les quatre configurations de chrome et les deux modes de contraste, ainsi que les états de chargement et vide. Un test de commandes vérifie que le fond reste présent pendant la transition et sous les panneaux qui en dépendent.

Validation complémentaire : `make fmt test test-tools lint` passe avec 378 tests Rust et 36 tests Python. Le parcours d'une app externe immersive passe en GICv2/RAMFB, avec retour à son accueil et restauration des données chiffrées après redémarrage. Le verrouillage avec coffre passe en GICv3/VirGL QHD+, y compris l'effacement de l'écran, l'isolation des entrées et l'annulation d'une authentification en cours. Les rapports et empreintes sont regroupés dans `artifacts/window-base-validation.json`.

```sh
python3 scripts/benchmark_application_frames.py --baseline /chemin/ancien/gen-kernel --screen phone-qhd --gic 3 --samples 3
python3 scripts/compare_application_composition.py --baseline /chemin/ancien/gen-kernel --screen phone-qhd --gic 3
```

### Trois passes successives : texte, encodage direct et géométrie partagée

Comparaison du 6 novembre 2026, Rust 1.93.0, QEMU 10.2.1, Cortex-A53 émulé, GICv3, VirGL/Mesa Intel UHD Graphics TGL GT1, **1440 × 3200**, qualité haute et cible 120 Hz vérifiées. La référence est l’état de travail avant ces trois passes, incluant les améliorations précédentes des fenêtres et du carrousel ; elle ne correspond pas simplement au dernier commit Git.

1. **Texte commun CPU/GPU** : résolution directe Latin-1 depuis des tables dérivées de l’atlas à la compilation, résolution unique du glyphe au dessin, mesures de préfixes et paragraphes en parcours linéaire. Les positions fractionnaires, sauts de ligne et remplacements Unicode sont conservés.
2. **Encodage GPU** : génération transactionnelle des instances dans le flux VirGL, suppression du lot intermédiaire de 22 Kio et de sa copie. L’ordre de dessin, les contrôles des ressources, les plages en vol et la publication atomique de l’image sont conservés.
3. **Applications récentes** : positions échantillonnées une fois par parcours et partagées entre cache et dessin ; cinq indices candidats au maximum en défilement ordinaire, parcours complet pour les fermetures et transferts. Les décalages sont indexés avec vérification de l’identité. Aucune préparation des cartes lorsqu’elles sont masquées, aucune surface supplémentaire.

Le rapport initial/final (fichier local `artifacts/pipeline-total-final-1440x3200-gic3.json`) contient trois essais par version et par parcours, en alternant leur ordre. Les noyaux sont immuables, aucune compilation ou capture ne se déroule pendant le chronométrage. Les parcours sont : deux secondes de glissement du lanceur, seize appuis Maj dans le clavier de Notes, quatre impulsions alternées dans les récentes contenant six vraies apps EL0. Les animations normales sont actives pendant les mesures.

| Durée côté CPU par image, médiane des essais | Avant | Après | Réduction |
| --- | ---: | ---: | ---: |
| Navigation du lanceur | 270 µs | 264 µs | 2,2 % |
| Clavier de Notes | 664 µs | 575 µs | 13,4 % |
| Applications récentes | 452 µs | 402 µs | 11,1 % |
| Moyenne à poids égaux des trois parcours | **462 µs** | **413,7 µs** | **10,5 %** |

Cette durée additionne les quatre phases disjointes mesurées dans l’invité : préparation, encodage, transfert DMA et soumission. Le gain total est `1 − moyenne_finale / moyenne_initiale`, comparé directement à la référence ; les pourcentages des passes ne sont pas additionnés. L’encodage seul passe de 234 à 179 µs en moyenne des médianes, soit **23,5 % de moins**. La cadence reste comparable : lanceur 116,10 → 115,21, clavier 58,46 → 57,96 et récentes 67,11 → 66,90 soumissions/s. Ces parcours ne démontrent aucun gain de FPS ; la présentation physique reste inconnue. L’ordonnancement hôte et les attentes de soumission restent variables.

Le microbenchmark hôte optimisé de la sélection des cartes à **64 tâches**, sept mesures alternées de 20 000 parcours, donne 1 019 → 144 ns/parcours, soit **85,8 % de moins**. Il compare le calcul exhaustif précédent au calcul borné ; ce chiffre local n’entre pas dans le gain total QEMU. La troisième passe isolée à six apps ne démontre pas de gain global au-delà de la variabilité des essais (`pipeline-pass3-*`). Les relevés exploratoires des deux premières passes sont dans `pipeline-pass1-*` et `pipeline-pass2-*` ; leurs essais uniques ne remplacent pas la comparaison finale.

Validation : 395 tests Rust et 36 tests Python passent, avec formatage et Clippy hôte/ARM GICv2/GICv3. Le microbenchmark ignoré par défaut a été exécuté séparément. Les commandes de texte et les rectangles animés sont comparés à leurs calculs de référence. Les tests du flux GPU vérifient l’équivalence des mots et le rejet des écritures partielles, incomplètes ou trop grandes. La comparaison graphique (fichier local `artifacts/composition-three-passes-1440x3200-gic3.json`) des douze scènes a un écart maximal **nul** dans les zones comparées, hors header temporel, indicateur bas et curseur clignotant de Notes. Les parcours réels du carrousel passent en VirGL/QHD GICv3 et RAMFB/480 × 800 GICv2, ainsi que le verrouillage pendant l’inertie. Le coffre Gen-Cypher passe l’authentification, l’annulation, l’effacement et l’isolation des entrées.

Deux préparations exploratoires ont rencontré un dépassement du budget EL0 de Téléphone, avant le début de la mesure, sur deux versions intermédiaires. La cause reste non isolée ; le budget de 100 ms est inchangé. Le protocole des récentes prépare désormais les apps avec animations réduites hors chronométrage, puis rétablit les animations normales avant l’ouverture de la vue mesurée. Les tests fonctionnels avec animations normales passent. Les résultats, diagnostics et versions sont consignés dans le bilan de validation (fichier local `artifacts/three-passes/validation.json`).

Les deux images de référence sont archivées en XZ avec leurs manifestes dans `artifacts/three-passes/{initial,final}/` ; leurs copies temporaires non compressées sont supprimées. Reproduction :

```sh
source scripts/env.sh
xz -dk artifacts/three-passes/initial/gen-kernel.xz
xz -dk artifacts/three-passes/final/gen-kernel.xz
python3 scripts/benchmark_pipeline.py --baseline artifacts/three-passes/initial/gen-kernel --candidate artifacts/three-passes/final/gen-kernel --label reproduction --samples 3
cargo test --offline --release -p gen-ui --lib benchmark_visible_layout -- --ignored --nocapture
```

## Ressources vectorielles

`ImageId::VECTOR` réserve une texture RGBA privée 256 × 128. Le superviseur transfère une génération complète après le retrait des lecteurs GPU, puis publie ses placements. Le chemin de révocation efface cette texture comme les autres surfaces privées. Les glyphes système sont ajoutés aux atlas de police, conservés en RLE dans l’image noyau et décompressés au chargement. [Budgets, sémantique et validation SVG](svg.md).

### Palette et optique personnalisables

Le [contrat d’apparence](appearance.md) ajoute un modèle optique CPU/GPU commun
et des préférences de teinte, transparence et bordure, sans changer l’instance
88 octets. WALLPAPER et VECTOR sont actualisables dans leur réservation après
retrait des lecteurs, à format et dimensions identiques. Les autres assets
restent immuables. Le fond et sa couronne partagent la même pose d’échantillonnage ;
les sources privées restent filtrées et effacées selon leur propriétaire.
