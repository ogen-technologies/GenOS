# Applications natives et G-Store

Le noyau et les applications sont en Rust, sans Android/AOSP. Le serveur du magasin est un service Node séparé ; il ne fait pas partie de l'image système. L'OS fonctionne sans compte G-CLOUD et sans serveur.

## Frontières

| Couche | Responsabilité |
| --- | --- |
| `app-contract` | Identifiants, manifeste, droits déclarés, scènes et événements bornés |
| `apps` | Registre de 64 applications au total, cycle de vie, génération des instances |
| `app-sdk` | Trait `Application`, services accessibles via syscalls, aucune API administrateur |
| `uix` | Composition déclarative Gen-UIX, sans allocation, disponible via `gen_app_sdk::uix` |
| `builtin-apps` / `user/builtin` | Logique applicative testable et adaptateur EL0 des six apps intégrées |
| `package` | CBOR canonique, signature ML-DSA-65, validation ELF ARM64 |
| `crypto` | Coffre Gen-Cypher, clés opaques et séparation des domaines |
| `storage` / `runtime` | Transactions bloc, profil local, installation, règles et données chiffrées |
| `hal` | Contrats bloc, entropie, réseau ; aucune adresse QEMU dans le domaine |
| `network` / `store` | Transport HTTPS borné et catalogue non fiable jusqu'à vérification du paquet |
| `kernel` | Composition de confiance, quatre résidents EL0, identité de l'appelant |
| `ui` / `desktop` | Présentation, intents typés, préférences et plans de widgets |

La composition repose sur des structures encapsulées, des traits d'adaptateurs et des machines d'état. L'UI n'écrit pas directement dans le moniteur. Un processus ne peut ni s'attribuer un identifiant, ni importer une clé du coffre, ni accorder un droit.

La restauration du coffre reconstruit les entrées absentes sur un registre
temporaire verrouillé, via `restore_verified`, après authentification du record
et vérification de l'AppId dérivé. Cette opération refuse de remplacer une entrée,
laisse la tâche arrêtée et ses droits refusés, et ne débloque aucune exécution.
Le runtime restaure ensuite règles et consentements puis publie le registre
complet ; le déverrouillage n'arrive qu'après toutes les validations. L'installation
et la mise à jour ordinaires gardent `activate_verified` et son exigence de session
ouverte. Aucun de ces accès administrateur n'est exposé au SDK applicatif.

### Provenance et intégrations

`AppRecord::origin()` distingue `System` (Paramètres, code de confiance),
`Bundled` (les six apps livrées avec OGEN, exécutées en EL0) et `Installed`
(paquets signés). Cette provenance appartient au registre, jamais au manifeste
fourni par un éditeur. Les identités intégrées et l'espace de noms `os.*` sont
réservés. Les apps intégrées ordinaires utilisent les mêmes services privés et
permissions que les apps installées ; elles n'héritent pas du privilège système.

Les extensions signées `AppManifest::integration` regroupent actions et icônes.
Le superviseur partage leur représentation immuable par `Arc` entre ses
instantanés, sans recopier SVG et schémas dans chaque enregistrement. La feature
`app-contract/metadata` appartient au registre, aux outils et au superviseur ;
le SDK EL0 conserve les événements et les scènes sans dépendre d'un allocateur.

## Actions pour raccourcis et assistants

L’ABI **3** relie le SDK, le courtier de confiance, le consentement natif,
le superviseur EL0 et un résultat scalaire typé. Les exécutables ABI 2 restent
chargeables pour leurs vues historiques ; ils n’accèdent pas aux nouvelles
actions. `Settings` reste une application système, et les paquets installés
ne peuvent pas acquérir cette identité ni utiliser le namespace `os.`.

Extrait de manifeste (exemple complet : `user/counter/manifest-integrations.json`) :

```json
{
  "abi": 3,
  "permissions": ["share"],
  "actions": [{
    "id": 1,
    "key": "increment",
    "title": "Ajouter au compteur",
    "parameters": [{"key": "amount", "kind": "integer", "required": true}],
    "permissions": ["share"],
    "result": "integer",
    "accountRequired": false,
    "assistantAllowed": true
  }],
  "icons": {"dark": "icons/dark.svg", "light": "icons/light.svg"}
}
```

1. `Services::action_at(index)` découvre les déclarations des paquets installés
   et vérifiés. L’appelant est une instance au premier plan disposant de
   `DataShare`. Le curseur ne constitue jamais une autorité.
