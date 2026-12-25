# Client OGEN Cloud et portefeuille

L'interface émet des intentions typées vers Background. Le Runtime conserve la
clé ML-DSA-65 du profil, ses clés de portefeuille et les points d'audit chiffrés.
`gen-cloud` possède le protocole JSON/signature ; le serveur `server/cloud`
possède l'identité distante et les opérations transactionnelles. L'UI, les apps,
les gestes, le rendu et les appels système ne font ni réseau ni signature.

## Configurer une origine de confiance

Le noyau intègre une seule origine Cloud explicitement choisie à la compilation :

```sh
export GEN_OS_CLOUD_CA=/chemin/ca-ecdsa-p256.der
export GEN_OS_CLOUD_HOST=cloud.exemple.net
export GEN_OS_CLOUD_IP=192.0.2.1
export GEN_OS_CLOUD_PORT=443
```

La CA DER est publique et bornée à 8 Kio. Le nom DNS, l'adresse IPv4 et le port
sont séparés ; l'adresse ne remplace pas la vérification du nom. La provenance
de l'image lie les octets de CA et ces trois paramètres, sans exporter le chemin
du poste. Une configuration partielle sans CA est refusée. Sans configuration,
la projection système indique que Cloud est indisponible.

Ce sous-profil réutilise TLS 1.3/AES-128-GCM et WebPKI existants, avec vérification
du nom, de la chaîne et de la date ; son fournisseur de certificat actuel prend
en charge ECDSA P-256. Une date UTC exploitable est obligatoire. L'origine signée
est `https://nom` ou `https://nom:port` pour un port autre que 443. Il n'y a ni
redirection, ni repli HTTP, ni certificat accepté par simple empreinte d'adresse.
Le routeur DNS et les autres familles IP pourront évoluer dans le propriétaire
réseau sans déplacer ces décisions vers l'UI.

## Inscription et connexion

Depuis une session locale persistante déverrouillée, Créer mon adresse et Me
connecter suivent le même parcours de preuve de possession :

1. Le Runtime crée ou relit l'identité de signature scellée du profil.
2. Le service réserve son flux sur le propriétaire réseau partagé avant toute
   progression asynchrone et soumet `POST /identity/challenge`.
3. Le codec vérifie origine, opération, adresse, clé, nonce et expiration, puis
   reconstruit les octets exacts à signer. Le Runtime signe uniquement ce contexte.
4. `POST /identity/complete` retourne l'identité du compte, l'époque réelle de
   l'appareil et un token opaque. Une preuve ML-DSA distincte publie ensuite la
   clé publique de réception par `POST /identity/receiving` ; elle lie compte,
   appareil, époque, version et usage `portfolio.receive`. Le serveur revalide
   l'autorité et conserve cette liaison immuable. L'identité distante est liée
   au Runtime après revalidation de l'époque, du scope et du déverrouillage.
5. Le changement de scope retire les tâches, les projections et les opérations
   de l'ancien scope. Le token est adopté sous la nouvelle époque de confiance.

Le bouton de connexion ne prétend pas envoyer un code e-mail. Le contrat
historique `VerifyCode` demeure explicitement indisponible pour cette passerelle.
Le profil logiciel prouve une clé locale ; il ne fournit pas une attestation
matérielle ou une garantie d'un seul compte par téléphone. Le serveur conserve
un choix explicite entre cette politique et une admission matérielle stricte.

Un seul échange de connexion est actif, avec une échéance monotone absolue de
30 secondes pour l'ensemble du parcours. Une mutation à l'issue inconnue n'est
pas répétée automatiquement. Verrouillage, retrait du réseau, changement de
scope ou d'époque retirent les travaux et les tokens. Annuler un formulaire
inactif ne déconnecte pas une session distante déjà admise ; se déconnecter du
compte ou fermer le coffre retire toujours ses capacités locales.

Le contexte HTTP public est explicite : `Origin` est l’origine HTTPS configurée et
`x-app` vaut `ogen-os-cloud-v1`, admis par le module Applications natif. Il ne
remplace jamais une preuve de clé ni un bearer.

