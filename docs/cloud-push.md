# Réception Push Cloud scellée

Le serveur consomme exclusivement le package npm public gen-node 2.7.1. Le module
`push` possède `POST /push/receivers`, `/push/revoke` et `/push/publish`.
`src/sockets/push/index.ts` déclare son WebSocket natif sur le serveur HTTP
existant : pas de Socket.IO, de serveur parallèle ou d'accès au framework auteur.
Le chemin canonique est `/sockets/push` et l'Origin logique est exactement
`https://ogen.os`. Queries, cookies, mauvaise origine et sessions Cloud complètes
sont refusés. L'inscription HTTPS garde le contexte public `ogen-os-cloud-v1`
et l'Origin configurée de l'API, sans contourner son middleware HTTP.

## Autorités distinctes

L'inscription exige coffre ouvert, session Cloud authentifiée et consentement
local. Seuls clé ML-KEM publique, scope opaque et canaux autorisés sont envoyés.
Le secret Receive aléatoire de 256 bits est distinct du bearer du coffre. Le
serveur n'en garde que le hash, lié au compte, device, receiver et époques.
Il permet réception, ACK et renouvellement, pas comptes, clefs, Store ou
publication. Sa durée est 24 h, avec renouvellement à 20 h et nouvelle
validation des époques ; une capacité expirée ne peut pas être renouvelée.

Le verrouillage ordinaire détruit session Cloud et clefs de lecture, mais garde
cette autorité limitée en RAM. Aucun reçu réseau n'est admis avant le premier
déverrouillage après reboot. Déconnexion de compte, coupure Internet,
désactivation Push, faute et arrêt détruisent capacité, writer et flux possédé.
Le refus 4003 ne déclenche aucune reconnexion automatique ; une nouvelle
authentification ou un consentement explicite est nécessaire.

Le logout d'une session Cloud n'est pas une révocation du device : Receive
reste indépendant de cette session et de son expiration. La déconnexion dans
OGEN OS détruit immédiatement l'autorité Receive, le writer, le flux et la
projection locaux ; elle ne promet pas une mutation distante lorsqu'elle est
effectuée hors ligne. La révocation distante explicite du device ou du compte
invalide ses capacités Receive par les époques revalidées dans chaque transaction
et pendant la connexion. Aucun secret de session Cloud n'est conservé pour
simuler cette autorité après verrouillage.

Les producteurs approuvés sont déclarés dans `CLOUD_PUSH_PUBLISHERS_FILE`,
fichier privé borné de couples `{application, publicKey}` ML-DSA-65. Il ne
contient aucune clef privée ; absence du fichier signifie aucun producteur
approuvé. Chaque publication signe le contexte `ogen.push.publish.v1` et le
document canonique comprenant receiver, canal, génération, séquence,
identifiant, expiration, clef et digest du contenu scellé. La source découle de
la clef approuvée et de l'abonnement courant, jamais d'un champ JSON ou d'une
session utilisateur. La vérification utilise le worker WASM borné existant.

## File et transport

Un receiver possède au plus 128 cellules, avec expiration à sept jours. Les
cellules acquittées ou expirées sont réutilisées ; une cellule vivante non
acquittée n'est pas évincée. Les seize états d'abonnement conservent les dernières
séquences et reçus, même après réutilisation d'une cellule. Les u64 du protocole
sont des chaînes décimales. Un seul événement est en vol, avec crédit 0/1. Un
curseur annoncé par le client n'autorise aucune suppression.

Chaque livraison et ACK relit sa transaction et ses fences compte/device/
capacité/connexion. Le close ou ACK d'une ancienne connexion n'agit pas sur la
nouvelle. Une change stream Mongo native, obtenue via le repository public,
constitue seulement un signal de réveil. Chaque réplica ouvre son watcher avant
le rattrapage ; un événement durable dédié vérifie sa disponibilité avant
admission. Les CAS ne modifiant que la révision sont ignorés pour éviter un
réveil récursif. Une rupture retire la disponibilité et ferme les receivers
avec 1012. Aucun polling Mongo ne masque l'absence de replica set ou de droit
watch. Ping intervient à 60 s, Pong est attendu sous 15 s.

Le client Rust utilise `SharedNetwork` et une des quatre connexions TCP. Le codec
RFC6455 sans I/O est complété par validation des headers, tailles, masque, RSV,
fragmentation et frames de contrôle. Les futurs TLS de lecture et d'écriture
restent vivants pendant Pending : envoyer un ACK n'annule pas une lecture TLS.
L'IRQ ne traite ni payload, crypto, stockage ou publication ; elle acquitte le
pilote et réveille Background. Les échéances TCP, de renouvellement et de flux
pilotent le service. La reconnexion réseau a un backoff exponentiel avec jitter,
plafonné à 60 s ; les refus d'authentification sont exclus de cette reprise.

Les messages sont bornés à 16384 octets, les capsules à 7991 octets sur le wire.
Le serveur limite aussi connexions, authentifications, handlers et débits ; les
clés JSON dupliquées, propriétés héritées et données binaires sont refusées.
Les frames ne contiennent aucun titre ou corps privé en clair.

## Inbox locale et commit

Huit slots Push de 8192 octets sont distincts des huit slots SMS. L'index MAC
fait moins de 1 Kio ; aucune borne existante de SMS ou de notification n'est
augmentée. Le clair maximal reste 2048 octets avant ML-KEM/XGEN. Le writer MAC
est dérivé dans un scope réservé distinct et n'a aucune clef de déchiffrement.
Le receiver KEM public et son handle privé scellé n'exposent pas de matière
privée exportée.

Capsule et index/curseur sont écrits dans un seul `WritePlan` avant le retour du
reçu autorisant l'ACK. Saturation signifie crédit zéro, sans éviction ou faux
ACK. Une copie en vol chiffrée peut rester dans le buffer transport jusqu'à
libération d'un slot. Un échec de stockage retire le writer et ne produit aucun
reçu positif.

Au déverrouillage, une capsule maximum par passage est importée après validation
de l'incarnation d'installation, génération, permission et préférence.
L'incarnation provient de la révision stable de la clef applicative enveloppée,
et non d'une instance lancée ou d'un numéro de paquet modifié à chaque mise à
jour. Une réinstallation depuis un autre compte invalide aussi les capsules
anciennes, sans les ouvrir. Le temps de policy est
monotone, distinct de l'expiration UTC. Commit du Center précède le retrait de
la capsule ; les deux fenêtres de crash sont idempotentes. Un payload réseau
invalide mais authentifié en stockage est retiré sans notification, afin de ne
pas empoisonner l'inbox ; une faute du MAC de stockage reste une erreur.

La projection verrouillée est seulement un compteur borné à huit, filtré par
la préférence de présence au verrouillage. Elle ne contient ni source
applicative, route, titre, numéro ou corps. Les préférences de visibilité sont
rétablies sous autorité du coffre après reboot avant d'afficher ce compteur.

## Validation reproductible

`push_spool` exerce les vrais ML-KEM/XGEN, coffre fermé, remount, import,
idempotence, contenu invalide, politiques et erreur d'écriture. Les tests UI
contrôlent masquage, réponses tardives, bandeau, filtres et rendu sans allocation.
`scripts/push-native.cjs` utilise TLS, le transport public gen-node et deux
services sur un vrai replica set Mongo, dont les watchers livrent entre réplicas.
Il utilise uniquement des bases, identités et certificats jetables. Les rapports
de cette campagne sont sous `artifacts/notifications-push-*`; un résultat de ces
tests hôte ne remplace pas une preuve de présentation ou d'IRQ sur matériel.