2. `Services::propose_action(&Request)` envoie l’identité cible, l’action et
   les arguments bornés. Le noyau dérive lui-même l’identité appelante. Le
   courtier valide types, compte, éditeur, version et permissions ; une seule
   proposition/exécution peut occuper le canal à la fois.
3. OGEN présente l’appelant, la cible, les arguments, les transferts et les
   droits demandés dans une surface système défilante. L’utilisateur peut
   annuler, autoriser une fois ou mémoriser cette relation. Les titres des
   éditeurs restent des données, jamais des commandes ou des décisions.
4. Le superviseur consomme la proposition et crée un `Execution` opaque,
   non clonable, valable cinq secondes au maximum. Une mise à jour, révocation,
   fermeture, sortie du premier plan, changement de session ou verrouillage
   invalide les preuves concernées. Un rafraîchissement d’une app sans rapport
   ne les invalide pas.
5. La cible reçoit `Application::invoke`. Elle s’exécute **sans fenêtre** et
   sans nouvelle carte récente ; l’appelant conserve le premier plan. Ses
   services restent ceux de sa propre identité, avec un plafond supplémentaire
   fixé par les permissions déclarées pour cette action. Une permission
   « pendant l’utilisation » exige l’ouverture de l’app : le courtier ne la
   transforme pas en accès d’arrière-plan. Les limites EL0 de 32 appels et
   100 ms de budget d’exécution restent applicables.
6. L’appelant reçoit `AppEvent::ActionResult(Completion)` avec le même numéro
   de requête. Le résultat est absent, un texte, un entier ou un booléen selon
   le schéma signé. Un résultat implique `DataShare` côté cible ; le transfert
   consomme aussi une éventuelle autorisation à usage unique. Les arguments
   utilisent la classe d’audit `ActionPayload`, sans journaliser leur contenu.

Aucun syscall ne permet de confirmer une action. Le noyau refuse l’injection
manuelle de `Invoke`/`ActionResult` par les intentions UI génériques, ainsi que
la publication d’une scène ou une invocation imbriquée pendant une action.
Une erreur, un dépassement ou une interruption ne sont pas réessayés :
`Indeterminate` signifie que l’appelant ne peut pas supposer l’absence d’effets.
Une panne de stockage du consentement ferme la session.

Le registre de consentements (64 relations maximum) est un objet chiffré dans
le coffre **Gen-Cypher v7**. Chaque relation lie appelant, cible, action,
empreintes des deux paquets et compte courant. Il ne contient ni arguments,
ni résultats, ni clé exportée. Les anciennes relations devenues incompatibles
sont éliminées lors des nouveaux enregistrements. La vue
**Confidentialité → application → bouton Partage du bandeau** permet de retirer
une relation, en affichant aussi le nom de l’action. Cette autorisation ne
remplace jamais les règles globales de permissions.

`accountRequired` interdit les actions concernées en mode invité. Les modes
`User` et `Assistant` sont réservés à une future composition système ; une app
ne peut pas choisir sa provenance dans le wire. `assistantAllowed` prépare le
filtre du futur adaptateur IA. Il n’y a pas encore de moteur IA, d’export cloud
ni de constructeur de raccourcis. Un tel adaptateur devra passer par le même
courtier et un consentement distinct pour tout transfert cloud. Les apps
ordinaires peuvent déjà proposer des actions via le SDK, avec contrôle natif.

Test exécutable de deux applications signées (annulation, résultats 7, 14 puis 21 enchaînés,
aucune fenêtre cible, consentement réutilisé après remontage chiffré) :

```sh
source scripts/env.sh
python3 scripts/smoke_actions.py --gic 3
# Même parcours avec le contrôleur d’interruptions GICv2 :
python3 scripts/smoke_actions.py --gic 2
```

Le superviseur reprend les propositions faites depuis `ActionResult` par sa file
bornée, avec une continuation par travail ; il ne boucle pas récursivement dans
un appel EL0. Les demandes prioritaires et changements de session gardent leur effet.

La feature `action-caller` compile l’exemple appelant dans le cache `target/user`
existant ; `action-chain-selftest` ajoute la chaîne de démonstration bornée.
Le test crée uniquement un disque temporaire. En mode invité, les données
privées du compteur restent temporaires : seul le consentement système est
retrouvé dans le coffre après remontage. L’outil hôte
`gen-app-tool permission <disque> <bundle> <ressource> <mode>` sert à configurer
les fixtures hors ligne ; il exige le secret du coffre sur stdin et ne constitue
pas une API accessible aux applications.

