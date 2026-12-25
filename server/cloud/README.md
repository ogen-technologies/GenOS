# OGEN Cloud

Ce consumer gen-node possède l'inscription OGEN, les appareils et sessions, et
le portefeuille de clés scellées. Il utilise le paquet publié gen-node 2.7.1,
Gen-Cypher 7.0.0 suite 0x0309 et Node 26.13.0. Les manifestes déclarent `latest` ;
`package-lock.json` fixe les artefacts installés. Aucun framework n'est copié.

## Architecture et propriété

Les contrôleurs `identity` et `wallet` déclarent validation, méthode, exposition
et authentification dans les contrats gen-node. Les services possèdent les
invariants ; les entités valident les valeurs. `MongoRepository` est l'unique
adaptateur de persistance : une transaction Mongo à lecture snapshot et écriture
majoritaire journalisée relie chaque mutation, sa version, le journal et son
reçu d'idempotence. Les index sont créés et vérifiés avant le premier accès.
Une base Mongo isolée sans transactions n'est pas un repli autorisé.

Les données appartiennent à `cloud_records_v1`, collection privée déclarée par
le modèle partagé. Les références `account` sont les identifiants publics
immuables du compte détenu par ce service, pas des références à un modèle privé
d'un autre serveur. Les modèles métier sont refusés dans Admin ; Admin et la
signature de transport entre serveurs ne constituent jamais une identité OGEN.

Chaque commande revalide session, appareil et compte dans sa transaction. Trois
CAS incrémentent réellement leurs révisions, y compris pour une lecture ou le
rejeu d'un reçu : une révocation concurrente écrit l'un de ces mêmes documents
et force le conflit/réessai avant publication. La lecture snapshot seule ne
suffirait pas à cette propriété. Ces écritures de contrôle ne changent pas les
époques d'identité ni les données de clés. Les lectures sont donc des opérations
réelles de service, pas des ressources publiques mises en cache par un CDN.

## Inscription et authentification

[Le contrat v1](contracts/v1.json) définit les entrées, limites et octets signés.
Une clé ML-DSA-65 générée et scellée sur l'appareil signe un challenge de 120 s
avec domaine, audience HTTPS, adresse, appareil, opération, nonce et expiration.
Le contexte de signature est `ogen.cloud.authentication.v1`. La vérification
Gen-Cypher s'exécute dans un worker, deux travaux en vol au maximum, avec un
délai de cinq secondes ; elle n'exécute pas de PQ dans la boucle HTTP.

Le déploiement choisit explicitement `CLOUD_REGISTRATION_MODE` :

- `device-key` admet une preuve de possession logicielle, sans prétention de
  résistance aux faux appareils. L'identifiant est le SHA3-256 de la clé
  publique ; une même clé ne peut créer deux comptes. Les métadonnées indiquent
  `device-key`, jamais une attestation matérielle inventée.
- `hardware-only` exige en plus une liaison appareil/empreinte présente dans
  le registre privé de matériel préalablement vérifié. Ce registre est un port
  de provisioning, pas une implémentation de TPM, d'attestation distante ou un
  vérificateur universel de certificats. Le statut renvoyé est `preprovisioned`,
  pas `hardware-attested`. Sa provenance et le contrôle physique
  relèvent du déploiement. Un champ HTTP ne peut pas l'alimenter.

L'adresse `@ogen-technologies.com` est ici un alias de compte Cloud réservé par
unicité, pas une boîte mail ni une preuve de contrôle d'une adresse existante.
Les noms d'administration sont réservés. Aucun email, OTP, SMS ou secret de
coffre n'est envoyé. Connexion et inscription utilisent la preuve cryptographique
de l'appareil. La session dure quinze minutes ; seul le SHA3 du token aléatoire
256 bits est conservé. Un challenge consommé ne peut être rejoué. Après perte
de réponse, une nouvelle connexion réconcilie le compte sans recréer l'identité.

