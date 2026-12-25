# Studio natif

`gen-studio-app` est le propriétaire d’interaction de l’éditeur OGEN. Il ne
compile pas du code natif, n’ouvre pas de fichier et ne réalise aucun accès
réseau. `Workspace` reste l’unique frontière de modification du document ; le
service système reçoit des effets typés pour enregistrer, construire, vérifier
et installer le paquet exact.

## Expérience et propriétaires

- Le navigateur conserve au plus 32 résumés de projets. Créer demande un nom ;
  supprimer présente une confirmation avec l’identité et la révision exactes.
- L’éditeur adapte ses onglets aux petites fenêtres ; à partir de 960 unités,
  arbre, canevas et propriétés sont présents ensemble. Les matériaux, textes,
  icônes, commandes et contrôles restent ceux de Gen-UIX et du compositeur OGEN.
  Le retour appartient à l’hôte et respecte la main préférée.
- Le canevas sélectionne et déplace les éléments en Édition. Un déplacement
  ne modifie le document qu’au relâchement ; annulation, autre page, autre
  intention, redimensionnement ou retrait du propriétaire interrompent la prise.
  L’appui long ouvre les outils ; le centre du menu permet de déplacer son
  ancrage normalisé. Les niveaux Ajouter, Conteneurs, Modifier, Projet, Version
  et Aperçu utilisent les mêmes géométries pour dessin et appuis.
- Texte, bouton, conteneur, saisie et interrupteur utilisent la même factory
  que l’assistant. Saisie et interrupteur possèdent une mémoire typée créée
  dans la même transaction. Dupliquer, supprimer, réordonner et appliquer les
  propriétés suivent les commandes révisionnées, avec annuler/rétablir.
- Données expose sources, connexions HTTP/WebSocket/MQTT/TCP/Modbus,
  requêtes, mémoires, valeurs structurées simples et liaisons d’éléments.
  Logique expose contrôleurs, valeurs, requêtes, appels, navigation,
  notifications, délais, conditions et branches parallèles. Les formulaires
  sont paginés et typés ; aucun JSON manuel n’est demandé.

L’UI de données expose des *emplacements logiques* d’identifiants. La commande
`ConfigureCredential` nomme la connexion appliquée, le slot et Basic/Bearer.
Le prompt protégé du système possède tous les octets secrets, la confirmation,
l’effacement et le stockage ; aucun secret n’entre dans `Project`, une scène
ou un effet Studio. L’action est disponible seulement avec TLS sans repli en
clair, Basic sur HTTP/WS/MQTT et Bearer sur HTTP/WS. Un certificat client non
pris en charge ne déclenche pas un faux parcours de configuration.

## Aperçu et installation

L’aperçu possède une `gen_project_runtime::Session`, le même moteur que les
paquets installés. `prepare_projection` prépare les valeurs et la géométrie
hors dessin ; les compositions empruntent ensuite les projections retenues.
Les segments supplémentaires sont conservés, pas tronqués à 32 nœuds.

L’aperçu est hors ligne par défaut, clairement indiqué dans son titre. La voie
« Lecture / test » émet une demande au superviseur ; l’UI affiche « en attente »
avant admission. `set_preview_online` reflète le résultat réel. Les écritures
et notifications restent interdites par le moteur d’aperçu. Quitter, modifier
la source ou retirer le propriétaire arrête les opérations et les autorisations.

Un `Ticket` contient projet, révision, époque, opération et génération. La
simple admission en file ne produit aucun succès. Le service fournit les faits
du paquet vérifié par `set_review_info` avant `complete(Reviewed)` : application,
bundle, version, empreinte de l’éditeur, empreinte du paquet et permissions.
L’installation n’apparaît qu’après les pages de faits ; pour un nouvel éditeur,
le geste s’intitule « Autoriser cet éditeur et installer ». Seul le reçu exact
du service peut afficher l’état installé. « Nouvelle version » reste une
modification explicite du document, jamais un incrément caché lors du build.