### Icônes SVG natives

Les chemins `icons.dark` et `icons.light` sont relatifs au dossier du manifeste,
sans traversée de répertoire ni lien symbolique vers l'extérieur. `pack` importe
les deux sources dans le manifeste signé : aucun chemin ou accès fichier n'est
nécessaire sur l'OS. `inspect` affiche les schémas d'actions et les variantes.
Le manifeste sans extensions conserve exactement son format CBOR/1 ; avec
extensions ABI 2 il utilise CBOR/2 ; les extensions ABI 3 utilisent CBOR/3
(schéma de résultat et consentement utilisateur). Le conteneur GAPP/1 signé reste identique.

Le validateur du G-Store accepte ces trois versions et conserve les schémas
d'actions dans les versions stockées. Les pages du catalogue n'embarquent pas
ces schémas : leur découverte utilise le paquet installé et vérifié localement,
sans gonfler la réponse paginée au-delà du budget natif. Le catalogue expose uniquement les empreintes des variantes SVG,
jamais leur balisage à un navigateur. Les sources restent dans le paquet signé.
Le serveur vérifie la signature puis appelle **le même parseur Rust** que l’OS
via `gen-app-tool validate-manifest`. Son processus reçoit au maximum 4 096 octets
sur stdin, sans shell ni chemin fourni par l’éditeur. Deux validations simultanées,
deux secondes et 2 048 octets de sortie sont les plafonds. Binaire absent,
incompatible, saturé ou en échec : refus, sans repli permissif. Voir la
configuration `OGEN_CONTRACT_VALIDATOR` dans le README du serveur.

Le profil `ogen-svg-1` est explicite : SVG ASCII, `viewBox="0 0 24 24"`, chemins
`<path .../>`, commandes absolues `M L H V C Q Z`, `fill="none"`, traits arrondis,
`stroke="#RRGGBB"` ou `currentColor`, épaisseur 0,5 à 4. Coordonnées dans 0–24,
trois décimales maximum ; pas de scripts, entités, CSS, transformations, images,
polices, filtres ni ressources externes. Les fonctions SVG non prises en charge
sont rejetées : exporter les formes sous forme de chemins de contours compatibles.
Les courbes sont aplaties en huit segments à l'import ; le rendu emploie les
tracés Q8 communs, sans XML, allocation ni flou individuel dans une frame.

Les deux variantes restent disponibles via `IconVariants::for_scheme` et le contexte commun `theme::COLOR_SCHEME`. Le thème
actuel du shell utilise `dark` ; le contraste renforcé impose la couleur lisible
du système. Le cercle glass reste celui d'OGEN, identique dans la bibliothèque,
les favoris et les aperçus. Une app sans SVG garde son emblème généré.

Bornes : 8 actions, 3 paramètres/action, 64 octets par texte et 96 octets **au total**
pour les arguments encodés d'une invocation (tags/longueurs compris), 1 536 octets
et 96 segments par SVG, 4 096 octets pour tout le manifeste canonique. Les grandes
données restent dans les services privés/de partage, pas dans un événement.
Le buffer d'événement reste à 104 octets et les encodages historiques sont inchangés.

## Fenêtres, suspension et fermeture

`app-contract::tasks::TaskIntent` est un contrat de confiance UI → superviseur, distinct de l’ABI des applications. `Open` porte l’identité et un numéro de requête ; `Close` et `CloseAll` arrêtent les instances sans modifier les installations, les données privées ou les règles de consentement. Une file saturée conserve les demandes de fermeture côté client pour les réessayer avant les prochaines ouvertures.

`ApplicationManager::resume` conserve la génération d’une instance suspendue, replace celle-ci au premier plan et suspend l’ancienne. L’adaptateur natif envoie alors `AppEvent::Resume` ; une nouvelle instance reçoit `Start`. Quitter la fenêtre suspend le premier plan via le service ; fermer invalide l’instance. Une ouverture après fermeture crée une nouvelle génération. Les réponses de scène portent le numéro de l’ouverture et ne peuvent restaurer une fenêtre fermée, remplacée ou verrouillée. Les erreurs d’ouverture retirent la tâche en attente et n’inventent pas une application active.

Le modèle natif reste événementiel : un ELF traite un événement sous budget, produit sa scène puis rend la main. « Suspendue » décrit ici une session applicative et ses droits, pas un processus exécuté en continu en arrière-plan. Les aperçus ne déclenchent ni code applicatif ni accès aux services. Les applications intégrées et installées utilisent cette navigation commune, avec Paramètres comme fenêtre système de confiance. Les sondes de développement restent accessibles explicitement par la console (`run`).