Le token n'est accessible qu'au service propriétaire. Son accès revérifie
scope Account, époque, réseau autorisé, date UTC et temps monotone. La validité
est vérifiée sans allocation pendant les passages de service ; une chaîne
secrète temporaire est construite seulement pour une véritable requête. Le
service conserve l'échéance exacte du token, sans réveil périodique au repos.

## Métadonnées et opérations du portefeuille

La page Paramètres reçoit huit métadonnées au plus : identités, algorithme,
empreinte, version, état, destinataires, dates et politique d'exportation. Aucun
token, enveloppe, clé ou résultat cryptographique privé n'entre dans la projection.
Les demandes et réponses sont liées à la génération de vue, à son époque et
à la révision connue. Quitter la page annule le travail correspondant ; une
annulation ancienne ne peut pas retirer la demande d'une nouvelle vue.

Les pages Clés, Appareils, Historique, Versions, Destinataires, Enrôlement et
Secours sont mutuellement exclusives. La projection reste sous 2 304 octets,
et le propriétaire UI complet reste sous 4 Kio. L'historique se raccorde au
checkpoint conservé dans le coffre avant affichage : les pages anciennes sont
vérifiées jusqu'à cette ancre, sans prétendre rendre le serveur inviolable.
Le statut local d'une clé passe à Disponible seulement après inspection du
matériau scellé et comparaison de son empreinte.

Le [parcours natif multiappareils](cloud-native-wallet.md) décrit rapprochement,
consentements, import, preuves de réception et limites d'export du BSP.

Une actualisation lit le point d'audit local authentifié, puis les événements
Cloud par pages de 32. Le codec vérifie chaque chaîne SHA3 et sa continuité ;
le Runtime conserve le nouveau point avant publication. La page de clés n'est
acceptée qu'à la même révision et avec la même tête d'audit. Une modification
distante concurrente provoque une nouvelle progression d'audit, toujours sous
l'échéance de 30 secondes ; une trace incomplète ne devient pas une page validée.
Un long historique peut nécessiter plusieurs actualisations explicites, chaque
préfixe déjà vérifié restant conservé.

Créer, renouveler et révoquer exigent la confirmation de l'utilisateur et la
révision exacte affichée. Le Runtime stage le matériel de clé sous l'identité
et la version avant le POST. Une réutilisation de cette identité/version relit
les mêmes octets authentifiés. Le serveur lie la mutation à son identifiant
d'opération et publie un reçu transactionnel. Un échec ambigu bloque les nouvelles
mutations du propriétaire jusqu'à une actualisation ; aucune opération n'est
réémise automatiquement. Même après reçu valide, une erreur de la relecture
d'audit/page ne transforme pas Confirmer en création implicite d'une deuxième clé.

Les nouvelles clés utilisent les [enveloppes portables v2](../server/cloud/contracts/v2.md)
indépendantes du profil d’origine. Le matériau GCSL et la DEK restent des handles
Gen-Cypher ; ML-KEM fournit les enveloppements pour les récepteurs admis et ML-DSA
signe le manifeste. Un kit personnel vérifié ajoute son récepteur de secours.
`materialVersion`, `envelopeRevision` et version historique sont distinctes.
Transférer conserve l’empreinte du matériau, ses dates et ses politiques.

Le journal chiffré conserve une seule mutation en vol : chemin, identifiant,
révision attendue, SHA3 et octets exacts. Il survit au verrouillage, au redémarrage
et à la perte de réponse après commit. Actualiser interroge le reçu et vérifie
l’audit avant de retirer le journal. Sans reçu, **Réessayer l’opération exacte**
exige une confirmation ; aucun nouveau matériau ou identifiant n’est créé.
Le journal refuse les corps de plus de14 Kio avant envoi. Une demande trop grande
est indisponible, sa sécurité n’est jamais abaissée pour la faire passer.

