# Propriétaire cellulaire commun

`gen-telephony` est `no_std`, sans code `unsafe`. Les codecs et propriétaires
de protocole n'allouent pas ; la fonctionnalité optionnelle `network` utilise
les allocations bornées du propriétaire HTTP/TLS, en contexte Background. Le BSP possède
le transport modem et sélectionne la SIM physique ou le port eSIM. L'UI reçoit
uniquement `gen_app_contract::telephony::Snapshot` ; elle ne reçoit ni transport,
ni PIN, ni identité opérateur, ni contenu de message.

## Exécution et sécurité

`Telephony` détient quatre abonnements, quatre appels, seize messages et seize
opérations simultanées au maximum. Les identités ne sont pas réutilisées dans
une instance. Chaque opération contient l'identité d'abonnement, sa génération
modem et une échéance monotone. Une réponse tardive d'une génération précédente
est rejetée. Les compteurs PIN/PUK viennent de la carte ; un `OK` ne déverrouille
jamais optimistement la SIM. Après le premier déverrouillage, une présentation
publique minimale permet de recevoir/répondre à un appel sous écran verrouillé.
Les numéros et les textes restent hors de cette projection.

Le superviseur appelle `poll` avec un quota (plafonné à seize événements), puis
`TextOutbox::progress`. Aucun service ne doit être appelé depuis le dessin ou
les gestes. Un retour arrière de l'horloge révoque les admissions. Utiliser
`revoke_backend`, et pas seulement la modification d'une projection, lorsqu'une
politique demande l'arrêt du modem. `Backend::revoke` doit effectivement arrêter
ou invalider les travaux du transport ; il ne constitue pas une preuve physique
que la radio est déjà éteinte.

Une révocation complète (y compris le repli de `revoke_voice`) avance la
génération et invalide les observations SIM, tentatives PIN/PUK, inscription
réseau et radio. `radio_enabled = false` signifie ici que l'activité n'est
plus confirmée ; `reconciliation_required` reste vrai et ne prouve pas un
arrêt physique. Les identités de service, les issues inconnues des appels/SMS
et les faits d'appels entrants restent conservés pour le journal. Le verrou
`modem_reinit_required` est indépendant de la politique : ni un déverrouillage,
ni `set_allowed(true)`, ni une découverte sur l'ancien backend ne le lèvent.
Le superviseur suspend alors requêtes et réception privée. La reprise est une
opération explicite `begin_recovery` / `poll_recovery` avec ticket, nouvelle
génération et échéance. Le transport BSP doit réaliser `begin_reinitialize` /
`poll_reinitialize` après son arrêt effectif, puis fournir une découverte SIM,
les identités durables et le mode d'accusé direct réellement reconfigurés.
Un backend sans cette capacité répond `Unsupported` et reste indisponible.
Une reprise réussie ne réinvente ni SIM prête, ni inscription : de nouvelles
requêtes doivent les observer après admission. Un verrouillage, une révocation,
un délai expiré ou une réponse tardive annule la reprise. Les issues inconnues
et les identités du journal sont conservées. Une révocation de voix réellement
isolée conserve les observations radio et les services SMS.

`Unavailable` est le repli des plateformes sans modem intégré. Il ne crée pas de
SIM, ne simule pas l'enregistrement et ne réussit aucun appel ni envoi.

## Transport AT

`modem::AtBackend<T>` prend un canal non bloquant déjà initialisé par le BSP :
écho désactivé, erreurs numériques, abonnement sélectionné, commandes 27.007
prises en charge. Chaque tour effectue au plus une écriture et lit 64 octets.
Le tampon de sortie est de 512 octets, le décodeur de ligne de 512 octets et la
file publique contient seize événements. Les écritures partielles reprennent
au bon octet. Le canal série reste exclusif jusqu'au résultat terminal, y compris
lors d'une interrogation interne des appels. Une corruption, un débordement ou
une perte du transport bloque l'adaptateur et demande son arrêt par le BSP.

Les séquences exécutées sont `CFUN`, `CPIN`, `CPINR` (optionnel), `CEREG`, `ATD`, `ATA`, `CHLD`,
`CLCC`, puis `CMGF=0`/`CMGS`/invite/TPDU pour les SMS. L'acceptation d'un SMS
exige sa référence `+CMGS`. L'état actif d'un appel exige une observation modem. Après un PIN/PUK,
`CPIN?` observe l'état réel et `CPINR` relève les tentatives restantes ; les
modems sans `CPINR` laissent ces compteurs inconnus. Un `OK` sans observation
SIM ne confirme jamais le déverrouillage. Le superviseur consomme puis accuse
les résultats bornés de `operation_outcome`, y compris ses requêtes internes.
Le maintien/reprise générique est refusé si plusieurs appels rendent `CHLD=2`
ambigu. Les procédures d'urgence exigent un backend et une politique dédiés :
l'adaptateur générique refuse de les convertir en appel ordinaire.