### Réutilisation des images vérifiées

`Runtime::load_for_execution` vérifie le paquet signé et renvoie son ELF avec un `ExecutableReceipt` opaque. Seul le superviseur conserve ce reçu avec l'image privée correspondante, dans l'un des quatre emplacements résidents existants. Les événements suivants et les reprises passent par `resident_is_current` : session du coffre, instance et génération, identité, éditeur encore approuvé, empreinte du paquet et révision de l'objet doivent tous correspondre. Cette vérification ne lit pas le paquet sur disque, n'alloue pas et ne refait pas la signature. Une écriture privée dans la même session ne périme pas inutilement l'image.

Le reçu n'accorde aucun droit : les services revérifient toujours la politique courante à chaque accès. Une fermeture, une mise à jour, un remplacement du paquet, une révocation d'éditeur ou une nouvelle session empêchent sa réutilisation. La restauration change l'identité de session même si les générations du registre se répètent. La validité de l'opération est contrôlée après la vérification cryptographique et avant l'entrée EL0. Un magasin empoisonné par une erreur d'écriture ne permet pas le chemin résident.

Fermer une app efface immédiatement son image privée et sa pile ; « Tout fermer » efface les quatre emplacements. Ces opérations conservent les données du service de stockage, y compris les brouillons temporaires sans disque. Le verrouillage efface aussi ce stockage temporaire. La réouverture charge une nouvelle image vérifiée ; la reprise d'une session suspendue peut réutiliser l'image tant qu'elle n'a pas été évincée. La trace `NATIVE_APP` indique `image=verified`, `resident` ou `builtin`, sans journaliser le contenu applicatif. `scripts/smoke_tasks.py` vérifie ces chemins avec deux paquets signés.

Les surfaces Gen-UIX sont contrôlées par le design system natif : `Glass` et `Inset` restent des verres neutres ; `Accent` ajoute un état discret, sans transformer la surface en aplat coloré. Les actions conservent leur accent sur le symbole. Aucun RGB, shader ou coefficient d’opacité n’est exposé par l’ABI. Voir les règles et les vérifications automatiques dans [UI](ui.md).

## Surface plein écran et header par vue

La fenêtre applicative et son fond couvrent tout le canevas logique, du premier au dernier pixel, y compris pendant les animations. Le header de l’OS et la barre de navigation sont composés ensuite, dans une couche système distincte. Leur présence ne réduit plus la surface de la fenêtre.

Chaque `AppScene` porte un `ViewChrome`, configuré par le SDK Gen-UIX. `system_header` choisit la visibilité du header global pour cette vue ; `titlebar` contrôle séparément la ligne native contenant l’identité de l’app et son bouton de fermeture. Les deux sont visibles par défaut pour conserver les interfaces existantes. Une vue qui dessine son propre titre peut masquer uniquement `titlebar`, tout en gardant les raccourcis système.

Le design system place Retour en haut à droite pour un droitier et en haut à
gauche pour un gaucher. Cette règle est commune aux fenêtres et aux applications
intégrées à Communication. Une app ne doit pas ajouter sa propre flèche fixe ;
l’hôte réserve sa ligne sans recouvrir les nœuds du contenu.

Une vue enfant appelle `view.back_navigation(true)` : la flèche native et le
geste de retour émettent `AppEvent::Back`. L'app remonte son propre modèle de
navigation et publie la scène correspondante. Le drapeau est réinitialisé à
chaque `View::new`, donc une vue racine ne reçoit pas de retour involontaire.
Contacts utilise ce contrat pour sortir de sa confirmation de suppression puis
de son éditeur, sans supprimer la fiche. Le geste du bas reste la sortie de l'app.
Ce drapeau historique utilise OGSC/4. Pour un retour qui suit le doigt,
`view.route(id, parent, NavigationChange::{Push,Pop,Replace,Reset,Keep})` ajoute
OGSC/5 et configure automatiquement la flèche. `Keep` conserve l’identité lors
d’une mise à jour ; `Push`/`Pop` décrivent le changement du modèle applicatif.
La scène racine a un parent nul ; une scène ne peut pas être son propre parent.

