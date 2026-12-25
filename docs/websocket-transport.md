# Transport WSS résident

`gen_network::websocket::Task` possède une session WSS du contexte Background.
Son constructeur reçoit une `Connection` déjà admise par le propriétaire
`SharedNetwork`, son autorité et son époque. Il ne réinitialise aucun pilote et
n’ajoute aucune interface smoltcp : le flux occupe une des quatre places TCP
existantes. `Network::system_stream` conserve le scope System au verrouillage ;
la fermeture d’une session Push retire seulement son canal. Une coupure globale
ou une faute peut également révoquer l’époque System.

Le chemin est fixé à `/sockets/push`, l’Origin à `https://ogen.os`. Le seul
credential transmis est le Bearer Receive de 64 caractères hexadécimaux ; aucun
cookie, jeton Admin, paramètre de requête, sous-protocole ou extension n’est
ajouté. TLS emploie le fournisseur existant, son CA admis, le nom DNS et une UTC
qualifiée. Une erreur n’ouvre aucun repli en clair ni redirection. Le HTTP 101
signifie seulement que le transport est ouvert : le service attend encore le
`push.ready` typé avant de considérer son inscription comme active. Le framework
peut refuser son authentification après le 101 avec une clôture 4003.

## Progression et propriété

Le codec sans I/O `embedded-websocket 0.9.5` assure encodage, masquage CSPRNG et
décodage. Une garde exige d’abord les trois en-têtes Upgrade/Connection/Accept
présents et uniques, puis laisse le codec vérifier le nonce Accept. Elle refuse
extensions, sous-protocoles et cadrage HTTP de corps inattendus. Pour les trames,
elle valide RSV, masque serveur absent, opcode, FIN de contrôle, longueur minimale
et bornes avant de confier des octets au codec. Les messages sont uniquement du
texte UTF-8, au plus 16 384 octets et 64 fragments ; un Ping/Pong intercalé ne change
pas le message en cours. Le contenu chiffré et le JSON canonique restent vérifiés
par le protocole Push, hors de ce transport.

Les deux futures TLS de lecture/écriture survivent à `Pending`. Une écriture
hello, ACK ou Pong n’annule pas une lecture partielle de record TLS. Le `split`
utilise deux handles privés vers **la même Connection** ; le dernier handle
possède sa destruction. Les emprunts du TCP se terminent dans leur poll primitif,
avant tout `await` ; seule l’annulation terminale abandonne les futures TLS.
Le matériel, les clés et les octets ne sont jamais accessibles depuis l’UI.

`send` admet atomiquement une place d’attente, en plus de la trame déjà en cours.
`receive` remet un message complet ; une sortie trop courte le laisse intact.
Quatre contrôles courts au maximum attendent leur émission. Une fermeture
remplace les contrôles devenus inutiles et possède un délai absolu de 5 secondes.
Les seuls Pongs encore nécessaires peuvent être encodés pendant CloseSent sans
rouvrir la session. Un statut reçu, notamment 4003, reste terminal même si le pair
coupe TCP avant l’acquittement de notre réponse. Le transport ne réessaie jamais
automatiquement une authentification refusée.

Les mailles de données, records TLS et tampons de cadrage sont possédés et
effacés à la consommation, à l’annulation ou à leur destruction. Sur l’ABI hôte
64 bits : `Flow` 33 552 octets, codec 352, deux tampons fil 32 796 et records TLS
36 864. Le `Flow` reste dans son plafond testé de 35 Kio. Le CA, les chaînes
et les allocations bornées du handshake TLS existant s’ajoutent à ces nombres.
Aucun tampon de pixels, cache UI ou allocation au dessin n’est introduit.

Une progression est limitée à une trame entrante et une sortante avant sa
cession coopérative. `next_deadline_ms` expose une échéance immédiate uniquement
pour terminer ce travail déjà engagé ; au repos il conserve les échéances TCP,
de credential et éventuellement de clôture. Il n’ajoute pas de polling UI.

