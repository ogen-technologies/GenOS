# Journal et stockage privés des communications

Ces services appartiennent au superviseur. Ils n'accordent aucune autorisation
opérateur et ne sont pas accessibles par `PRIVATE_READ`. Le modem revalide son
admission, l'abonnement et son époque avant chaque effet externe. Tous les accès
au journal, au spool et aux blobs s'exécutent hors SVC, dessin, gestes et IRQ.

## Identité d'intention et ordre durable

Le nouveau chemin utilise `IntentId`, 128 bits aléatoires non nuls générés par le
service.
Une resoumission encore en file ou en transfert compare exactement numéro,
type et texte : contenu identique retourne le même identifiant, contenu modifié
renvoie `Invalid`. Après commit, le cache ne conserve pas les contenus privés :
`submit` renvoie toujours `Busy`, pour tout payload, et le client consulte
`intent_status` pour réconcilier l'action durable. Il ne doit pas transformer
ce refus en nouvelle intention automatique. Aucun contenu différent n'est donc
silencieusement présenté comme accepté, et aucune lecture ou crypto n'entre
sur le chemin SVC. `prepare_telephony_intents` prépare au plus huit tokens disponibles par
application, hors SVC ; 16 réservations par propriétaire et 64 globalement.
La génération est bornée à 32 tentatives. Les ABI mint/query/submit/cancel sont
uniquement mémoire. L'identité réelle du caller détermine le propriétaire.

`save_outgoing_intent_identified(owner, intent, request, context)` écrit dans une
même transaction le token, le contenu, la SIM stable, le modem, l'abonnement et
l'horodatage avant toute émission. Son résultat `SaveIntent.created=false`
interdit une nouvelle soumission modem. Deux tokens distincts autorisent deux
actions explicitement distinctes au contenu identique. Un même token ne rejoue
jamais l'action, y compris après remontage ou résultat terminal. Une incohérence
de contenu pour une identité déjà enregistrée est rejetée.

`Intent` précède `InFlight`. `Submitted` signifie acceptation par le modem,
jamais livraison au destinataire. Les états ne peuvent revenir vers une étape
qui réémettrait une opération. La libération d'une réservation d'exécution après
soumission est séparée du suivi durable de la livraison. Un résultat incertain
reste `Unknown`, sans rejeu automatique. Le magasin de livraison séparé conserve
les acceptations de segments et les rapports selon son propre contrat.

Un token émis mais jamais soumis reste une réservation mémoire. Après lock,
changement de scope ou redémarrage il est expiré : query renvoie `StaleInstance`,
pas un faux état prêt. `None` désigne seulement une réservation émise encore
connue. Le brouillon peut être conservé, mais son renouvellement exige une action
explicite de l'utilisateur. `cancel_telephony_intent` libère uniquement une
réservation vierge ; elle refuse queue, transfert et journal. Les anciens ABI
18/20 conservent leur déduplication par contenu pour compatibilité ; les nouveaux
clients utilisent exclusivement les intentions.

Sur OGSTv1, le cache de compatibilité contient jusqu'à 2 048 identités durables
(moins de 208 Kio). Sur OGSTv2, il retient **128 résultats positifs, 128 résultats
négatifs et huit recherches en attente**, indépendamment de la taille de
l'historique. Une consultation froide en SVC renvoie `Busy` et enregistre
uniquement une clé bornée ; le worker résout une recherche par passage hors SVC.
Un résultat négatif est lié au scope, au propriétaire et à l'époque. Il ne crée
jamais de réservation. Un autre propriétaire ne peut consulter l'intention.

Le chemin ancien ajoute au plus 128 requêtes actives (moins de 48 Kio), conservées
dans une collection séparée sur v2. Les huit entrées de file et huit gardes de
transfert restent bornées. Les commits mettent les caches à jour. À cache valide
et scope identique, la préparation ne relit ni ne déchiffre l'index. Une absence
de cache renvoie `Busy`. Verrouillage, changement de scope, révocation générale
et rollback temporel effacent cache et file de recherches. Les résultats durables
ne sont jamais réémis pour reconstruire un cache.