Les comptes peuvent enrôler au plus 64 appareils. Le nouveau protocole v2 exige
deux signatures du même challenge : nouvelle clé et appareil déjà autorisé.
Le challenge lie aussi la clé publique de réception ML-KEM, l’audience, le compte,
les époques et l’opération. L’ancienne route d’enrôlement par bearer seul refuse
cette opération. La liste de métadonnées est paginée par huit ; les paquets
publics et leurs preuves historiques le sont par deux pour borner les réponses.
Une révocation avec époque attendue invalide toutes les sessions de l’appareil.
La dernière clé d’accès nécessite un secours personnel actif avant son retrait.

La récupération est exclusivement détenue par l’utilisateur : secret aléatoire
de 32 octets séparé du kit signé, clés distinctes RecoveryAuth et RecoveryReceive,
capsules Gen-Cypher scellées et canary réellement importé. Le serveur ne reçoit
jamais le secret ni une clé privée. Le parcours `/identity/recovery/*` prouve le
secours et la nouvelle clé, révoque les anciens appareils et incrémente l’époque
du compte avant une nouvelle connexion. Il ne crée pas de session au simple
téléchargement d’un kit. Le droit temporaire de reprise des enveloppes dure
900 secondes et reste soumis au secours actif, aux politiques et aux fences.

Les challenges sont limités à 120/minute globalement, 12/minute par origine de
transport et 6/minute par alias ; les compteurs sont atomiques et partagés entre
répliques. L'IP provient exclusivement de la connexion et du proxy loopback
explicitement déployé. Ces limites ne sont pas une protection anti-Sybil ou
anti-DDoS complète. Le frontal HTTPS doit également borner connexions, requêtes
et tentatives. Les valeurs d'expiration restent vérifiées même avant le passage
du TTL Mongo ; un recul avant la date d'émission refuse une session/challenge.

## Portefeuille

Le serveur reçoit uniquement des enveloppes `GCSL` et des enveloppements de clé
par appareil, créés côté client. Il n'importe ni ne déchiffre une clé privée,
une racine de coffre ou un secret de récupération. Format, taille et politiques
sont contrôlés ; le serveur ne peut prouver l'identité ou la déchiffrabilité du
matériau caché dans un ciphertext. Le client vérifie ses empreintes et son AAD.

Chaque clé possède une identité stable, un libellé, un algorithme, des usages,
une empreinte, une origine, des dates, une politique d'export, une version et
une liste de destinataires autorisés. Les opérations sont distinctes :

- création, pagination des métadonnées et historique des versions ;
- rotation avec nouveau matériau et conservation des versions précédentes ;
- réenveloppement du même matériau pour ajuster les destinataires/politiques ;
- révocation terminale, sans réactivation implicite ;
- récupération explicite d'une enveloppe pour l'appareil courant, journalisée.

Le [format portable v2](contracts/v2.md) remplace la dépendance au profil d’origine
pour les nouvelles clés : le matériau chiffré reste identique lors d’un transfert,
mais la DEK est réenveloppée par ML-KEM pour chaque destinataire admis. Une
signature ML-DSA couvre l’ensemble. `materialVersion`, `envelopeRevision` et la
version historique sont distinctes. Les trois algorithmes du coffre utilisent
les handles Gen-Cypher existants ; aucun matériau brut ne traverse l’API.
Le format historique v1 demeure lisible par ses routes existantes, sans conversion
silencieuse de données. La migration explicite conserve son empreinte.

L'export exige les droits actuels du compte/appareil et du head **ainsi que**
ceux de la version demandée : validité, export autorisé et destinataire courant.
Un ancien reçu ne contourne pas un retrait de destinataire, une révocation, une
expiration ou un export nouvellement interdit. Les reçus gardent seulement
identité/version et résultat public ; aucun ciphertext ou enveloppement privé
n'est conservé dans les reçus ou les événements d'audit.

Toutes les mutations portent `operationId` et `expectedRevision`. Un rejeu exact
retourne le reçu acquis ; un contenu différent pour la même opération est refusé.
L'identité de clé, sa version, le head et le reçu sont atomiques avec l'audit.
Une panne ambiguë ne doit pas devenir un renvoi automatique sous une autre
identité. L'OS conserve son état inconnu jusqu'à réconciliation explicite.