Le shell retient au maximum 12 scènes parentes déclaratives pour 4 apps, par
références partagées avec effacement au verrouillage/révocation. Le suivi du
doigt emprunte ces scènes : aucune allocation ni capture bitmap par frame.
Un glissement horizontal court et rapide depuis les 24 premiers pixels, ou
un mouvement plus ample depuis les 96 premiers pixels, déclenche un seul
`Back`. Le mouvement vertical, le retour du doigt et l’annulation rendent la
vue courante sans événement. L’animation se termine depuis la position visible.
Les changements de batterie ou de rendu ne volent pas le geste.

Si un parent n’est pas disponible (ABI historique, éviction, profondeur dépassée,
route incohérente), le retour reste fonctionnel sans inventer un aperçu.
`Replace` ne conserve pas l’ancienne route ; `Reset` efface l’historique de l’app.
Les formats OGSC/1–4 et les applications sans routes continuent de fonctionner.

```rust
use gen_app_sdk::{AppError, AppScene, uix::{Bounds, TextStyle, View, Visibility}};

fn compose(scene: &mut AppScene, immersive: bool) -> Result<(), AppError> {
    let mut view = View::new(scene, "Ma vue");
    view.system_header(if immersive { Visibility::Hidden } else { Visibility::Visible });
    view.titlebar(Visibility::Hidden);
    let _safe_area = view.safe_insets(); // Informations natives, en unités logiques.
    view.text(Bounds::new(24, 8, 432, 40), "Mon contenu", TextStyle::Title);
    view.finish()
}
```

Les nœuds sont exprimés dans le repère local du contenu : **ne pas ajouter de marge haute manuellement**. Le système applique `Insets.top` (64 avec le header, 0 sans), réserve 32 unités en bas pour la navigation et ajoute éventuellement la ligne de titre native de 64 unités. `AppLayout` calcule une seule géométrie pour le rendu, les appuis, les ancrages, l’étirement, les aperçus récents et l’évitement du clavier. Le canevas de conception reste 480 × 640 ; les éléments `.bottom()` et `.stretch()` utilisent automatiquement la hauteur libérée quand une barre disparaît ou quand l’écran est plus haut. Les contrôles conservent leur taille logique. `View::new` réinitialise ces options pour chaque nouvelle vue.

Un header visible garde la priorité sur les appuis et sur le glissement descendant ouvrant le centre de contrôle ; un simple appui sur son fond ne l’ouvre pas. Lorsque le header est masqué, cette zone redevient du contenu applicatif. Les gestes du bord inférieur restent disponibles pour sortir de l’app et accéder aux applications récentes. Les panneaux système, le verrouillage et Paramètres gardent leur propre header : une réponse applicative reçue sous le centre de contrôle ne peut pas le masquer. Un changement de disposition annule les cibles tactiles capturées dans l’ancienne vue.

OGSC/3 ajoute un octet d’options validé, sans changer les 32 nœuds, le plafond de 4 Kio ni les syscalls. Les anciens documents OGSC/1–2 restent décodables et leur encodage est conservé quand les deux barres sont visibles. Un noyau antérieur à OGSC/3 ne peut pas afficher les nouveaux modes immersifs. Ces options ne donnent aucun accès au header, au GPU ou aux politiques de sécurité.

Le paquet exemple `user/counter` fournit le mode de compilation `--features immersive`. `python3 scripts/smoke_apps.py --gic 2 --immersive` le signe et l’installe sur un disque temporaire pour vérifier le vrai parcours EL0, la zone supérieure, la sortie par le bas et la restauration après redémarrage.

## Applications intégrées

### Identité stable et disposition Gen-UIX

`View::text_id`, `surface_id` et `symbol_id` donnent une identité explicite aux
éléments passifs. Les méthodes historiques restent disponibles. Employer des
identifiants constants et distincts des actions évite de décaler les identités
quand un élément conditionnel apparaît ; `finish` rejette toujours les doublons.
Les applications intégrées utilisent ces identités, y compris le statut commun.

`gen_uix::layout::{Row, Column, Grid}` produit les mêmes `Bounds` que les
coordonnées manuelles. `Row::take(width)`, `Column::take(height)` et
`Grid::cell(index)` renvoient `None` si le placement dépasse son conteneur ou
les bornes numériques. Les espacements et dimensions sont explicites ; un
placement refusé ne consomme pas d'espace. Les ancrages du conteneur sont
conservés. Ces helpers n'allouent pas et n'ajoutent pas les marges système,
déjà appliquées par l'OS. Le clavier téléphonique utilise la grille commune
avec ses coordonnées et tailles tactiles inchangées.