## Réception et notifications

`save_received_sms` doit réussir avant l'acquittement/effacement du reçu modem.
La déduplication lie l'identité SIM stable et le TPDU entier ; époque et séquence
modem ne remplacent pas cette identité. Les clés SHA3 sont tronquées à 128 bits
par enregistrement, avec filtre de pages qui n'est jamais considéré comme preuve
d'égalité. La comparaison authentifiée des clés reste nécessaire. Deux TPDU
strictement identiques sur la même SIM sont traités comme une redélivrance.
Cela n'authentifie pas l'expéditeur et ne promet pas l'exactement-une-fois opérateur.
Les fragments et leur UDH restent durables avant ACK ; leur réassemblage est une
projection distincte qui doit refuser les ensembles ambigus.

La notification est une obligation persistée avec l'entrée, pas un effet
volatile oublié au crash. `pending_communication_notification` relit cette
obligation. Le centre enregistre durablement sa propre entrée, dédupliquée par
`JournalId`, avant `ack_communication_notification`. Une coupure entre les deux
commits repropose le même identifiant. Aucun aperçu ne contient corps ou numéro.
L'ouverture revalide le scope et les droits de lecture. Une erreur de notification
ne transforme jamais l'historique en commande d'émission.

Les appels entrants obtiennent un nouvel identifiant durable monotone avec
`save_incoming_call` ; une époque volatile du modem n'est pas une clé de disque.
Le propriétaire radio conserve l'association et le fait d'une réponse jusqu'au
commit terminal. Un échec d'insertion ambigu ne doit pas être retrié aveuglément.

## Réception scellée après premier déverrouillage

`prepare_sealed_reception` crée ou vérifie une paire ML-KEM768. La clé privée est
scellée GCSL sous le coffre ; elle n'est restaurée que transitoirement lors de
l'import. Après verrouillage normal, le writer conserve la clé publique, les
identités des huit emplacements et une capacité MAC dédiée, sans clé de lecture.
Le MAC KMAC256 est dérivé du root scellé avec HKDF et un domaine distinct, puis
placé dans un coffre de clés isolé limité à cet usage. Aucun algorithme crypto
n'est réimplémenté : ces opérations utilisent Gen-Cypher.

Chaque capsule borne le clair à 2 Kio et l'enveloppe à 8 Kio. Elle utilise
ML-KEM768, HKDF-SHA3-512 et XGEN3, puis un MAC couvrant l'enveloppe entière, le scope
et l'objet. La SIM/modem et la version sont liés par le contenu authentifié. Le
MAC est vérifié avant l'import : une clé publique connue ne permet donc pas de
forger une réception acceptée. Il atteste le writer logiciel, pas l'opérateur
ni l'expéditeur, et ne protège pas contre un superviseur EL1 compromis.

`save_sealed_received_sms` réussit uniquement après commit durable. Le bridge
vérifie encore sa politique système, sa SIM et son époque avant de sceller et
avant l'ACK ; la possession d'une clé publique n'est jamais une admission.
Avant le premier unlock suivant un démarrage, après révocation ou à saturation
huit capsules, le message reste dans le modem. `import_sealed_receipt` traite une
capsule à la fois : commit du journal dédupliqué, puis retrait de la capsule.
Une coupure entre ces deux étapes est idempotente. Une capsule invalide n'est
jamais supprimée silencieusement.

Logout, changement de scope, rollback temporel, révocation de réception,
shutdown et panne de stockage effacent aussi le writer. Seul le lock normal
le conserve. Toute erreur de commit incertain invalide l'ensemble des caches et
clés privées du Runtime et impose le remontage du store empoisonné.

## Scopes, pages et migration

Le propriétaire réservé 251 utilise les scopes `LocalPersistent` et `Account` ;
`Temporary` refuse la persistance. `JournalId` (40 octets) et curseur (48 octets)
comprennent le scope ; décoder ces octets ne donne aucune autorité. Les pages
retournent huit entrées au plus. Toute mutation invalide les anciens curseurs.
Les lectures historiques projettent `Intent`, `InFlight`, `Ringing`, `Active` en
`Unknown` : un disque ne prouve pas un état radio actuel.