L'audit contient acteur appareil, opération, date, révision, empreinte du contenu
et chaînage SHA3-256. Les octets canoniques et un vecteur sont dans
[fixtures.json](contracts/fixtures.json). Les événements sont append-only pour
le service ; cela n'empêche pas un administrateur de base de réécrire une chaîne
complète. Le client doit conserver un checkpoint vérifié pour détecter un retour
arrière ou une divergence. Ce journal n'est ni une attestation de transparence
publique ni une preuve d'utilisation physique d'une clé après téléchargement.

Les capacités explicites sont 128 clés/compte, 256 versions historiques/clé,
16 destinataires, 32 Kio/enveloppe portable (64 Kio pour le format historique),
8 Kio/enveloppement historique et 32 éléments/page API (huit dans l’UI).
Le stockage de service natif et son journal bornent davantage une mutation à
14 Kio de JSON ; une demande trop grande est refusée avant tout envoi, sans
réduire sa sécurité. Le compagnon a les mêmes bornes persistantes.
Un million d'événements
d'audit par compte constitue la borne de ce profil : aucun événement n'est
supprimé pour masquer sa saturation. L'archivage externe/pagination des anciens
coffres et une transparence indépendante seront des évolutions de contrat.
Révoquer côté cloud ne rappelle jamais une clé déjà téléchargée ni un ciphertext
copié avant la révocation. Il n'existe pas de partage inter-comptes implicite.

## Préparation du service

```sh
source scripts/env.sh
npm ci --prefix server/cloud
npm --prefix server/cloud run build
npm --prefix server/cloud run test
cd server/cloud
npm run provision:secrets
```

Créer ensuite, hors du dépôt, la configuration du déploiement :

```text
NODE_ENV=production
PORT=un port interne
CLOUD_PUBLIC_URL=https://cloud.example
CLOUD_REGISTRATION_MODE=device-key
GEN_NODE_INSTANCE_KEY=identité unique de cette réplique
GEN_NODE_STATE_KEY_FILE=/chemin/privé/node-state.key
MONGO_CORE_HOST=127.0.0.1
MONGO_CORE_PORT=27017
MONGO_CORE_NAME=ogen_control
MONGO_CORE_USERNAME=utilisateur dédié
MONGO_CORE_PASSWORD=secret de déploiement
MONGO_CLOUD_HOST=127.0.0.1
MONGO_CLOUD_PORT=27017
MONGO_CLOUD_NAME=ogen_cloud
MONGO_CLOUD_USERNAME=utilisateur dédié
MONGO_CLOUD_PASSWORD=secret de déploiement
REDIS_SECURITY_HOST=127.0.0.1
REDIS_SECURITY_PORT=6379
REDIS_SECURITY_PASSWORD=secret de déploiement partagé
```

Ce profil v1 de déploiement emploie les paramètres publics réellement consommés
par `createDatabaseFromEnv` : `HOST`, `PORT`, `NAME`, `USERNAME`, `PASSWORD`.
Il n’existe ici ni variable `MONGO_*_URI` ni surcharge TLS par chaîne injectée.
Mongo est un replica set local, initialisé sur loopback, Redis est aussi local ;
aucun port de base n’est exposé et aucun lien DB non chiffré entre machines n’est
admis. Plusieurs processus API du même hôte peuvent partager ces dépendances.
Le driver découvre le replica set depuis `hello`, vérifié dans la fixture réelle.
Provisionner les utilisateurs avec les droits de lecture/écriture, index,
collections, transactions et change streams sur leurs seules bases dédiées ;
séparer l’opérateur d’initialisation. La perte du replica set rend le service
indisponible, sans repli en mémoire ou Mongo standalone. Ce profil mono-hôte
n’est pas une qualification HA ni un support de clusters Mongo TLS distants.