`AppScene::difference` est un contrat de comparaison hôte : `Identical`,
`Content { nodes }` (masque de 32 nœuds) ou `Structure`. Il ne modifie ni OGSC,
ni l'ABI, ni les capacités des scènes. Un changement d'ordre, d'identité,
d'ancrage, de géométrie, de route ou de contrôle d'animation reste structurel.
Les applications continuent d'envoyer des scènes complètes validées.

`user/builtin` est un ELF ARM64 indépendant, chargé dans les mêmes résidents EL0 que les paquets installés. Le noyau fixe l’identité de chaque invocation ; le binaire ne choisit pas son propriétaire. `builtin-apps` dépend seulement des contrats, du composeur Gen-UIX et d’un trait de services : aucun accès au registre, aux clés ou à la HAL. Son cache de code est distinct des anciennes sondes EL0.

Téléphone fournit la numérotation ; Contacts conserve jusqu’à huit fiches locales ; Notes et Messagerie conservent chacun un texte ou brouillon de 96 octets par champ. Ce sont les limites explicites du premier frontend borné, pas celles du stockage système. La caméra et les opérations d’appel/SMS vérifient les droits mais restent indisponibles sans pilotes. Le carnet privé ne donne aucun accès aux contacts d’une autre app.

Chaque app compose sa vue dans un module dédié de `builtin-apps/src/views/`. Contacts s’ouvre sur une liste triée, avec édition et confirmation de suppression ; le tri ne change jamais l’identifiant d’une fiche. Téléphone possède un clavier de numérotation et un champ de 32 octets maximum. Notes et Messagerie utilisent un éditeur avec retour visuel à la ligne, sans caractères de contrôle dans les données. La caméra conserve le choix avant/arrière et Atlas distingue position approximative et précise. Aucun capteur n’est demandé à la simple ouverture de ces vues. Les brouillons, le choix de caméra et l’état du carnet utilisent OGBA/2 ; la lecture OGBA/1 conserve les fiches et les brouillons non enregistrés.

Les données sont reconstruites via les services privés à chaque événement et enregistrées après modification : une éviction des quatre résidents ou une fermeture ne perd pas les brouillons. Avec un coffre, chaque app intégrée reçoit paresseusement sa propre clé Gen-Cypher enveloppée. L’index v2 conserve six ensembles de droits ; la lecture de v1 conserve les trois anciens et initialise les nouveaux au refus. Les identités persistantes des paquets restent inchangées.

Sans disque, le même ABI utilise un adaptateur de session limité à douze objets de 4 Kio, réservés aux apps intégrées et effacés au verrouillage. Il ne sert jamais de repli face à un coffre verrouillé ou défectueux. Les appels refusés, instances périmées, données invalides et échecs d’écriture ne deviennent pas des succès visuels.

## Profil chiffré local

Depuis la racine, avec QEMU arrêté :

```sh
source scripts/env.sh
mkdir -p artifacts
python3 scripts/provision.py artifacts/system.img /chemin/hors-appareil/device.recovery
GEN_OS_DISK="$PWD/artifacts/system.img" make run
```

Le chemin de récupération doit désigner un fichier inexistant dans un dossier accessible. La phrase secrète est saisie sans écho et n'est passée ni en argument de processus ni en variable d'environnement. Le disque de développement est un fichier creux de 64 Mio, créé en mode 0600. Le code de récupération de l'appareil est également créé en mode 0600 ; le garder sur le même disque annulerait la séparation recherchée.

Le démarrage demande la phrase secrète à l'écran. Avec un disque attaché, la console série ne déverrouille pas le profil et ne modifie pas ses permissions. Sans `GEN_OS_DISK`, `make run` conserve le mode de démonstration temporaire et sa console administrateur non authentifiée. Un disque existant invalide provoque un refus ; il n'est jamais reformaté automatiquement.

Pour remplacer une phrase oubliée à partir du code hors ligne, arrêter QEMU puis exécuter :

```sh
python3 scripts/provision.py artifacts/system.img /chemin/hors-appareil/device.recovery --recover
```

La récupération ouvre le même coffre et réenveloppe sa racine avec la nouvelle phrase. Elle ne transmet rien au cloud. Les tentatives interactives de déverrouillage ont un délai croissant, plafonné à 64 secondes ; ce délai en RAM n'empêche pas une attaque hors ligne sur une copie du disque.

## Construire une application