La réception stockée utilise `CMTI`/`CDSI`, `CMGF=0`, `CPMS` et `CMGR`.
Les rapports SMS-STATUS-REPORT sont publiés séparément par
`poll_delivery_report`, avec le même jeton d'accusé durable. Le mode `CDS`
direct est désactivé tant que le BSP n'a pas déclaré le réglage CSMS/CNMI
réel : avec accusé réseau, `CNMA=1` n'est émis qu'après persistance ; sans
accusé, le reçu local est libéré après persistance. Une trame malformée,
une révocation ou un manque de capacité ne produit aucun accusé optimiste. Quatre reçus
privés peuvent attendre le journal ; un reçu n'est publié qu'après le TPDU
complet, ses longueurs valides et le résultat terminal `OK`. Le jeton associe
abonnement, génération et séquence non réutilisée. `acknowledge_received` n'est
appelé qu'après stockage durable ; il programme alors `CPMS`/`CMGD`. Aucun
message n'est supprimé lors de la simple lecture. Un échec, une saturation ou
une perte de transport conserve la copie modem et expose la nécessité de
réénumérer son stockage. La transaction interne expire après trente secondes
via `Backend::set_time`/`next_deadline` (microsecondes).

La découverte est indépendante de la génération de l'UI : le pilote retourne
au plus quatre `SubscriptionDescriptor` réellement observés, puis
`Telephony::discover_backend` attribue les identités et appelle
`bind_subscription`. `AtBackend::unbound` ne fait aucune I/O avant ce lien.
Le superviseur doit ensuite interroger l'état SIM après le premier
déverrouillage ; la présence physique ne constitue pas un état `Ready`.
`subscription_identity` fournit séparément les empreintes durables de SIM et
de modem issues du BSP/UICC : elles sont absentes par défaut, effacées à la
révocation et exclues des projections publiques. La réception privée est
suspendue avant le premier déverrouillage et pendant le verrouillage. Un
échange déjà commencé est consommé sans conserver son texte ; sa copie modem
sera relue après déverrouillage, sans suppression prématurée.

## SMS et mémoire privée

Les codecs implémentent les alphabets GSM 7 bits et leur extension, UCS-2,
l'empaquetage septet avec UDH, les adresses numériques, SMS-SUBMIT,
SMS-DELIVER et les rapports d'état. Les en-têtes de concaténation 8/16 bits sont
reconnus. L'encodage multipart utilise une référence 16 bits et au plus huit
segments. Il ne coupe ni caractère UTF-8 ni paire d'échappement GSM. Les DCS,
adresses alphanumériques et tables de langue non pris en charge sont refusés.
Les horodatages, longueurs, semi-octets et entrées tronquées sont contrôlés.

`TextOutbox` contient quatre messages de huit segments maximum, moins de 7 Kio.
`submit` encode et réserve une identité sans I/O ; `progress` commence au plus
un segment et attend son acceptation avant le suivant. Le même `MessageId`
publie `parts_total` et `parts_submitted`. Une échéance couvre toute la mise en
file et l'envoi. Une issue inconnue arrête les segments suivants ; aucun retry
aveugle n'existe. `clear` efface les segments privés et conserve l'incertitude
des opérations déjà parties. Les références de concaténation s'épuisent au
lieu de reboucler silencieusement. Le Runtime réserve `reserve_sms_reference`
dans le coffre avant `submit_reserved`; la réservation consommée ne revient
jamais après échec ou redémarrage dans la même portée. Lors d'un changement
de coffre, `reserve_sms_reference_at_least` avance le curseur durable jusqu'au
minimum encore détenu par l'outbox, sans remettre celui-ci à zéro. Les compteurs
restent cloisonnés par coffre : après redémarrage, l'unicité globale entre
plusieurs coffres utilisant la même SIM nécessiterait un compteur système
persistant distinct. La corrélation DLR reste protégée et ne déduit pas une
livraison d'une référence ambiguë. `prepare_sms_delivery` réserve la capacité
avant le premier I/O, puis chaque `SegmentAccepted` est journalisé avant son
accusé local. Un message `Submitted` peut alors libérer son slot d'exécution,
sans attendre une livraison qui peut ne jamais être rapportée.

