# Orchestrateur local OGEN

`gen-assistant` est un service Rust `no_std`, sans I/O, moteur chargé, appel
réseau, microphone ni fournisseur simulé. Le modèle sélectionné est
Qwen3.5-2B GGUF Q4_K_M, Apache-2.0 ; les 1,27 Go de fichier constituent une
estimation de planification, jamais une admission mémoire ou une preuve de
performance. Le backend doit vérifier l’artefact et qualifier un véritable
contrôle JSON dans les budgets du périphérique avant d’annoncer sa disponibilité.
La variante explicite `Qwen35SmallQ4Km` référence Qwen3.5-0.8B-Q4_K_M,
527 502 816 octets, SHA-256
`f5b14da98939b60bbe1019a964eba656407e1e0b64f1fe3003ff6d650e93bfec`, révision
`26bab2c9369648924251c0ebb3dae012f5147707` du dépôt
`lmstudio-community/Qwen3.5-0.8B-GGUF`. Ce choix n’est pas une substitution
silencieuse : le profil doit le sélectionner et le qualifier séparément.

## Propriétaires et limites

Un `Orchestrator` retient un seul modèle et emprunte un seul port d’inférence.
Router, OS, Studio et Reviewer sont des rôles logiques partageant ce même moteur,
sans charger plusieurs modèles ou dupliquer leurs poids. Ils avancent par un
DAG validé atomiquement : 16 tâches, profondeur de dépendance et d’imbrication
de 4, 6 générations et 32 outils au total. Une génération peut proposer huit
outils ; chaque patch contient au plus huit commandes typées.

L’état fixe réservé mesure 65 616 octets sur l’ABI hôte testée : tableaux de
tâches/résultats, contexte, dépendances, file d’événements et scratch de sortie
compris. Son plafond testé reste de 96 Kio. Une sortie de modèle fait au plus
16 Kio, avec profondeur JSON de 8, 128 conteneurs et 512 séparateurs. Le décodeur
emprunte les arguments puis les convertit strictement en outils ; il ne crée pas
un arbre `serde_json::Value` arbitraire. Les allocations de décodage et patches
restent bornées par ces limites et s’effectuent hors rendu. Elles sont distinctes
des poids, du KV et des piles du moteur, que le BSP doit admettre séparément.

La file contient 64 événements. Une saturation suspend la progression avant le
travail suivant ; elle ne perd aucune revue ou autorisation. Après consommation
des événements, `has_local_work`/`next_deadline_ms` réarment seulement les
transitions effectivement détenues. Revue utilisateur, nouveau contexte et I/O
en attente n’introduisent aucun polling graphique. Un état terminal n’a aucune
échéance au repos.

## Flux d’intégration

1. Le service crée un `Context` lié à `Scope` : session, époque, révision de
   contexte et projet/digest/révision sélectionné. Il autorise explicitement ses
   sources avant `push`. Les 16 faits et 8 Kio maximum ne déclenchent aucune
   collecte privée. `Domain` limite les outils et le contexte ; chaque rôle
   reçoit une vue filtrée et les seuls résultats de ses dépendances.
2. Une action utilisateur explicite appelle `begin`. `advance` reçoit le scope
   courant et l’`Environment` réel de `gen-system`. Époque, verrouillage,
   révision, durée et horloge sont vérifiés avant toute progression.
3. `Inference::submit/poll` reçoivent les `WorkLease` à usage unique du
   `Controller`/`Runner` existant. Le backend doit réellement préempter une tâche
   isolée ou suspendre son accélérateur. Un callback Rust coopératif ne satisfait
   pas ce contrat. Les quanta, le CPU cumulatif, la suspension et la dette ne sont
   pas remplacés par une déclaration de modèle ou remis à zéro entre demandes.
   Le backend ne peut exécuter du CPU en dehors de ses leases ; un accélérateur
   conserve sa propre admission matérielle.
4. Une sortie complète est arrêtée avant décodage. Le schéma refuse les champs
   inconnus ou dupliqués, Markdown, instructions de shell, outils inconnus et
   fausses confirmations. Les intentions sont des données de présentation ; seul
   un vrai reçu du `ToolBroker` devient une réussite. Les erreurs de parseur ou
   de service et les résultats incertains sont terminaux, sans retry automatique.
5. Lecture et navigation admises sont autonomes. Toute mutation attend un
   `ReviewId` opaque et `confirm(id, scope, décision)` depuis l’UI de confiance.
   Le `Permit` consommé par le broker n’est ni constructible par JSON, ni clonable,
   ni réutilisable. Il ne remplace aucune permission ou confirmation du Runtime :
   identité source, premier plan, autorisation cible, compte et révocation restent
   sous le contrôle du courtier existant.
6. Un patch Studio produit un reçu avec le nouveau digest, exactement la révision
   suivante et un contexte plus récent. L’orchestrateur détruit le reste de son
   ancien plan et attend `refresh_context` avec ce scope exact, explicitement
   réautorisé. Aucun ancien patch ou résultat ne peut être réétiqueté comme neuf.