Les refus de saisie et de configuration dans `handle` gardent l’application
ouverte et montrent un état de formulaire ; `intent`/`apply_commands` restent
stricts pour les appels programmatiques. Les erreurs de publication, de
stockage et d’exécution conservent leurs propres résultats.

## Capacités et rendu

Les limites du document restent celles de `gen-studio` : 1 MiB encodé, 4 MiB
possédés, 1024 nœuds, 32 pages, historique de 50 états et 8 MiB maximum.
`Editor` et ses formulaires vivent dans le propriétaire Background du Studio,
pas dans le quota EL0 64 KiB d’une application. Les copies d’un contrôleur ou
d’une mémoire sont des brouillons privés, alloués à leur ouverture et libérés
à leur fermeture. Leurs données ne sont jamais recréées au dessin.

La scène historique garde 32 nœuds/4096 octets. Les publications ABI6 utilisent
au plus quatre segments, soit 128 nœuds. Le canevas d’édition et l’arbre
utilisent des fenêtres bornées (4/24 poses, 4/8 lignes selon la publication) ;
l’arbre permet de parcourir tous les éléments source. Les listes/tableaux du
moteur paginent les lignes et colonnes, et les graphiques présentent de vraies
valeurs et barres. Les références d’image doivent désigner un vecteur du paquet
signé ; cet éditeur ne simule pas un import de bitmap ou de fichier.

Le moteur prépare un document vertical avec `ScrollWindow`. Les contrôles
restant après le premier écran sont accessibles par défilement et seuls les
nœuds intersectant le viewport sont projetés. La hauteur documentaire reste
bornée à 65535 unités ; au-delà, des pages ou des widgets de données virtualisés
sont requis. Une capacité dépassée est refusée explicitement. Les sous-arbres
invisibles ne sont ni dessinés ni activables ; un ancêtre désactivé couvre ses
descendants. Les anciens événements inconnus/désactivés ne ferment pas l’app.

Les plans possèdent un vecteur de géométrie et 8 octets d’étendues intrinsèques
par nœud source, calculés à l’entrée ou après une édition structurelle.
`reconfigure` accepte seulement les propriétaires immuables validés
`Workspace`/`Program` et réutilise ces allocations pendant les redimensionnements.
Le moteur réutilise également son vecteur de 128 nœuds et ses métadonnées de
pagination. Les constantes, mémoires et formules empruntent leurs valeurs ;
l’évaluateur partagé conserve sa pile fixe de 32 entrées.

Le service utilise un scratch retenu pour le premier segment et le `ScenePool`
commun de trois propriétaires ; un lecteur encore vivant produit `Busy`, sans
écraser ses pixels. Les caches, scènes et valeurs sont retirés ou effacés au
verrouillage. Aucun nouveau framebuffer, filtre ou shader propre à Studio.

## Validation

Les tests couvrent les deux mains, les mouvements réduits, 320×320 à
1600×1000, les transactions/annulations, les réceptions tardives, les parcours
de review, les formulaires, les branches et les refus. Des compteurs
d’allocation mesurent composition, suivi de déplacement, reflow et scroll,
y compris les formules sur textes/tableaux. Ces mesures hôte ne sont pas des
FPS GPU ou une qualification matérielle.

`examples/native_preview.rs` passe par le véritable `gen-ui::Renderer` CPU et
le handshake de viewport de l’hôte. Les vues mobile, données, menu radial,
fenêtre PC et fenêtre maximisée ont été inspectées sous `artifacts/studio-native/`.
Les métadonnées de cet exemple sont des fixtures locales ; aucun compte,
service, disque utilisateur ou périphérique physique n’est utilisé.

```sh
source scripts/env.sh
cargo test --offline --locked -p gen-studio-app -p gen-project-runtime -p gen-studio
cargo clippy --offline --locked -p gen-studio-app -p gen-project-runtime -p gen-studio --all-targets -- -D warnings
```