Le lecteur historique OGCJv2 décrit 256 pages de huit entrées, soit **2 048
entrées et 257 objets racine par scope au maximum sur OGSTv1**. Il authentifie
les versions AEAD, plages d'identifiants, notices et filtres de déduplication.
Les formats OGCEv1/v2 et OGCJv1 restent lus ; leur évolution logique historique
conserve identités et contenu, sans changement du volume ni du coffre.

Le chemin natif **OGSTv2 / OGCJv3** utilise cinq collections : contenu, intentions,
clés de redélivrance, obligations de notification et requêtes actives anciennes.
Chaque enregistrement possède une identité monotone indépendante des pages,
ainsi qu'une révision AEAD. Les scans retournent huit métadonnées au maximum ;
les projections ne chargent jamais tout le journal. Le manifeste porte une
révision logique distincte de la génération OGST. Les suppressions rendent les
anciens curseurs périmés et imposent une reconstruction paginée aux index dérivés.
L'historique v2 n'a plus le plafond de 2 048 entrées ; il reste limité par la
capacité réelle, la profondeur de l'arbre et le quota partagé.

`migrate_communication_collections_step` est une opération explicite après une
migration physique vers v2. Elle copie au plus quatre enregistrements par
quantum, vérifie ensuite contenu et index associés, puis publie le manifeste
et retire les anciennes racines dans une même transaction. Le marqueur `OGJM1`
est chiffré et lie la version exacte du journal source. Une coupure permet de
reprendre la copie ou la vérification ; avant la publication, les lectures
continuent sur la source. Une mutation de la source bloque la publication.
L'abandon explicite retire uniquement le staging et conserve cette source plus
récente. Une file ou un transfert téléphonique actif interdit la migration.
Il faut de la place pour les deux représentations pendant cette opération ;
`Capacity` ne déclenche ni suppression ni compaction cachée.

`archive_communication_page` conserve les données lisibles. La purge explicite
`purge_communication_record` retire uniquement un contenu terminal dont la
notification a été acquittée et qui n'est plus référencé par le suivi de
livraison. Les états inconnus restent conservés. Les faits d'intention et de
redélivrance sont conservés après la purge : un ancien token ne redevient jamais
une commande et un reçu ancien n'est pas réinséré. Les MMS et SMS multipart sont
encore refusés par la purge, car leurs propriétaires doivent d'abord publier un
protocole de retrait de références complet. Aucun effacement n'est déduit d'un
manque de place ; la récupération des anciennes versions appartient au GC.
Cette purge ne promet pas l'effacement physique immédiat des cellules du support.

Le format v1 reste le défaut des volumes physiques existants. Aucun de ces
appels ne convertit automatiquement un volume ou un coffre utilisateur. Les
limites de rollback physique du stockage et du coffre restent celles du système
existant ; les tombstones ne fournissent pas un compteur anti-rollback matériel.

## Conversations et navigation exacte

La liste Messages utilise un index dérivé chiffré, propriétaire réservé **247**.
La clé de conversation lie la SIM stable et le numéro, en retirant uniquement
les espaces, parenthèses et tirets. Aucun indicatif n’est deviné. Une ancienne
entrée sans provenance SIM reste indépendante. Le dernier enregistrement
identifie chaque conversation ; les corps restent dans le journal authentifié.

Sur OGSTv1, le lecteur de compatibilité conserve son index plafonné à 2 048
métadonnées, soit moins de 96 Kio, et ses 22 objets dérivés. Il ne convertit pas
implicitement les données lors de l’ouverture d’une vue.

Sur OGSTv2, une collection privée remplace cette structure fixe. Elle contient
les clés de conversation, leur ordre par dernière identité et les versions des
pages sources. L’état de reconstruction en RAM mesure **248 octets** sur ABI 64 bits, avec un
plafond de **512 octets**,
indépendamment du nombre de conversations ; les buffers temporaires restent
bornés à une page journal de huit notices, un membre chiffré de 32 Kio et un
membre clair de 16 Kio maximum. Aucun tableau de toutes les pages n’est alloué.
Une collision du préfixe de clé conserve et compare la clé complète ; le bucket
admet huit collisions puis refuse par capacité plutôt que fusionner des SIM ou
correspondants différents.