Le suivi durable (`runtime::delivery_store`) conserve 64 messages de huit
segments et 16 rapports bruts non corrélés au maximum. Les résultats corrélés
et l'empreinte du rapport sont absorbés dans le segment, sans immobiliser la
file des rapports partiels. La portée SIM durable, le destinataire, la référence
modem et une fenêtre UTC qualifiée sont nécessaires à la corrélation ; une
référence réutilisée de façon ambiguë ou une UTC absente reste incertaine.
L'uptime n'est jamais substitué à l'UTC. `Platform::qualified_utc` expose
séparément une observation avec provenance attestée, génération, instant
monotone, expiration (60 secondes maximum) et incertitude (30 secondes
maximum). `DeviceStatus.utc_seconds` n'est pas une preuve. Le suivi rejette
les observations expirées, retirées, tardives et les retours arrière. Sans
qualification, l'outbox n'active pas TP-SRR : le message reste soumis sans
promesse de rapport de livraison. Le BSP QEMU et le port tablette ne fournissent
pas encore cette qualification. Une perte pendant un envoi conserve les
rapports incertains ; aucune livraison n'est confirmée sur une horloge retirée. Les références déjà observées et le
curseur concat sont durables. Les suivis expirent après sept jours d'UTC
qualifiée, sans transformer une absence de rapport en succès ; sans UTC,
le plus ancien suivi entièrement soumis et sans publication pendante peut
être archivé pour libérer une place : son journal reste `Submitted`, et ses
références modem sont marquées durablement ambiguës. Les envois actifs,
inconnus ou non publiés ne sont pas expulsés. Ce renouvellement ne crée ni
fausse date ni livraison fictive. Les écritures utilisent dix pages
chiffrées de 8 Kio maximum et un index de moins de 9 Kio ; seules les pages
modifiées sont réécrites. Le cache privé de suivi est borné à 64 Kio, avec
capacités préallouées, clé de compte et révision propre. Une interrogation
chaude ne fait ni allocation, ni copie du suivi, ni lecture de stockage ; les
écritures d'autres services ne l'invalident pas. Verrouillage, changement de
portée, révocation et faute le purgent. Une mise à jour de statut reste à publier jusqu'à
ce que le journal confirme sa propre transaction, y compris après crash.

Le réassembleur contient quatre messages partiels, huit segments par message,
moins de 20 Kio. `ingest_scoped` ajoute l'identité SIM durable à la clé
abonnement/expéditeur/référence. Le Runtime conserve chaque fragment avant
l'accusé modem, puis `read_assembled_sms` reconstruit les groupes complets
après redémarrage. Il vérifie la SIM, l'expéditeur, le total, l'alphabet, la
classe et les horodatages SMSC (fenêtre de cinq minutes) ; toute ambiguïté
reste visible sous forme de fragments. Un seul groupe privé de moins de
6 Kio est retenu, indexé par compte/révision/membres et effacé au verrouillage.
Les 4 096 octets assemblés sont projetés par morceaux UTF-8 de 512 octets,
sans gonfler toutes les entrées de l'historique.
Un doublon identique ne prolonge pas l'expiration ; un doublon différent est
refusé. L'expiration, le retrait de SIM et le retour arrière d'horloge effacent
les fragments. Les objets PIN, PUK, APDU, AKA, TPDU et texte privé s'effacent à
leur destruction et leurs formats de diagnostic sont expurgés.

## Profils opérateur et APN

Le module [`carrier`](src/carrier.rs) possède les configurations privées. Un
`Profile` lie explicitement l'abonnement et sa génération modem (`Binding`) à
une révision, un nom APN de 100 octets maximum, les rôles Internet/IMS/MMS et
une famille IPv4, IPv6 ou double pile. `select` refuse une autre SIM, une autre
génération ou un rôle absent ; aucun abonnement de secours n'est sélectionné
implicitement. Le superviseur doit changer la révision dès qu'il remplace la
configuration d'un profil.

`Credentials` déclare PAP, CHAP ou PAP/CHAP, avec 127 octets maximum pour chacun
des champs utilisateur et mot de passe. Les secrets ne sont pas clonables,
sont masqués dans les diagnostics et s'effacent explicitement ou à leur
destruction. Leur présence ne réalise aucune authentification du modem.
`MmsSettings` exige une URL MMSC HTTP(S) validée, accepte un proxy HTTP explicite
et fixe le plafond opérateur du PDU, entre 1 et 307 200 octets. Les URLs sont
bornées à 512 octets ; identifiants dans l'autorité, fragments, ports invalides
et URI relatives sont refusés. Une notification n'autorise que l'origine du
MMSC configuré, avec le même schéma, hôte et port. Les redirections et la
récupération depuis une autre origine ne font pas partie du contrat.

Le profil occupe au plus 1 400 octets et ses credentials au plus 280 octets sur
l'ABI hôte testée. Ces objets restent dans les services et ne sont jamais des
projections publiques. L'activation PDP, le routage, le DNS et l'exécution de
PAP/CHAP restent aux propriétaires réseau/modem et au BSP.

