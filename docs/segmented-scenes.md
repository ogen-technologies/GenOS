# Scènes applicatives segmentées

ABI2 à5 conservent `AppScene`32 nœuds et un message OGSC limité à4096 octets.
ABI6 peut publier une scène possédée composée de1 à4 segments, soit128 nœuds.
La pile EL0 reste16Kio ; aucun tableau de128 nœuds n'est placé sur cette pile.
Le SDK rejoue la même composition en réutilisant un seul segment et son scratch.

## Publication atomique et limites

`gen_app_contract::scene::segmented::Begin` annonce une génération et le nombre
exact de segments. Les appels32/33/34/35 font respectivement Begin, Segment,
Commit et Abort. Begin est un message OGSB16 octets ; Segment reçoit un OGSC de
4096 octets maximum et un tag génération/index. Le superviseur construit le
propriétaire depuis l'application, l'incarnation et l'époque. Il prépare
l'Assembler avant l'entrée utilisateur. Ces appels ne font ni allocation, ni
stockage, ni réseau. Une invocation ne publie qu'un Commit.

Les segments partagent exactement viewport, chrome, navigation, titre et scroll.
Tous sauf le dernier contiennent32 nœuds. Les identifiants sont uniques sur les
128 nœuds ; une duplication, un segment absent, un propriétaire différent, une
génération périmée ou un en-tête divergent invalide le candidat. L'ancienne
publication reste entière. Les limites SVG sont globales : atlas256×128,
32 instances et8 commandes d'animation, sans multiplication par segment.

OGSC8 ajoute Canvas et Command pour ABI6. Canvas reçoit des pointeurs capturés ;
Command est le bouton rectangulaire natif, texte centré, sans chevron de
navigation. Les messages OGSC1 à7 et les boutons circulaires existants gardent
leur validation et leur aspect. Les commandes ont une hauteur et largeur
interactives d'au moins44, aucune nouvelle primitive de pixels.

## Possession et coût

Un SceneSet possède jusqu'à4 chunks de la taille de l'ancien AppScene. L'UI
partage le même Arc entre scène active, aperçu et historique ; elle compte les
allocations distinctes et tous les chunks réellement préparés. La copie de tête
reste32 nœuds pour les contrats historiques. Aucun tampon de pixels n'est ajouté.
Les métriques de texte conservent le cache de32Kio ; les nœuds supplémentaires
utilisent le chemin portable exact, sans allocation au rendu.

Les interpréteurs supervisés préparent un `ScenePool` de3 publications, chacune
avec4 chunks, soit environ48Kio plus métadonnées/Arc. `publish` recompose dans
un slot dont l'Arc est unique ; tout lecteur interdit sa mutation. Sans slot
libre, Busy permet la coalescence jusqu'au retrait d'une publication, sans
réveil permanent. Publication, validation, Arc vers l'UI et rendu réutilisent
alors la mémoire préparée. `clear` refuse si des lecteurs subsistent ; l'hôte
retire d'abord les projections, puis efface ou détruit le pool à la sortie,
au verrouillage et à la révocation. Chaque chunk est effacé à sa destruction.

## Entrées et rendu

CPU, enregistrement GPU, cibles tactiles, focus clavier, scroll et dommages
parcourent la même séquence validée de128 nœuds. Un masque u128 distingue les
changements de contenu ; le dernier nœud garde un dommage local. Les clips,
matériaux et commandes Retour sont ceux du rendu applicatif commun.

Studio et les projets ABI6 installés négocient aussi leur viewport en mode
immersif. `AppLayout` calcule le contenu réel après le header, la barre de titre
et la marge de navigation ; dessin, géométrie publique et hit-test réutilisent
ce même rectangle. Le champ historique `ViewportRequest.window` identifie alors
la présentation `{app,generation:Task.request}`, sans créer de fenêtre desktop.
Les applications historiques conservent leur viewport et leur chrome existants.

