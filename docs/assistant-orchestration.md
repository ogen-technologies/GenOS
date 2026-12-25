# Orchestration locale de l'assistant

gen-assistant est un service Rust no_std, indépendant du rendu et des transports.
Son unique propriétaire Background partage un seul moteur entre Router, OS,
Studio et Reviewer. Aucun fournisseur n'est installé par défaut : une préférence
activée, un GGUF présent ou un JSON syntaxiquement valide ne prouvent pas qu'un
moteur sait exécuter le parcours demandé sous son quota.

## Flux réellement raccordé

Le bouton Home conserve Recherche tant que l'adaptateur natif n'est pas qualifié
et admis. L'UI Assistant existante transmet une entrée privée de 512 octets
séparément de son effet copiable. Service accuse la requête exacte, avance le
contrôleur et publie une projection bornée. Les époques UI et sécurité restent
distinctes. Les réponses périmées ne rouvrent pas une vue ou une confirmation.

Le graphe retient 16 tâches au plus, profondeur 4, six générations et 32 outils.
Une sortie fait au plus 16 Kio ; un lot contient huit commandes. Les rôles
partagent les poids. Les sources sont choisies par l'hôte : métadonnées publiques
OS pour Home ; document ouvert, révision et digest persistés pour Studio. Aucun
message, notification, mot de passe, capture, clé, microphone ou catalogue
applicatif privé n'est collecté implicitement.

L'inférence asynchrone submit/poll/cancel reçoit les WorkLease de gen-system.
Le fournisseur doit préempter réellement et retirer ses pages et son état privés
avant d'accuser la quiescence. La suspension conserve la dette CPU. L'annulation
garde ses échéances réelles après verrouillage et fermeture de la vue ; un défaut
d'isolation ne rétablit pas la disponibilité. Aucun polling graphique n'est ajouté.

Le courtier retient une opération typée. Son submit ne fait pas d'I/O : le
propriétaire exécute ensuite le service hors cadence graphique. Sont reliés la
navigation OS, l'économie d'énergie persistante et son admission, les actions
déclarées des applications, lecture/validation/navigation Studio, patches
révisionnés et chemins locaux Validate/Build/Review de Studio. Une compilation
ne vaut ni installation ni autorisation de publier. Submit et Reconcile du Store
restent explicitement non configurés. Les commandes radio sont indisponibles sur
ce chemin : leur raccord doit préserver le pré-effacement et les reçus de leur
coordinateur. Elles ne modifient pas directement une politique derrière l'UI.

## Autorité et reçus

Le modèle ne crée ni Permit, ni identité, ni consentement, ni référence de projet.
La revue est construite depuis les arguments typés réels, indépendamment du
texte d'intention du modèle. Elle fait 512 octets au plus ; si elle ne peut montrer
toute la commande, confirmer est refusé. Il faut une étape plus petite et une
nouvelle décision utilisateur.

Le Runtime consomme le Permit et retient une ToolAuthority non clonable liée à
l'instance builtin Assistant réservée, au coffre/compte, à la préférence
persistante, à la politique et à la révision de l'index des projets. L'Assistant
possède une vraie instance Background ; aucun foreground fictif ou grant Always
n'est créé. La dérogation de partage reste interne au courtier après revue exacte :
sujets déclarés/enregistrés, verrouillage, horloge, kill global et provenance sont
contrôlés. Droits et retours de la cible suivent la voie normale. Le SDK et les
SVC n'exposent pas ce chemin.

Avant mutation, une intention est enregistrée dans un journal chiffré et scopé,
compatible avec les volumes existants. Les 32 lignes contiennent seulement IDs
d'étape, temps, type et résultat : aucun prompt, payload, patch ou secret. Un
échec d'écriture consomme l'essai mais ne vaut pas intention durable. L'exécution
d'une action exige cette intention effectivement enregistrée. Un ticket
propriétaire accuse ensuite Committed, Denied, Failed ou Indeterminate. Prepared
après interruption reste incertain : il n'est jamais rejoué ni évincé pour
admettre une autre mutation. Une table pleine d'incertitudes refuse le travail.

Une réponse done du modèle reste une proposition. Les mutations vérifiées
proviennent seulement des reçus du superviseur. La navigation OS accuse une
demande routée à la vue courante, pas une frame matériellement présentée.
Les sessions temporaires ne déclarent pas ce courtier durable disponible.