Chaque quantum lit un lot d’au plus huit métadonnées du répertoire source et
traite une page source, avec les accès dérivés bornés correspondants. Les versions de page sont comparées explicitement : elles suivent
la génération OGST, tandis que la révision logique du manifeste suit le journal.
Ces horloges ne sont pas comparées numériquement. Seules les pages modifiées
sont redécodées ; faute de delta complet, les métadonnées sont encore parcourues
par lots pour détecter aussi les suppressions. Une suppression ou un changement
de clé entraîne une reconstruction paginée. L’en-tête authentifié est publié en
dernier ; une interruption laisse un état « construction » qui impose une
reconstruction, jamais une liste partiellement correcte.

Le superviseur conserve une seule requête de lecture avec son époque d’accès et
l’identité `CommunicationWork`. `Busy` signifie continuation bornée, pas nouvel
envoi radio. `CancelPending` cible la génération exacte lors d’une navigation ;
son traitement et le verrouillage détruisent l’état privé sans I/O. Les commandes
mutantes ne sont jamais rejouées pour avancer l’index. Une liste chaude ne réécrit
pas l’index. La saturation du stockage peut rendre sa reconstruction indisponible,
mais les lectures d’enregistrements individuels restent indépendantes du cache.

Une page UI contient au plus huit entrées de texte de 512 octets ; son budget
reste inférieur à 6 Kio. La pagination des conversations vérifie scope, révision,
SIM et correspondant à chaque lecture et parcourt au plus seize pages brutes par
requête. Une page vide peut donc encore proposer « Plus anciens » lorsqu’un
journal dispersé contient des éléments plus anciens. Les notifications portent
une identité de journal précise, distincte d’un identifiant d’appel actif ; leur
ouverture ne dépend pas d’une liste actuellement visible et revalide les droits
et l’abonnement. Aucun numéro ou corps n’est projeté sur l’écran verrouillé.

Un SMS multipart complet est reconstruit hors UI par le service, puis découpé
sur des frontières UTF-8 en morceaux de 512 octets au plus. Ils portent la même
identité logique et des indices de continuation, distincts des fragments modem
incomplets. Les morceaux traversent les pages sans agrandir le buffer UI. Le
texte conserve ses retours à la ligne et sa hauteur est mesurée par la même
primitive que le dessin. Le temps civil n’est affiché que lorsqu’il est connu ;
un temps monotone n’est jamais transformé en date civile. Le verrouillage et le
changement de scope effacent les projections, l’index et le cache d’assemblage.

Les brouillons Appels et Messages utilisent le format additif v4, avec le token
`IntentId` durable avant la première soumission. Les formats précédents restent
lisibles sans intention. Un échec de sauvegarde empêche l’émission, y compris
lors de sa reprise. `Unknown` conserve le brouillon sans nouvel envoi ; un token
expiré demande explicitement de préparer une nouvelle demande. Modifier ou
abandonner explicitement la demande libère seulement une réservation vierge.

## Présentation des opérations Connexions

Les formulaires Wi-Fi, Bluetooth, USB et SIM consomment les contrats purs
`app-contract::connectivity`. `Accepted` garde la vue ouverte ; seule la fin de
l’opération corrélée par requête, époque et identité backend la termine.
Progression et erreurs apparaissent dans le formulaire. Le transfert des
identifiants secrets utilise `SecretInput`, effacé à la destruction ; les champs
secrets locaux sont vidés dès ce transfert. La sélection et la position de liste
sont conservées, avec la primitive de transition commune réversible. Dessin,
animation et gestes n’effectuent aucune I/O et n’allouent pas ; les boutons
utilisent la même pose géométrique pour l’affichage et les appuis. Les captures
synthétiques de contrôle sont dans `artifacts/connectivity-ui/`.

### Parcours eSIM