**Appareils autorisés** reçoit huit métadonnées et leurs époques. La révocation
d’un autre appareil exige confirmation et CAS de l’époque ; les paquets publics
et preuves cryptographiques ne sont pas des projections UI. Retirer l’accès ne
rappelle jamais un matériau déjà récupéré. Le journal protège une continuité
relative au dernier checkpoint local, sans inventer de transparence indépendante.

## Export et récupération personnels

Le [compagnon PC](cloud-recovery-companion.md) fournit une voie concrète sur un
hôte Linux autorisé : image fermée sous verrou OFD, kit, secret32 séparé et ancre
propriétaire. Le statut « secours vérifié » exige export/relecture/import/remontage
d’un canary dans un profil indépendant. Cette première preuve ne prétend pas
encore avoir restauré toutes les clés distantes. La commande `cloud-recover`
effectue séparément l’admission serveur à deux preuves, la connexion, la reprise
des clés actives autorisées et leur vérification après remontage du coffre cible.

Le compagnon utilise `/usr/bin/curl` pour TLS1.3 avec CA explicite et certificat
vérifié ; Rust conserve protocole, handles et journal. Il ne remplace pas
`gen_network` dans l’OS. Les secrets ne sont ni arguments ni variables
d’environnement ; réponses bornées64 Kio, échanges17s. Un BSP sans export fichier
ou transport natif reste indisponible pour ces manipulations : aucune méthode
POSIX fictive n’est ajoutée dans un noyau mobile.

## Transport et mémoire

`gen_network::json::Job` réutilise `http_stream::Task`, son encodage, ses files et
son TLS. Il accepte au plus 128 Kio de demande et 64 Kio de réponse ; la connexion
utilise une borne de réponse plus petite de 16 Kio. L'enveloppe de clé initiale
et son destinataire doivent tenir dans cette borne ; aucun téléchargement de
corps arbitraire ni chaîne de décompression n'est ajouté.

Le propriétaire progresse d'un chunk de 4 Kio en émission et d'un chunk en
réception par passage. Il préalloue la réponse à la construction, efface les
octets déjà remis au transport et ne publie qu'un corps entièrement encadré.
Les mailboxes et le scratch existants gardent leur propriétaire et leur
effacement sur annulation. TLS peut encore effectuer ses calculs/allocations
bornés pendant la progression Background ; ce n'est pas un exécuteur temps réel
dur. Aucun tableau ou tampon plein écran graphique n'est ajouté.

Le profil HTTP exige `Content-Length`, `application/json` et une réponse 2xx.
Les réponses chunked, compressées, redirections, longueurs ambiguës et corps
excessifs sont refusés. Le serveur ou son ingress doit conserver ce contrat.
Le bearer explicite est borné à 128 octets et refuse toute injection d'en-tête ;
le constructeur HTTP non chiffré refuse un bearer. Les octets ne sont jamais
imprimés dans les journaux. Le refus d'un constructeur ou la perte du flux
ferment seulement ce flux, sans réinitialiser le périphérique réseau commun.

## Validation d'interopérabilité

`python3 scripts/smoke_cloud.py --gic 3` démarre une image ARM64 avec une CA de
test dédiée, un serveur HTTPS local et un volume chiffré jetable. Il exerce
l'inscription depuis l'UI, la vraie signature ML-DSA du challenge, la liaison
du compte, puis création, rotation, révocation et retrait du portefeuille au
verrouillage. Les contrôleurs gen-node et le vérificateur WASM sont réels ;
seul l'adaptateur de persistance du serveur est une fixture SQLite temporaire.
Ce scénario ne qualifie donc pas Mongo en replica set ni un déploiement public.
Le rapport est `artifacts/cloud-gic3.json` ; aucune clé ni aucun jeton n'est
conservé dans les captures ou journaux. L'image normale est reconstruite sans
la configuration de confiance du test pour les autres parcours QEMU.

Les preuves Mongo/HTTP réels et du compagnon décrites dans le
[serveur Cloud](../server/cloud/README.md#vérifications) sont complémentaires :
une fixture SQLite ou un test de codec ne qualifie pas l’ingress public.