## Encodage et qualification

prompt::encode est l'encodeur de production utilisé aussi par les mesures hôte.
Politique, catalogue du rôle, contexte choisi et reçus sont présents ; rien n'est
amputé pour tenir artificiellement une fenêtre de tokens. Les délimiteurs de rôle
dans les données sont échappés. Un dépassement efface le scratch et renvoie
Capacity. Le template non pensant fait partie des octets mesurés.

schema::encode fournit le JSON Schema du rôle/domaine dans 32 Kio. Le modèle
choisit toujours agent, outil et arguments. Les schémas couvrent les édits UI et
les connexions/requêtes/mémoires/contrôleurs industriels. Les credentials restent
des slots logiques. Le convertisseur JSON Schema vers GBNF est celui du moteur
upstream ; le parseur Rust et le Runtime restent autoritaires pour les bornes,
types, droits et références. Les définitions statiques sont régénérées par
crates/assistant/src/schema/generate.py.

encode_prefix ne contient que politique/rôle/catalogue publics. Il ne crée aucun
cache KV. Une rétention future doit admettre sa mémoire, couvrir octets exacts,
schéma, modèle, ISA et capacité dans sa clé, et prouver l'effacement des KV privés
au changement de scope/verrouillage. Coûts froid et chaud sont mesurés séparément.

Les premiers prompts complets Qwen 0.8B/2B ont été rejetés : CPU hors budget ou
mauvais outil, voire succès narré sans reçu. Les échecs restent dans
artifacts/inference-host-*.json. Ils ne qualifient pas un provider et ne prouvent
aucune disponibilité sur matériel. Aucun quota n'a été relevé pour les faire
passer. Autre modèle ou préfixe public réclament une admission distincte avec
vrais prompts, parseur et parcours.

## Vérifications

Les suites gen-assistant, gen-policy, Runtime actions/scopes/journal et UI
couvrent DAG cyclique/saturé, faux consentement, JSON malformé, révisions obsolètes,
quota, annulation, verrouillage, reçus incertains et remount chiffré. Le test
crates/assistant/tests/schema_contract.py emploie JSON Schema réel sur les schémas
publics produits par public_schema. Les exemples sont des fixtures publiques ;
aucun test métier ne lit un coffre personnel ou ne charge un moteur.

## But et voix

L'entrée transporte un but explicite Question ou Modifier. Une question peut
recevoir une réponse sans outil. Pour Modifier, Done est refusé avant un reçu
Committed d'un outil de mutation ; un reçu Read/Navigated ou un succès raconté
ne suffit pas. Un enfant de lecture ne peut pas annuler cette obligation du
parent. La phase est aussi encodée dans le schéma contraint de la génération.
Chaque patch garde sa propre revue. La limite actuelle de détail est 512 octets
pour toute l'étape, pas 512 octets par commande : une étape trop volumineuse doit
être fractionnée, avec de nouvelles confirmations ; sa revue n'est pas tronquée.

gen-system::assistant::voice définit les ports Audio, Recognition et Synthesis.
Ils sont distincts des préférences utilisateur. Le Gate réserve moins de 8 Kio
pour huit chunks PCM signés de 320 échantillons : 20 ms par chunk, mono 16 kHz.
La limite d'énoncé est 480 000 échantillons, soit 30 s. Il n'y a pas de nouveau
tampon plein de 30 s ; le propriétaire DMA conserve et facture ses propres
tampons, et les requirements du pipeline incluent son moteur et ses buffers.
Les décodeurs ASR/TTS ne peuvent exécuter du CPU qu'avec un WorkLease admis.

Le ticket, l'époque, la génération des capacités, l'horloge, le verrouillage,
le consentement microphone et le budget sont revérifiés avant chaque chunk et
transcript. Une révocation efface le staging immédiatement. La réutilisation
attend l'annulation complète des propriétaires audio et moteur, avec échéance
bornée ; aucun réveil continu au repos n'est ajouté. La transcription reste du
texte : elle n'est ni une confirmation ni un Permit. Le mot d'éveil a pour unique
état Disabled. Le Gate ne fournit aucune implémentation factice de pilote,
ASR ou TTS. La vraie fixture Whisper hôte, publique et sans micro, reste séparée
d'une admission audio native : aucun pilote audio n'est déclaré prêt actuellement.