Les huit cases de métadonnées et leur compteur de révision sont réutilisés.
Une réponse structurellement valide pour la requête courante peut admettre la
négociation avant que sa scène soit dessinable : une reprise ne reste ainsi pas
bloquée sur les anciennes métriques. Seule la scène correspondant exactement au
viewport courant est admise au dessin. Changement de chrome, reprise et
verrouillage refusent les anciennes réponses et reprises de file ; ni les
capacités de scène ni les allocations du chemin de rendu ne sont augmentées.

Un appui desktop sur une commande reste capturé pendant une mise à jour
structurelle sans rapport uniquement si la tâche, la route, le viewport, le
chrome, le scroll et le nœud complet restent identiques. Un déplacement ou un
remplacement du contrôle annule toujours l'appui. Entrée recopie le dernier
brouillon focalisé vers sa projection optimiste avant de retirer le focus : un
écho plus ancien reçu pendant la frappe ne supprime pas les dernières touches.
La projection applicative suivante reste authoritative. `immersive_viewport`
et `application_publication` couvrent ces cas, le rendu sans allocation et
l'égalité cache chaud/rendu complet après retrait du bootstrap (y compris une
génération réutilisée).

Un Canvas reçoit Down, dernière Move coalescée, puis Up ou Cancel, sur une file
fixe de8 métadonnées. Le pointeur contient identifiant, coordonnées du contenu,
temps monotone, révision du viewport et génération de scène. Toolbar au-dessus,
changement de génération/géométrie/viewport et verrouillage restent prioritaires.
Par défaut une génération différente annule la capture. Le Canvas ABI6 peut
opter pour `canvas_continuous` : les poses peuvent alors avancer la génération
de publication, mais les événements gardent celle du Down. Identité, géométrie,
viewport, chrome et requête de tâche restent identiques ; l'application revalide
sa révision de document avant le commit métier. Un verrouillage supprime immédiatement les entrées et scènes privées.

## Validation

Les tests `segmented_scene`, `gen-uix/segmented` et
`gen-ui/segmented_applications` couvrent compatibilité, budgets, propriétaire,
rejeu, publication partielle, alias de lecteurs,129e nœud, quatrième segment,
coordonnées et annulation, dommages exacts et absence d'allocations. Le test du
pool mesure24 publications jusqu'au vrai rendu UI. Le scénario EL0 `mode17`
exerce les appels32 à35 et les refus ABI5 via le registre du noyau ; sa preuve
QEMU appartient à la campagne commune, distincte des mesures hôte.

# Consentement des entrées/sorties de projet

`project_review::Review` est une projection en lecture seule : source,
destination complète253 octets, port, transport, présence effective de TLS,
opération et résumé de type/nombre d'octets. Aucun corps, en-tête, credential ou
capacité n'entre dans l'UI. Le propriétaire I/O relie le token/époque au ticket,
au projet/révision et au hash des arguments ; le document ne peut pas approuver.

Le panneau natif partage dessin et cibles, place Retour selon la main et déroule
la destination sans suffixe caché. L'autorisation attend une présentation
complète et une action explicite. Entrée sans sélection n'autorise rien. Une
réponse Busy garde la projection sans succès fictif ; génération remplacée,
source retirée et verrouillage refusent les appuis/réponses tardifs. Le rendu
CPU/GPU ne fait ni I/O ni allocation. Les tests `project_review` vérifient ces
frontières ; les captures synthétiques sont dans `artifacts/project-review-ui`.

# Projection de l'assistant natif

La vue Assistant existante reçoit une projection bornée, une saisie privée de
512 octets et8 lignes de progression. L'effet contient seulement Request ; le
service retire la saisie possédée une seule fois pour sa requête exacte. Les
réponses portent génération/époque UI, distincte de l'époque globale du service.
Busy garde le brouillon et la dernière projection, puis permet un essai explicite.