Ne pas recopier une identité d’instance entre répliques. Redis/security est déclaré
par la factory publique et obligatoire pour l’état de sécurité du framework ;
les quotas métier restent des compteurs Mongo atomiques. Les instances partagent
la base métier ; les queues cryptographiques restent locales et bornées.
Le registre gen-node garde
son admission stricte, son intégrité et ses manifestes signés ; un simple ping
ou un certificat HTTPS ne remplace pas cette admission.

`CLOUD_TRUSTED_HARDWARE_FILE`, optionnel, nomme un fichier privé 0600 de 64 Kio
maximum contenant au plus 256 `{deviceId,publicKeyDigest}` prévalidés. Les erreurs
de configuration échouent avant service utilisable. Le probe critique
`cloud-identity-storage-crypto` exige le worker et une lecture transactionnelle ;
les dépendances absentes rendent la réplique non prête.

Le frontal termine HTTPS avec un certificat approprié, expose uniquement
l'origine choisie et conserve le filtrage de transport gen-node. Aucun mode
`insecure`, redirection de session, cookie ambiant ou autorité Admin ne remplace
le bearer OGEN. Les réponses JSON finies utilisent le framing Express standard
`Content-Length`, `application/json; charset=utf-8`, `{code:200,data:...}` ; désactiver
compression/recompression et framing chunked pour le profil natif actuel.
Les requêtes JSON sont bornées à 256 Kio avant les services. Les logs du frontal
ne doivent jamais contenir le bearer, une signature complète, un corps privé ou
une enveloppe. Le bootstrap de production impose `NODE_ENV=production`, qui
masque les contenus dans les traces de réponse du framework. Un preload global
et le bootstrap déclarés dans les sources imposent aussi `hideConsoleDatas=true`
en développement ; aucun bootstrap généré n'est modifié à la main.

Le module natif Applications admet exclusivement `x-app: ogen-os-cloud-v1` avec
`Origin` égal à `CLOUD_PUBLIC_URL`. Ces deux champs publics ne constituent jamais
une authentification et ne remplacent pas les preuves et le bearer. L’OS les
transmet par `json::Job::tls_application`. Retirer Origin, élargir la liste à `*`
ou désactiver les protections du framework ne constitue pas une réparation.
Les erreurs métier utilisent `domainErrorResponse`, frontière publique code-only,
et les politiques de corps JSON sont déclarées seulement sur les méthodes qui
possèdent effectivement un corps. Readiness dépend aussi des watchers Push.

## Vérifications

Le build génère Identity, Wallet, Push et les déclarations depuis les sources, sans modifier
manuellement `gen-server.ts` ni `gen-node.d.ts`. La suite inclut les contrats
réels gen-node, le framing consommé par Rust, les signatures ML-DSA par WASM,
l'expiration, le rejeu et les comptes distincts. L'adaptateur SQLite présent
**uniquement dans les fixtures** vérifie commits, rollback et remontage sur
fichiers jetables. Le test Mongo vérifie index, options majority/snapshot, CAS,
fence et fermeture des sessions à la frontière du driver.

`tests/live/mongo.test.ts` ajoute une vraie base replica set jetable, le driver
publié, les index, une transaction majoritaire, rollback, change stream, reprise
par un second repository et une révocation concurrente. `scripts/check-native-http.cjs`
charge les véritables middlewares/contrôleurs par `Gen.init`, teste Origin/x-app,
preuve ML-DSA, rejeu, bearer, portefeuille portable et déconnexion. Son profil
standalone-observe de développement reste explicitement distinct d’une admission
de production. Ajouter en troisième argument le binaire Rust `gen-app-tool`
exerce le compagnon HTTPS avec CA dédiée, perte de réponse après commit,
reprise exacte, coffre indépendant, récupération et transfert approuvé.
Les artefacts `artifacts/cloud-v2-*.log` indiquent les preuves effectivement exécutées.
L’ingress public, l’approbation d’intégrité indépendante, les droits du compte
de déploiement et la reprise HA restent des validations du déploiement concret.