## Réveil réseau

Le HAL propose `NetworkDevice::enable_interrupts`, `interrupt` et un compteur
optionnel de diagnostic. Le défaut indisponible ne prétend pas disposer d’IRQ.
Le BSP QEMU fournit la base IRQ du transport MMIO. Le pilote active les
interruptions RX/TX dans les anneaux existants et publie une route immutable sous
garde IRQ. Son ISR acquitte seulement les bits de statut et incrémente un
compteur saturé ; elle ne récolte ni ne copie de paquet. Le timer/contrôleur
réveille ensuite Background, qui conserve la propriété des files.

Chaque IRQ réseau reconnue publie aussi un stamp noyau indépendant des compteurs
optionnels de diagnostic. Le propriétaire du lien reçoit sa source atomique à
l'initialisation, avant tout transfert. Il mémorise le stamp au début d'une
récolte réelle ; une lecture d'horloge, de délai ou un appel partagé redondant ne
consomme jamais cet événement. Une génération non récoltée dans la même
milliseconde conserve une seule échéance à la milliseconde suivante, sous la
limite commune de huit paquets. Une fois drainée, elle ne crée plus de réveil.
Une IRQ pendant la récolte impose une passe ultérieure. Avant de dormir, le
service recontrôle ce même stamp sous le masque IRQ du scheduler : une arrivée
après le calcul du délai interdit de stationner sur cet ancien calcul. Aucun
paquet n'est lu dans ce recontrôle. Ce mécanisme fonctionne aussi pour un pilote
qui n'expose aucun compteur de diagnostic.

La console de développement `ui stats` expose seulement
`NETWORK_IRQ supported=… count=…`. Ce compteur ne contient aucune adresse,
identité, charge utile ou clé. Un essai QEMU doit observer sa progression lors
d’une livraison pendant le verrouillage pour distinguer ce réveil d’une
progression au timer ; le probe hôte décrit ci-dessous ne mesure pas le GIC.

## Vérifications

Les tests Rust couvrent structure d’upgrade, doublons, longueurs et opcodes
invalides, fragmentation UTF-8, Ping/Pong, fermeture 4003, clôture initiée par le
client, maintien d’une lecture pendante pendant plusieurs écritures, pression
des mailles et effacement à la révocation. Les contrôles réseau antérieurs
restent applicables.

Les tests déterministes du lien couvrent l'IRQ après une récolte dans la même
milliseconde, l'arrivée entre calcul du délai et stationnement, une IRQ pendant
la récolte et une source de réveil indépendante du pilote. Ils vérifient aussi
l'absence d'échéance au repos après drainage. Les deux premiers cas échouent sur
la référence sans conservation du stamp (`network-irq-before.log`).

`scripts/probe_websocket.py` utilise le vrai `Task::tls`, sa PKI et son
`SharedNetwork` via un pont TCP smoltcp de harness vers localhost. Un credential
Receive jetable et la configuration restent dans des fichiers de mode 0600. La
publication se produit après `push.ready` et le probe exige la séquence publiée
attendue : deux services Push indépendants et les watchers du vrai replica set
Mongo acheminent le message. Un fichier de fixture est synchronisé avant son
ACK ; ce test ne remplace pas les preuves du spool chiffré Runtime. Il vérifie
aussi Ping/Pong, clôture, conservation du scope System lors d’un retrait
Application, refus 4003 et refus d’une mauvaise CA ou d’un mauvais nom DNS.

La preuve `artifacts/ecosystem-next/wss-native.json` repose sur la factory socket
publique gen-node 2.7.1 et le vrai service métier. Elle ne qualifie ni ingress,
déploiement public, support matériel réseau physique, consommation ni FPS.
Aucun coffre personnel ni périphérique physique n’est utilisé. Les exigences
de trame suivent [RFC6455](https://www.rfc-editor.org/rfc/rfc6455).