Une eUICC observée existe indépendamment d’une SIM prête : la vue peut donc
présenter une carte vide et l’installation du premier profil, uniquement si
la plateforme publie cette capacité. L’installation, la gestion de profils et
la reprise requièrent une route réseau sélectionnée explicitement ; son identité,
sa génération et sa révision restent validées par le propriétaire de service.

La demande Start garde l’attente après `Accepted`. Seule la projection de la
même opération admise peut ouvrir l’offre, dont le consentement porte la révision
exacte. Une confirmation supplémentaire est masquée et effacée après transfert.
`AwaitConsent` ne signifie jamais installation réussie. `Unknown` explique
l’incertitude et propose seulement une réconciliation si elle est effectivement
prise en charge, sans rejouer l’installation. L’annulation peut remplacer une
requête en cours uniquement pour la même opération admise et annulable ; ses
anciens résultats sont ensuite ignorés. Les choix de gestion sont confirmés et
revalidés après changement de route, de carte, de permission ou de génération.

## Blobs MMS/RSP

`Runtime::private_blob_store` implémente le contrat réel
`gen_telephony::private_io::Store`, propriétaire réservé 248. Chaque blob reste
borné à **300 Kio** et chaque checkpoint à **2 Kio** ; un paquet RSP supérieur
est refusé avant transport. Aucun buffer complet n'est créé dans l'UI.

Sur v1, quatre blobs et seize checkpoints vivants partagent les emplacements
historiques. Sur v2, seules quatre écritures de blobs peuvent être en staging ;
les manifestes scellés, segments et checkpoints sont des membres de collection,
sans plafond total de quatre ou seize. La capacité du volume et les réservations
durables restent des limites réelles. `reserve_operations` réserve atomiquement
un lot de 1 à 16 identités et leurs emplacements/quota. Le compteur ne recule pas
lors de `retire_checkpoint` ; un identifiant retiré ne peut être réanimé.

Les écritures progressent par 4 Kio maximum dans des segments XGF3 indépendamment
authentifiés de 8 Kio. Un append publie atomiquement les deux segments touchés au
maximum et son manifeste chiffré. Un rejeu égal est idempotent ; écriture creuse
ou conflictuelle est refusée. `seal` relit au plus 38 segments avec points
d'annulation, vérifie longueur et SHA-256, puis archive le manifeste et libère
le slot actif dans la même transaction. `read` refuse le staging, authentifie
chaque plage et efface toute sortie en cas d'échec.

Le backend v2 réserve durablement la croissance vive future du blob et de chaque
opération. Les autres écrivains, y compris les chemins ordinaires, respectent
ces claims. La consommation et la publication de données sont atomiques. Les
copies intermédiaires des chemins COW consomment aussi de l'espace append-only :
une réservation vive n'est pas une promesse d'espace contigu dans la banque
courante, et le worker peut devoir faire avancer le GC borné. Aucune compaction
n'est cachée dans un appel du store. Le volume partage **64 claims actifs** ;
ce plafond est distinct du nombre de blobs scellés ou de checkpoints retenus.

`checkpoint_page` et `archived_blob_page` parcourent huit métadonnées au maximum,
avec curseur lié au scope et à la révision. L'inventaire historique signale quand
il est incomplet. Les propriétaires examinent aussi les références MMS `OGMM`
et WAP `WPF1` avant tout nettoyage ; le store ne supprime aucun blob scellé
orphelin supposé. Une suppression répétée d'un identifiant déjà émis et absent
est idempotente ; un identifiant jamais réservé reste invalide.

La migration logique des blobs est explicite. Après vérification de l'index et
de tous les segments anciens, les segments sont copiés en conservant leurs
révisions AEAD et relus avant publication ; les manifestes/checkpoints sont
réencodés avec leurs identités inchangées. La nouvelle collection et le retrait
des objets historiques sont publiés atomiquement. Une coupure laisse le jeu
ancien ou nouveau complet. Elle demande assez de place pour son plan borné ;
une insuffisance ne provoque aucun formatage ni perte de source.

## Stockage OGSTv2 et coûts bornés