Le moteur natif remplace la recherche Accueil seulement après admission réelle
par le service. Sans moteur qualifié, la recherche et le parcours historique
restent disponibles ; cette vue n'active pas le microphone. Les autorisations
présentent les arguments canoniques complets dans la réponse ; un détail qui ne
tient pas dans512 octets ne peut pas être confirmé (`Review.complete=false`).
Les numéros run/step viennent de la projection courante ; la vue n'accorde aucune
autorité runtime. Verrouillage/révocation effacent saisie, réponse, progression
et navigation différée, puis émettent une annulation bornée. Les tests UI
`assistant` et `assistant_intent` couvrent compatibilité, refus périmés, saisie,
confirmation partielle, navigation et absence d'allocation CPU/GPU.

## File de service et instantanés

Le chemin chaud Pointer/Viewport n'utilise pas de `Box<Job>`. Une file du
Runtime, employée directement par le noyau, retient16 métadonnées publiques
(application, incarnation, requête de présentation et époque), pour moins de4Kio.
Les jobs ordinaires et ces métadonnées prennent leurs tickets dans le même
compteur monotone sous garde courte ; le service fusionne les deux files dans
cet ordre. Les restrictions conservent leur priorité et leurs effacements.

L'UI prépare8 événements (environ400 octets de plus que les3 précédents). UI et
service partagent la même primitive de coalescence : seul un point situé entre
son prédécesseur retenu et le nouveau point sur une ligne exacte est supprimé.
Un virage, un retour au point initial ou un autre job intercalé garde ses bornes
et sa chronologie. Une place terminale est réservée ; une saturation envoie
Cancel et retire la capture locale, sans convertir le relâchement en clic. Les
requêtes Viewport refusées gardent leur mécanisme de reprise exact existant.

Le service revalide incarnation, époque et requête de présentation avant de
traiter les métadonnées ; le viewport du pointeur doit encore correspondre.
Seul l'interpréteur supervisé évite le nouvel instantané Shell si registre,
révision de confidentialité, époques, état du coffre et indicateur du port sont
restés identiques. Les applications ELF et les autres jobs conservent leur
instantané normal. Les deux admissions communes empruntent les métadonnées du
manifeste au lieu de cloner son intégration à chaque déplacement. Aucun redraw,
budget FPS, format d'image ou délai de sécurité n'est réduit par ce chemin.

`pointer_dispatch` mesure la vraie primitive de file utilisée par le noyau :
32 séquences de mouvements sans allocation, FIFO commun, maxima de déplacement,
retour au point initial, annulation à saturation, incarnation/époque/requête et
refus des réutilisations d'instantané modifié. `segmented_applications` vérifie
également le trajet UI, l'opt-in continu et le refus par défaut inchangé.

Les champs éditables au-delà de la tête32 ont un petit journal d'optimisme UI,
préparé selon le nombre réel de champs supplémentaires (maximum96, environ10Kio
au pire, zéro allocation s'il n'y en a pas). Une frappe ne copie que son texte
borné96 octets ; Enter conserve cette valeur jusqu'à la prochaine projection
authoritative. Le journal ne copie ni128 nœuds ni12Kio à chaque frame. Changement
de source, projection suivante et verrouillage effacent les textes en place.
Le coût de capacité retenue est compté. Le test des champs65 et128 vérifie deux
éditions indépendantes, égalité des pixels après acquittement, refus remplacé par
la réponse réelle et absence d'allocation pendant la saisie.

Le choix explicite « Question / Modifier » fait partie de la saisie possédée,
pas de la réponse du modèle : Question par défaut depuis l'Accueil, Modifier
pour un projet Studio. Il ne peut pas changer pendant l'envoi. « Réponse reçue »
indique seulement une réponse ; seuls les reçus du superviseur décrivent une
lecture, navigation ou modification confirmée. Refus, annulation, résultat
indéterminé et échec ont leurs propres états. Un texte libre du modèle n'est
jamais un reçu d'exécution.