Le service doit vider les événements bornés entre ses quanta, publier leurs
projections sans I/O dans l’UI et réveiller son propriétaire aux échéances ou
événements effectifs des ports. Les numéros de run/step sont opaques, monotones
et non fournis par le modèle. Chaque reçu est associé au stamp exact.

## Sorties structurées

Le backend fournit toujours `Generation.policy` séparément des données de
contexte ; `Generation::tools` donne le catalogue filtré par rôle et domaine.
Le modèle ne peut modifier ni ces instructions, ni son domaine, ni les stamps.
Exemples de sorties acceptées :

```json
{"schema":1,"kind":"tools","calls":[{"tool":"os.navigate","intention":"Open settings","args":{"screen":"settings"}}]}
```

```json
{"schema":1,"kind":"delegate","tasks":[{"id":1,"role":"studio","goal":"Inspect selected project","after":[]}]}
```

```json
{"schema":1,"kind":"done","message":"Inspection complete"}
```

Le catalogue OS expose inspection de métadonnées, navigation, contrôles typés et
actions déclarées. L’application cible d’une action est une identité hexadécimale
de 32 octets, jamais un chemin ou une identité source. Studio expose inspection,
validation, navigation, patches et requêtes Authoring typées. Les patches JSON
actuels couvrent nom/version, insertion/déplacement/suppression de composants,
libellés, propriétés scalaires, liaison d’action et pages. Les structures plus
riches sont aussi typées : `provider`, `connection`, `request`, `memory`,
`controller` et `binding`. Les transports déclarés sont HTTP(S), WebSocket,
MQTT 3.1.1/5, TCP et Modbus TCP. L’authentification utilise uniquement un numéro
de slot logique ; aucun mot de passe, jeton ou certificat brut n’est accepté.
Les mémoires admettent des valeurs JSON bornées et les décimaux utilisent des
millionnièmes entiers explicites. Les bindings sont constants, sources déclarées
ou expressions arithmétiques compilées par Studio, jamais du Rust/JS libre.

Un contrôleur JSON comprend au plus 16 étapes plates : set, request, call,
navigate, notify, delay, if et parallel. Les branches désignent des contrôleurs
déclarés (`when_true`/`when_false`, `first`/`second`), ce qui conserve la profondeur
JSON de 8 ; le graphe et les cycles sont ensuite validés atomiquement par Studio.
Les références absentes, schémas invalides ou permissions non admises ne sont pas
des reçus de réussite. Les limites de fichier, de patch et de génération se
cumulent ; les projets plus grands demandent plusieurs patches revus, chacun
suivi d’une relecture explicite de la nouvelle révision.

## Annulation, confidentialité et qualification

`cancel` retire immédiatement prompts, résultats, contexte, sortie et propositions
de revue. L’arrêt du port peut rester `Pending` ; aucun nouveau run n’est alors
admis, et aucune readiness n’est restaurée. L’achèvement exige une vraie
quiescence. Un arrêt non acquitté après dix secondes devient une faute
d’isolation à contenir par le superviseur. Les backends restent possédés par le
service : il doit annuler puis retirer le travail avant de les détruire ou de
détruire l’orchestrateur. Leur propre destructeur doit aussi retirer les tâches
et les accès matériels ; le destructeur d’un plan ne peut pas arrêter un
périphérique qu’il ne possède pas.

Les textes possédés et le scratch sont effacés, y compris à l’échec. `Debug`
n’affiche ni prompt ni argument d’outil. Cela ne promet pas l’effacement physique
de toute copie temporaire dans le parseur, la pile ou les caches. Les données de
contexte, y compris les reçus, restent des données non fiables : une injection
de prompt ne peut fabriquer une autorisation. Cette frontière ne constitue pas
une garantie que le modèle comprend correctement toutes les demandes.

Une génération garde la limite murale de 60 secondes du `Controller` actuel ; un
run garde 300 secondes. À 100 ms CPU/seconde admis, 60 secondes murales ne donnent
que 6 secondes CPU. Les mesures du backend doivent donc prouver une sortie
d’outil valide, dans son vrai contexte et ses vrais budgets. Ni le chargement du
GGUF, ni les mocks de cette crate, ni une phrase produite hors isolation ne
qualifient une disponibilité OGEN. Ces durées ne modifient aucun paramètre
cryptographique, authentification ou délai de sécurité du système.

Validation ciblée : `cargo test -p gen-assistant --locked --offline`, Clippy strict
de tous ses targets et compilation `no_std` ARM64. Les mocks sont uniquement des
instruments de contrat ; la qualification native/QEMU appartient au backend.

## Intégration native et revue

Le raccord UI/Service/Runtime et ses limites sont décrits dans
[assistant-orchestration.md](../../docs/assistant-orchestration.md).
review::describe calcule un détail canonique complet de 512 octets ; un
dépassement interdit la confirmation. prompt::encode et schema::encode sont
partagés avec la qualification native ; aucune fixture ne remplace le catalogue
générique. Le schéma de rôle fait 32 Kio au plus. Son scratch, les poids et les
KV du fournisseur sont comptabilisés séparément de l'orchestrateur.