## Sous-profil MMS et transactions

Le module [`mms`](src/mms.rs) fournit `encode`, `decode` et `decode_push`, puis
`Client<T: Transport>` pour exécuter les transactions hors cadence graphique.
Le format suit le sous-ensemble commun MMS 1.0–1.3 décrit par
[OMA MMS Encapsulation 1.3, sections 6–8](https://www.openmobilealliance.org/release/MMS/V1_3-20110913-A/OMA-TS-MMS_ENC-V1_3-20110913-A.pdf)
et les encodages de
[WAP WSP 230, sections 8.1, 8.4.2 et 8.5](https://www.openmobilealliance.org/tech/affiliates/wap/wap-230-wsp-20010705-a.pdf).
Il encode et décode M-Send.req, M-Send.conf, M-Notification.ind,
M-NotifyResp.ind, M-Retrieve.conf et M-Acknowledge.ind. WSP Push non confirmé
peut encapsuler une notification ; l'identifiant applicatif, s'il existe, doit
désigner MMS. Le transport SMS/WDP doit auparavant réassembler et admettre la
notification.

Le contenu admis est `application/vnd.wap.multipart.mixed`, avec huit pièces
et huit destinataires `To` au maximum. Les adresses sont numériques PLMN ou
shortcodes, avec vingt chiffres maximum ; les chaînes sont UTF-8/ASCII et les
paramètres de charset admis sont US-ASCII et UTF-8. Les pièces restent des
octets opaques : aucun nom n'autorise un accès fichier et aucun contenu ne
déclenche de téléchargement ou d'exécution. L'encapsulation accepte les noms
de média textuels et les codes WSP text/plain, text/html, GIF, JPEG, PNG et WBMP.
Les paramètres de pièce admis sont charset et name ; les en-têtes supplémentaires
admis sont Content-Location et Content-ID.

Ce sous-profil refuse Cc/Bcc, les adresses email/IP, les charsets et en-têtes
inconnus, multipart/related et les multipart imbriqués, DRM, MMBox, les PDUs de
rapport de livraison/lecture et WSP Push confirmé. Il ne possède pas de moteur
de présentation SMIL. L'expiration est relative ; le format absolu est refusé.
Il ne constitue pas une implémentation complète du standard MMS.

Les bornes de mémoire distinguent l'enveloppe et les charges utiles :

- Le PDU complet, en-têtes et charges utiles compris, tient dans 300 Kio
  (307 200 octets), éventuellement réduits par le profil opérateur.
- Les en-têtes MM1 de premier niveau sont limités à 4 Kio ; l'en-tête de chaque
  pièce est limité à 1 Kio. **Cette borne de 1 Kio ne limite pas sa charge
  utile**, qui partage le plafond du PDU avec les autres pièces.
- L'encodeur réutilise un tampon temporaire de 1 Kio pour l'en-tête de pièce.
  Les métadonnées `Message` occupent au plus 1 Kio et `Client` au plus 256 octets,
  hors transport, sur l'ABI hôte testée. Les codecs n'allouent pas.
- Les buffers de PDU et de réponse appartiennent à l'appelant ; le décodage
  emprunte leurs tranches. L'appelant les efface après utilisation et à la
  révocation. Un échec d'encodage efface entièrement la sortie fournie.

`Client` possède une seule transaction active. Ses tickets comprennent une
séquence non réutilisée, l'abonnement, la génération modem et la révision du
profil. Les échéances sont monotones, en microsecondes, et incluent l'attente
du commit de réception. Un changement de profil/SIM/génération, une échéance
ou un retour arrière d'horloge annule le travail ; un envoi déjà commencé
conserve une issue inconnue. Le propriétaire doit appeler `revoke` au
verrouillage ou à la révocation des droits.

`Transport` est injectable et non bloquant : chaque `begin`/`poll`/`cancel`
doit effectuer un quantum borné, posséder ses propres buffers privés bornés
et les effacer à l'annulation. Le transport doit appliquer HTTP, le proxy,
la validation TLS et le routage de la SIM réellement sélectionnée ; il ne doit
suivre aucune redirection ni réessayer un POST automatiquement. L'admission
des droits, de l'itinérance et des frais reste au superviseur.

`Submitted` exige un M-Send.conf corrélé avec statut positif et Message-ID ;
il signifie seulement l'acceptation par le MMSC. Un succès HTTP seul ne suffit
pas. `Received` restitue un PDU validé sans acquittement : après commit durable
du ticket exact, le superviseur appelle `acknowledge_committed`. La récupération
immédiate produit alors M-NotifyResp.ind ; la récupération différée produit
M-Acknowledge.ind si le serveur l'a demandé. Cet acquittement possède un ticket
HTTP distinct, afin qu'une réponse GET tardive ne puisse pas le confirmer.
`notify` permet explicitement de différer ou de refuser une notification.

Ces interfaces empruntées restent utilisables sans stockage. Le propriétaire
durable et l'adaptateur réseau ci-dessous composent leur sous-profil ; aucune
disponibilité réseau, livraison ou qualification opérateur n'en est déduite.

## MMS durable et transports partagés

[`mms::stream::Service`](src/mms/stream.rs) possède l'envoi ou la récupération
d'un blob privé immuable. [`private_io::Store`](src/private_io.rs) fournit les
réservations de quota, ajouts séquentiels de 4 Kio maximum, scellement longueur
et SHA-256, lectures authentifiées par plage et checkpoints atomiques de 2 Kio
maximum. Le Runtime implémente ce contrat avec Gen-Cypher XGF3 ; le hash du
protocole ne remplace pas l'authentification du stockage. L'intention est
persistée avant le premier effet réseau. La réception doit être entièrement
scellée, validée puis journalisée avant `acknowledge`. Une erreur de stockage
ne produit aucun acquittement. La validation des pièces lit leurs en-têtes et
saute les charges utiles ; elle ne reconstruit pas un tampon de 300 Kio.

`carrier::Admission::from_snapshot` exige premier déverrouillage OS effectué,
session actuellement déverrouillée, politique autorisée et SIM réellement
`Ready` (donc PIN traité lorsqu'il est applicable). Les empreintes privées de
SIM/modem, la révision APN et la génération transitoire sont revérifiées avant
chaque progression. Le superviseur reconstruit cette admission depuis son état
de confiance ; une ancienne valeur conservée par l'appelant ne révoque pas
d'elle-même les droits. Au verrouillage, appeler `Service::abort(store)` et
purger les projections privées avant de relâcher les propriétaires.

Un checkpoint MMS `Armed` ou `Acknowledging` restaure une issue `Unknown`,
sans rejouer un POST. Un reçu `Received` peut être acquitté après reprise et
vérification des identités durables. Une notification préparée n'utilise pas
une expiration monotone issue d'un ancien démarrage : sa reprise est refusée.

Le raccord `Runtime::mms_store` associe désormais le checkpoint authentifié à
un véritable `JournalId`. Une notification seule reste `PendingDownload` ;
`Received` exige le blob complet scellé et validé. Le journal conserve le blob
initial d'un envoi, même lorsque le checkpoint référence ensuite la réponse du
MMSC. `Submitted` demeure une acceptation opérateur, jamais une livraison au
destinataire. Le pont `gen_runtime::mms_transport::Journaled` possède le
service et cette association, revalide politique/portée avant les effets et
revérifie le commit avant ACK. Son activation dépend d'une véritable route et
d'un profil admis ; une notification ou une restauration ne lance aucun GET.

`validate_blob` fournit au plus huit plages de pièces et leurs métadonnées,
dans une projection privée de moins de 4 Kio. Les noms et types MIME ne sont
jamais des chemins, URL ou autorisations de décodeur. La lecture Runtime d'une
pièce borne la plage à 4 Kio, authentifie le manifeste et les fragments,
revérifie `MessagesRead` et la révision, puis efface la sortie sur erreur. La
vue Communication consomme une projection séparée et des aperçus texte bornés,
sans multiplier la taille de chaque entrée d'historique.

Avec `network`, [`mms::network::Http`](src/mms/network.rs) utilise
`gen_network::http_stream::Task` et les connexions du `SharedNetwork` résident.
Le trait `Routes` injecte une route PDP observée pour le profil choisi, la CA,
l'UTC et l'entropie. Aucun second pilote/pile réseau n'est créé. Les ports
explicites sont admis ; proxy HTTP et littéral IPv6 sont actuellement refusés
par cet adaptateur. Le protocole HTTP exige Content-Length, refuse chunked,
redirection et renvoi automatique. Les boucles MMS lisent/écrivent au plus
4 Kio par progression ; établissement TLS et stockage restent en Background.

## eSIM : parcours consumer SGP.22 borné

[`esim::es10`](src/esim/es10.rs), [`esim::es9`](src/esim/es9.rs),
[`esim::lpa::Executor`](src/esim/lpa.rs) et
[`esim::download::Download`](src/esim/download.rs) implémentent le parcours
par code d'activation de base. Les encodages sont vérifiés contre
[GSMA SGP.22 v2.2.2, notamment 4.2 et ES9+/ES10](https://www.gsma.com/esim/wp-content/uploads/2020/06/SGP.22-v2.2.2.pdf)
et les séquences de la référence publique
[AOSP EuiccPort](https://android.googlesource.com/platform/frameworks/opt/telephony/+/refs/heads/main/src/java/com/android/internal/telephony/uicc/euicc/EuiccPort.java).
Le TAC réel fourni par le BSP occupe quatre octets BCD ; les capacités ne sont
jamais fabriquées pour satisfaire le serveur.

Le parcours lit Info1 et Challenge sur l'eUICC, appelle initiateAuthentication,
authentifie le serveur sur la carte, appelle authenticateClient, attend le
consentement explicite sur les métadonnées, prépare le téléchargement avec
le code de confirmation demandé, récupère puis installe le BPP. Il conserve
le reçu d'installation avant handleNotification et ne supprime la notification
sur la carte qu'après l'acceptation HTTP/JSON corrélée du serveur.
`Completed` constate ce reçu et cette séquence, sans activer le profil ni
déclarer la radio inscrite. Enable/Disable/Delete sont des opérations explicites
séparées avec résultat ES10 valide. Un simple `9000` n'est jamais un succès
d'authentification, d'installation ou de gestion de profil.

L'exécuteur possède SELECT ISD-R, vérification de l'EID attendu, STORE DATA
segmenté et GET RESPONSE. Tickets, canal exclusif, génération, échéance et
transaction lient chaque réponse à sa commande. Le transport APDU physique
reste injecté par le BSP ; il doit réserver le slot/port/canal effectifs.
La vérification cryptographique des signatures et certificats RSP est réalisée
par l'eUICC et le SM-DP+, pas remplacée par un booléen local. Le codec vérifie
les structures, transactions, hôte, challenges, contexte signé et hash de
confirmation échangés. Les secrets et scratch privés s'effacent à leur sortie.

[`esim::network::Https`](src/esim/network.rs) réutilise le propriétaire réseau
partagé, TLS avec CA/nom/date et le header typé
`X-Admin-Protocol: gsma/rsp/v2.2.2`. Il n'a pas de repli HTTP. La notification
d'installation doit cibler le même SM-DP+ que le téléchargement dans ce profil.
Les réponses JSON initiales/offre tiennent dans 32 Kio ; le BPP en base64 est
parcouru depuis un blob avec 4 Kio de scratch et décodé par blocs de 3 Kio.
La borne protocole BPP est de 1 Mio, 1 024 segments et 65 280 octets par segment ;
le quota inférieur du stockage prévaut. Avec le Runtime actuel (quatre blobs
de 300 Kio), **la réponse JSON base64 doit elle-même tenir dans 300 Kio** :
la charge BPP utile maximale est donc inférieure à 225 Kio selon l'enveloppe.
Le scénario complet testé reste dans quatre blobs simultanés.

`Download` possède moins de 40 Kio hors transports sur l'ABI hôte testée. Les
transitions utilisent deux scratch JSON de 32 Kio et un scratch APDU de 16 Kio,
en plus des buffers bornés de l'exécuteur/TLS ; elles exigent le contexte
Background et sa pile, jamais la pile Resident ou un callback UI. Il n'y a
aucune allocation dans les codecs ni dans le parcours APDU par blocs de
255 octets. Le démarrage HTTP et le handshake TLS ont les allocations bornées
du propriétaire réseau. Le coordinateur réserve huit identités de journal
durables (la sienne et les sept étapes du téléchargement) ; elles ne sont
jamais recyclées. Le magasin commun contient seize slots : les essais font
coexister quatre réservations WAP Push étrangères et ce parcours eSIM.
Après `Complete` ou `Rejected`, les blobs et slots des sous-opérations sont
retirés immédiatement ; seul le checkpoint terminal du coordinateur demeure.
`Unknown` conserve les preuves nécessaires. Une saturation est une erreur
explicite, jamais une autorisation d'écraser un autre service ou de rejouer
une mutation. Une coupure entre réservation d'ID et rattachement au journal
peut laisser un slot réservé sans propriétaire ; sa collecte exige une analyse
globale des propriétaires, et n'est pas effectuée aveuglément par l'eSIM.

[`carrier::EuiccAdmission`](src/carrier.rs) admet aussi une eUICC vide : la
session OS doit être déverrouillée après le premier déverrouillage, la politique
doit autoriser l'action, et le BSP doit avoir réellement observé EID, empreintes
de carte/modem, slot/port/canal, génération de session APDU et liste de profils
vide. Une réponse modem « SIM absente » n'est pas cette preuve. Une observation
PIN/PUK requise refuse toujours l'admission ; une carte avec profil exige son
état SIM réellement `Ready`. `WifiSelection` exige le choix explicite de la
route, ses générations, son association et son adressage observés. Le chemin
Wi-Fi n'exige aucun abonnement cellulaire prêt pour installer le premier profil.
La route cellulaire alternative exige sa propre SIM prête et son profil APN
Internet ; aucune bascule entre routes n'est implicite.

[`esim::service::Service`](src/esim/service.rs) consomme les commandes typées
Start/Consent/Cancel/Recover/Manage du contrat Connexions, avec les secrets
effaçables séparés. L'ID retourné par `act` est celui de l'événement Accepted et
de `Pending.operation`. L'offre apparaît seulement après authentification du
serveur et lecture des métadonnées ; consentement et confirmation sont liés
à l'opération et sa révision. `poll` relit les admissions de carte et de route.
`revoke_local` clôt les transports et efface les valeurs privées sans I/O ;
`lock(store)` peut en plus persister Unknown en Background. Une faute de
stockage n'empêche jamais la révocation locale.

Après une coupure, `lpa::Record::restore/recover` conserve les opérations armées
comme inconnues. Enable/Disable/Delete disposent de `reconcile`, qui vérifie
l'EID puis lit GetProfilesInfo sans rejouer la mutation. `download::Recovery`
restitue le reçu terminal, ou une issue inconnue pour un parcours interrompu ;
il ne reprend pas une session cryptographique eUICC supposée encore vivante.
[`esim::maintenance`](src/esim/maintenance.rs) exécute ListNotification,
RetrieveNotificationsList, handleNotification et NotificationSent pour seize
notifications maximum, avec séquence exacte et destination issue de la
métadonnée signée. Le serveur destinataire doit être admis séparément par TLS.
Le retrait sur la carte suit le succès serveur et son checkpoint durable.
Un Recover explicite réénumère ce qui reste sur la carte ; il ne répète jamais
Install/Enable/Disable/Delete. Il préserve un reçu d'installation déjà durable,
y compris si le commit du coordinateur avait échoué après le résultat ES10.
Sans reçu d'installation corrélé, l'issue reste Unknown. Les journaux de
maintenance `RSM2` lient aussi l'ID de leur APDU enfant, afin que ses blobs et
son slot restent analysables après une coupure pendant cette APDU.

Le refus de l'offre exécute CancelSession sur la carte, contrôle transaction,
raison et réponse signée, puis transmet cancelSession au SM-DP+. Seul le succès
corrélé du serveur termine cette annulation. Une annulation dont le résultat
est perdu n'est pas rejouée et peut rester Unknown. La reprise automatique
d'un téléchargement ou d'une session cryptographique interrompus est refusée.
Les blobs scellés sans référence nécessitent une collecte par le propriétaire
Runtime après analyse de tous les journaux ; seul le staging peut être éliminé
sans connaître le protocole.

Le sous-profil refuse SM-DS/discovery, codes d'activation étendus, règles PPR/RAT,
icônes et extensions de métadonnées non présentées, extensions JSON/ASN.1
inconnues et JSON avec échappements dans les champs protocolaires. Le cadrage
admet les signatures RSP de 64 octets et clés non compressées de 65 octets ;
la carte vérifie les courbes et certificats correspondants. Ces limites sont
des refus, pas des capacités simulées. Aucune certification GSMA, PKI commerciale ou interopérabilité
radio n'est revendiquée par les tests de pairs scriptés.

Le raccord [`kernel::service::esim`](../../kernel/src/service/esim.rs) compose
ce propriétaire avec le magasin privé Runtime et les projections Connexions.
`DevicePlatform::Euicc` ne fournit que les faits physiques, capacités observées,
informations de l'appareil et transport APDU exclusif ; il ne connaît ni
politique OS, ni UI, ni coffre. `Device::revoke` ferme localement et efface ses
caches sans I/O bloquante. `RouteProvider` est injecté par le superviseur autour
de son unique `SharedNetwork`. Les BSP actuels répondent Unavailable : ils ne
fournissent encore ni eUICC native, ni association Wi-Fi/adressage attestés,
ni résolution DNS et confiance SM-DP+ configurées. Aucune route ou commande
active n'est fabriquée pour leur présentation.

La mesure ARM64 du raccord actuel donne **6 576 octets** pour le contrôleur et
**32 792 octets** pour son `Service`, soit **39 368 octets retenus**, alloués une
fois en Background. Les buffers des tâches HTTP/TLS et allocations du stockage
sont comptés séparément par leurs propriétaires ; cette somme ne les inclut
pas. Une projection possédée est allouée seulement lorsqu'elle change, jamais
à chaque frame ou poll. Au repos, en attente de consentement ou dans un état
terminal, le raccord n'ajoute aucune échéance périodique ; un travail actif
dispose d'un quantum de progression de 20 ms et d'une échéance de protocole.

## Raccordements encore nécessaires

Cette file est volatile : elle ne remplace pas le journal chiffré durable.
Le superviseur doit persister l'intention avant d'appeler `progress`, puis les
confirmations, et réconcilier les issues inconnues après une coupure. La remise
`poll_received` doit être suivie d'un commit durable du fragment avant
`acknowledge_received`. L'empreinte du TPDU et l'identité stable de la SIM servent
à dédupliquer dans ce journal, pas le jeton transitoire. Les modes directs
`CMT`/`CNMA`, la réénumération `CMGL` après saturation/redémarrage et la
corrélation des rapports d'état restent à raccorder. Configurer le BSP pour les
notifications stockées `CMTI` et un accès exclusif à ce stockage modem ; aucune
autre entité ne doit réutiliser un index en attente d'acquittement.
`Event::Delivery` représente
le résultat agrégé de tous les segments, pas la réception d'un seul fragment.

`uicc` fournit les APDU courtes PIN/PUK et AKA, ainsi que le décodage des réponses
succès/resynchronisation et des tentatives restantes. Le parcours eSIM ci-dessus
est composé au superviseur avec Runtime, politique et présentation ; son
activation physique reste soumise au transport APDU et aux observations du BSP,
ainsi qu'à une route réseau réellement admise. Sa présence seule ne rend aucune
eUICC physique disponible.

Les transports radio réels, IMS/AKA/IPsec/audio opérateur, les routes de données
APN et le service MMS ne deviennent pas disponibles par la présence de ce
crate. Ils nécessitent les propriétaires correspondants, le profil opérateur et
la qualification du périphérique. Les tests hôte utilisent un canal injecté,
pas un modem ni un réseau commercial.

## Vérification

`cargo test -p gen-telephony` couvre les vecteurs de TPDU, caractères, frontières
de segments, troncatures et entrées hostiles, les générations et expirations,
les réponses AT fragmentées et les transferts partiels, la file multipart et
les pertes de résultat. Les capacités mémoire ont des assertions dédiées.
Les tests [`carrier`](tests/carrier.rs) et [`mms`](tests/mms.rs) ajoutent les
profils SIM/rôle, URLs, secrets, les transactions et les limites MMS. Des
vecteurs binaires indépendants, écrits directement selon les tables OMA/WSP,
couvrent les six PDUs et ne proviennent pas d'un aller-retour de l'encodeur.
Les tests couvrent aussi troncatures, mutations, longueurs hostiles, mauvais
type MIME, redirection HTTP, réponses tardives, changement de révision,
expiration, révocation et absence d'acquittement avant commit durable.
La validation exécutée après ajout des propriétaires durables est de
**143 tests hôte réussis** dans `gen-telephony --features network`, dont
36 tests MMS streaming/ES9/ES10/LPA/téléchargement/coordinateur et borne mémoire.
Les fichiers [`fixtures/esim`](tests/fixtures/esim) sont construits séparément
selon ASN.1/RFC4648, pas par l'encodeur testé. Leurs certificats et signatures
sont des octets opaques de test ; ils ne prouvent aucune vérification PKI.
Le scénario couvre le parcours complet, quatre blobs maximum, refus de
transaction/hôte erroné, confirmation absente, révocation, coupure sans replay,
enveloppes JSON malformées et BPP traversant plusieurs tranches. Les scénarios
du coordinateur couvrent l'eUICC vide sur Wi-Fi choisi, le refus d'un PIN non
traité, l'annulation signée, deux coupures successives pendant une récupération,
le résultat de gestion durable suivi d'une faute de journal, la coexistence de
quotas et la libération terminale sans rejeu. Rustfmt et
Clippy `--all-targets --features network --offline -- -D warnings` sont exécutés.
Aucun test opérateur ou matériel n'a été exécuté pour ce lot.
`cargo clippy -p gen-telephony --all-targets -- -D warnings` et
`cargo check -p gen-telephony --target aarch64-unknown-none-softfloat`
contrôlent le portable et la cible réelle du dépôt.

Références de protocole : 3GPP TS 23.038 (alphabets), TS 23.040 (TPDU),
TS 27.005 (commandes SMS), TS 27.007 (commandes modem), TS 31.102 (USIM).

### Notifications WAP binaires

`Backend::poll_wap_push` expose une réception privée distincte des SMS texte.
Le parseur admet uniquement SMS-DELIVER 8 bits non compressé, UDH canonique
avec ports 16 bits vers 2948, et concaténation bornée à huit segments.
`set_wap_reception(false)` efface les données reçues, invalide les jetons
non acquittés et suspend leur relecture ; il conserve l'index modem pour
une reprise autorisée. Le propriétaire `WapWorker` du superviseur compose
ce contrat avec les checkpoints Runtime, puis valide WSP Push et MM1.
Le journal reçoit PendingDownload même sans profil opérateur. La réception
ne crée ni transport HTTP ni preuve de disponibilité d'un réseau mobile.