`user/counter` est un ELF autonome distinct des démonstrations intégrées. Son manifeste JSON est un exemple complet. Les versions sont des entiers strictement croissants ; `abi` vaut 2. Les droits utilisent les identifiants de `Resource::parse`, par exemple `share`. Jusqu'à huit champs peuvent être déclarés avec `key`, `label`, `kind` et `ttlSeconds`.

```sh
source scripts/env.sh
cargo build --release --locked --offline --target aarch64-unknown-none-softfloat --target-dir target/user -p gen-user-counter
cargo build --locked --offline -p gen-app-tool
target/debug/gen-app-tool keygen /chemin/prive/publisher.sealed /chemin/hors-ligne/publisher.key
target/debug/gen-app-tool pack user/counter/manifest.json target/user/aarch64-unknown-none-softfloat/release/gen-user-counter /chemin/prive/publisher.sealed /chemin/hors-ligne/publisher.key artifacts/counter.ogenapp
target/debug/gen-app-tool inspect artifacts/counter.ogenapp
```

La clé de signature est enveloppée dans GCSL ; sa clé de récupération éditeur est distincte du code de récupération de l'appareil. L'outil refuse d'écraser ces fichiers. `inspect` n'affiche que des métadonnées publiques. Le sous-ordre `install <disk> <package> <empreinte-editeur>` sert au provisionnement hors ligne, phrase sur stdin ; ne jamais l'utiliser pendant que QEMU écrit dans ce disque. Le parcours utilisateur normal est **Paramètres → Applications → G-Store**.

## Installation et permissions

GAPPv1 contient un manifeste CBOR canonique, une clé publique ML-DSA-65, la signature avec contexte `ogen.package.v1`, et un ELF. L'AppId dépend de la clé éditeur et du bundle. Les paquets sont limités à 2 Mio ; l'image chargée doit tenir dans la fenêtre EL0 de 64 Kio, avec pile séparée de 16 Kio. Pages superposées, W+X, point d'entrée invalide et images dynamiques sont refusés.

Le magasin affiche un catalogue paginé. Après téléchargement, le noyau vérifie taille, empreinte du paquet, signature, manifeste et identité. L'écran de revue montre l'empreinte complète de l'éditeur et les accès demandés. **Autoriser l'éditeur et installer sont deux actions distinctes**. Tous les nouveaux accès restent refusés ; Paramètres gère ensuite chaque ressource et chaque champ partagé.

Le parcours est **Paramètres → Confidentialité → application → accès**. La liste suit le registre, y compris les applications installées après le démarrage ; chaque fiche n’expose que les ressources déclarées dans son manifeste. Une application sans accès déclaré possède un état vide explicite. Les changements ciblent son `AppId` stable et passent par le service de confiance, indépendamment de l’application au premier plan. « Protections système » contient séparément les coupures communes à toutes les applications. La fiche ouverte depuis Paramètres → Applications utilise le même parcours.

Une mise à jour garde uniquement les droits encore déclarés. Le consentement d'un champ est conservé seulement si sa déclaration complète et sa position restent identiques. Un changement de schéma de stockage est refusé tant qu'un protocole de migration n'est pas implémenté. Les retours de version sont refusés au sein du registre courant. La désinstallation supprime logiquement paquet, clé enveloppée, enregistrement et objets privés dans une transaction ; elle ne promet pas l'effacement physique d'un support flash.

Les scènes déclaratives comportent jusqu'à 32 nœuds et 4 Kio sérialisés. OGSC/2 ajoute les surfaces, styles typographiques, symboles, actions circulaires, lignes sélectionnables, touches, champs téléphoniques et éditeurs aux quatre primitives OGSC/1. OGSC/3 ajoute la configuration des barres par vue ; les formats précédents restent décodables et sont encore émis quand leurs fonctionnalités suffisent. Les valeurs sémantiques, coordonnées, identifiants et cibles tactiles sont validés à la réception ; une app ne peut fournir ni shader, ni texture, ni commande système. L’ABI des syscalls reste à 2.

`gen_app_sdk::uix::View` compose directement dans un `AppScene` emprunté ; `finish()` valide la composition et efface une scène partielle invalide. Les ancrages bas et l’étirement restent indépendants du matériel. Le SDK réserve le buffer de sérialisation seulement après le retour de l’application, pour respecter la pile EL0 de 16 Kio. Les matériaux, le contraste, le clavier et les aperçus des apps récentes sont rendus par l’OS. Le fond occupe tout l’écran ; les nœuds et leurs zones tactiles restent dans le contenu protégé calculé par l’OS, sous le header lorsqu’il est visible. Les dialogues système gardent leur priorité. Seuls les événements du champ actif parviennent à l'application ; le verrouillage efface scènes et buffers de saisie accessibles. Les services privés sont limités à 32 objets de 4 Kio par application ; aucune API n'accepte un chemin arbitraire.