Le moteur existant conserve ses deux banques et deux en-têtes de 64 Kio. Le
format v2 ajoute 64 réservations durables et des racines de collections au
répertoire de 512 objets. Une racine possède un arbre COW ordonné : pages de
8 Kio, 96 liens au maximum, profondeur maximale quatre, valeurs chiffrées de
32 Kio au maximum. Le nombre de membres n'est pas le nombre de racines. Chaque
nœud vérifie ordre, plages, versions, empreintes et totaux ; chaque valeur privée
reste protégée par l'AEAD du coffre liant scope, objet, clé et révision.

Le répertoire retenu occupe **57 344 octets** sur ABI 64 bits. Répertoire monté,
snapshot et buffers de GC représentent **248 176 octets**, mesurés par le test
`retained_directory_and_cooperative_reclaim_scratch_are_bounded` (plafond de
320 Kio pour ce propriétaire, hors crypto et buffers du client). Sur cette ABI,
la façade `Transaction` mesure **96 octets** et `ObjectStore` avec le descripteur
de périphérique de 40 octets mesure **120 octets** ; les seuils de pile existants
restent strictement inférieurs à 128 et 256 octets. Le début d'une transaction
alloue un descripteur de snapshot de **56 octets** en plus de ses tables déjà
possédées ; la transaction en est l'unique propriétaire jusqu'au commit ou à
l'abandon. Le démarrage du GC alloue son job de **592 octets**, en plus de ses
buffers préalloués. Le store possède ce job jusqu'à la fin ou l'échec ; les pas
ne font que transférer temporairement son pointeur. Ces allocations se font hors
cadence UI. Leur destruction libère la mémoire sans effectuer d'I/O ; les octets
sur disque ne deviennent visibles que par les barrières de commit existantes.
Ce déplacement corrige une régression de taille de pile, sans revendiquer de
gain de calcul. Un pas de GC traite 1 à 128 secteurs au plus, sans allocation
après son démarrage. Les racines
courantes restent lisibles jusqu'à la publication finale. Les écritures de
journal bornent leur préparation à 40 membres ; les quanta de migration en
utilisent au plus 21 et ne conservent que quatre records sources.

`copy_v1_to_v2` copie vers une destination explicitement vierge, par tranches de
8 Kio, vérifie les empreintes puis relit tous les octets avant le premier en-tête
publié. Les identités et révisions AEAD sont conservées. La source n'est jamais
modifiée. Une destination interrompue n'est pas reformatée automatiquement.
Ce chemin reste une opération de maintenance explicitement demandée, sans appel
sur un volume personnel dans les tests.

## Validation

Les tests couvrent : contenus identiques avec intentions distinctes, rejeu d'un
token, annulation et expiration, séparation des scopes, journal de notification,
réception après lock puis import après remontage, rejet d'une capsule forgée
avec la seule clé publique, altération/identité/AAD, staging de blob, plages
traversant les segments, checkpoints monotones et récupération. Les migrations
et commits sont soumis à des coupures ciblées. Les tests de stockage OGST
couvrent séparément le commit et la récupération coopérative. Aucun coffre
personnel ni périphérique physique n'est utilisé.

## Association durable des MMS

Les enregistrements MMS utilisent OGCE/4 ; les lecteurs OGCE/1–3 restent pris
en charge et les autres communications continuent d'écrire OGCE/3. L'enveloppe
OGMM2, de 143 octets, relie une opération de checkpoint, sa révision, l'empreinte
initiale et les blobs facultatifs de contenu et de notification au journal
existant. Le lecteur OGMM1 de 98 octets reste compatible. Aucun nouvel
AppId, objet racine par pièce ou stockage parallèle n'est créé.

Une notification validée est `PendingDownload` et ne déclenche aucun réseau.
Le propriétaire relit le checkpoint authentifié pour publier `Received`,
`Submitted`, `Failed` ou `Unknown`. Un contenu reçu reste reçu même si l'issue
de l'ACK devient inconnue. Un envoi soumis conserve son blob de contenu initial
dans le journal ; le checkpoint peut alors référencer séparément la réponse
du MMSC. Une reprise n'effectue ni GET implicite ni rejeu de POST.