Les données privées, le registre, les règles durables, les consentements des champs natifs et les préférences du bureau sont chiffrés. Les changements de sécurité sont enregistrés immédiatement. Les préférences visuelles sont regroupées après 500 ms sans changement et avant verrouillage. Le document OGDP/6 inclut les dossiers et catégories du lanceur, les favoris indépendants, le style de navigation, l’intensité du verre et la préférence gaucher/droitier. Il ajoute l’ordre des contrôles de la grille, migre OGDP/1–5 et reste borné à 4 Kio par un contrat partagé avec le superviseur ; organiser un raccourci ou changer l’apparence ne modifie aucun droit de l’app. Les règles temporaires ou à usage unique ne sont pas restaurées après redémarrage. Les valeurs publiées et le journal restent en RAM.

## Transport du magasin

Configurer explicitement la racine publique DER, le nom DNS du certificat, l'IPv4 et le port avant compilation :

```sh
GEN_OS_STORE_CA=/chemin/store-ca.der GEN_OS_STORE_HOST=store.example.org GEN_OS_STORE_IP=192.0.2.10 GEN_OS_STORE_PORT=443 GEN_OS_DISK="$PWD/artifacts/system.img" GEN_OS_NETWORK=1 make run
```

Ces valeurs sont des exemples à remplacer. Le réseau est absent par défaut. Le transport utilise IPv4/TCP, TLS 1.3, AES-128-GCM et une validation WebPKI de la chaîne ECDSA P-256, du nom, de l'usage et de la date. Un RTC valide est requis. Il n'existe ni mode sans vérification, ni redirection HTTP, ni transfert compressé/chunked. La CA embarquée est publique ; aucune clé de serveur n'entre dans le noyau. Le compte G-CLOUD n'intervient pas dans la consultation publique du magasin.

L'adaptateur QEMU utilise une adresse statique sur le réseau utilisateur. DNS, DHCP, proxy, IPv6, TLS avec toute famille de certificats et accès réseau général depuis les apps ne sont pas encore exposés. La future plateforme matérielle fournit ses propres adaptateurs réseau/bloc/entropie.

## Vérification

`make verify` couvre le noyau et les régressions UI. `python3 scripts/smoke_apps.py --gic 3` exécute un ELF externe et vérifie ses données après redémarrage. `python3 scripts/smoke_store.py --gic 2` crée un serveur HTTPS de test avec le vrai Gen-Cypher WASM, puis exerce catalogue, revue, approbation, installation et lancement dans QEMU. Cette fixture HTTPS ne remplace pas le test du serveur Gen-Node/Mongo/Redis : voir [le serveur](../server/store/README.md).

La passe du 6 novembre 2026 sur les images résidentes et les transferts bloc valide 376 tests Rust, 36 tests d'outillage Python, le formatage et Clippy hôte/GICv2/GICv3. Les parcours QEMU couvrent deux apps signées avec reprise et rechargement après fermeture, la persistance chiffrée après redémarrage et l'annulation d'une authentification par verrouillage. Les 37 sondes EL0 par variante GIC comprennent l'effacement immédiat de l'image évincée et la conservation de l'image voisine. `artifacts/core-execution-validation.json` réunit les résultats et les empreintes des noyaux mesurés ; les [mesures de latence et leurs limites](architecture.md#exécution-résidente-et-transferts-bloc) sont documentées séparément.

Les limites de production restent celles du [modèle de sécurité](security.md) : aucun port téléphone démarrable, aucune chaîne de démarrage vérifié, aucun compteur matériel anti-rejeu de disque, aucune isolation des services EL1. Les invocations EL0 restent bornées et séquentielles dans le contexte service. Celui-ci est préemptible pour laisser progresser l’interface pendant la cryptographie, les installations et les opérations bloc ; les échanges sont bornés et versionnés. Le réseau utilise des tâches coopératives à l’intérieur de ce contexte. Ce n’est pas un ordonnanceur général multi-cœur.

## Ressources vectorielles ABI 4

Le [profil SVG2 natif](svg.md) décrit les ressources compilées GAPP/2, les nœuds OGSC/6 et les contrôles d’animation du SDK. Les icônes SVG1 et les anciens paquets restent compatibles.