Le collecteur doit marquer les références de tous les checkpoints **et** les
références des lignes MMS avec `mms_store::references`. Une enveloppe inconnue
ou invalide bloque la collecte, elle ne prouve jamais qu'un blob est orphelin.
Les quotas du propriétaire de blobs restent applicables ; l'association ne
promet pas une conservation illimitée de pièces jointes.

Les lectures de détail et de plages exigent un coffre actif, `MessagesRead`,
une portée et une révision valides. Les sorties sont effacées avant admission
et après erreur ; aucune URL, identité de blob ou clé de stockage n'est
transmise à l'UI. Les métadonnées du validateur sont bornées à huit pièces et
moins de 4 Kio ; chaque lecture copie au plus 4 Kio. Le propriétaire réseau ne
relit le journal que lors d'une nouvelle révision de protocole, sauf au point
d'ACK où la preuve durable est systématiquement revérifiée.

### Présentation des pièces MMS

L’ouverture d’une notification MMS relit le journal dans le scope courant et
vérifie la ligne opérateur avant d’afficher son détail exact. Les conversations
regroupent SMS et MMS du même correspondant et de la même SIM stable. La page
historique garde sa capacité de huit textes de 512 octets ; le détail joint est
un propriétaire distinct de 1 936 octets, sans URL ni identifiant de blob exporté.

Les pièces affichent nom, MIME et taille. L’aperçu texte lit des plages
révisionnées et authentifiées, avec limites UTF-8 conservées, contrôles dangereux
neutralisés et paragraphes préservés. Les noms/sujets dépassant 64 octets sont
tronqués à une frontière UTF-8. Les formats image, SMIL, HTML et autres contenus
sans décodeur admis restent « Aperçu non pris en charge » : ils ne déclenchent ni
navigateur, ni exécution, ni ressource distante. Les textes et métadonnées sont
effacés au remplacement, à la sortie et au verrouillage, et leurs Debug sont
expurgés. Le téléchargement n’est jamais implicite ; `can_retrieve` reste faux
sans propriétaire de transfert et profil/réseau opérateur effectivement admis.

### Réception SMS/WDP des notifications MMS

Les SMS binaires avec DCS 8 bits et destination WDP 2948 passent par un
propriétaire séparé des SMS texte. Il conserve au plus quatre groupes de huit
fragments, dans des checkpoints privés WPF1 du propriétaire existant. Chaque
checkpoint fait au plus 1600 octets ; l'assemblage temporaire est borné à
1120 octets. Le propriétaire de réception retenu est limité à 1536 octets
par assertion de compilation, hors buffers temporaires de stockage. Les parcours de checkpoints sont paginés par huit, compatibles
avec les magasins v1 et v2, et ne tournent pas au repos.

SIM stable, expéditeur, ports, référence de concaténation et intervalle SCTS
de cinq minutes définissent un groupe. Des parties contradictoires, un total
incohérent ou une réutilisation ambiguë restent conservés et ne sont pas
assemblés. SCTS ne constitue jamais une preuve d'UTC de confiance. Chaque
fragment est authentifié et committé avant suppression côté modem ; le dernier
exige aussi la validation WSP/MM1 et la publication atomique de PendingDownload.
Une reprise peut terminer cette publication sans GET. Un doublon exact de
notification ne produit pas une seconde ligne.

Le verrouillage révoque le jeton de réception binaire et efface son contenu
volatile. Sans écrivain scellé WAP approprié, le message reste dans le modem ;
le support des SMS texte scellés ne lui confère pas implicitement ce droit.
La notification scellée et son JournalId existent sans APN ni route PDP.
Une opération réseau n'est rattachée qu'après admission explicite et correspondance
SIM/transaction/URL avec un checkpoint réel ; aucun téléchargement automatique
n'est déclenché par la réception. Le GC doit aussi interpréter
`wap_push_store::reference`, et refuser les versions inconnues. Les groupes
incomplets ou ambigus et les blobs conservés restent soumis aux quotas :
aucune éviction silencieuse ni expiration sur une horloge non qualifiée.
