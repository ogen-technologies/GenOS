# Serveur G-Store

Service distinct de l’OS, avec le runtime publié `@ogen-technologies/gen-node` 2.7.1 et Gen-Cypher **7.0.0 WASM, suite 0x0309**. Les manifestes npm suivent `latest` selon la convention du projet ; `package-lock.json` fixe exactement la résolution reproductible. Node 26.13.0 est disponible dans l’outillage local. Aucune session utilisateur du téléphone ni clé de son profil n’est envoyée au serveur.

## Installation et génération

```sh
source scripts/env.sh
cargo build --locked --offline -p gen-app-tool
cargo build --locked --offline --release --target aarch64-unknown-none-softfloat --target-dir target/user -p gen-user-counter
npm --prefix server/store ci --userconfig "$PWD/.npmrc"
npm run store:build
npm run store:test
```

Le `.npmrc` privé doit être présent pour la première installation ; il reste ignoré par Git. Le serveur est un consommateur npm autonome, pas un workspace avec dépendances remontées. `scripts/generate.cjs` appelle l'autogénérateur officiel et vérifie six modules applicatifs, deux bases et Redis. `gen-server.ts` et `gen-node.d.ts` sont générés : ne pas les modifier. Les contrôleurs sont dans `_controllers`, la logique métier dans les services adjacents, les invariants dans les entités, les opérations Mongo spécifiques dans le repository. La compilation conserve les imports npm nus.

## Configuration privée

Depuis `server/store`, `node scripts/init-secrets.cjs` crée sans écrasement quatre fichiers 0600 dans `.private` : `store.key`, `node-state.key`, `admin-setup.token`, `admin-mfa-enrollment.token`. Le premier est la racine Gen-Cypher de chiffrement des artefacts ; les autres appartiennent au contrôle de confiance et à l'authentification Gen-Node. Les sauvegarder séparément des objets chiffrés et de Mongo. Le script n'en affiche pas le contenu.

Configurer ces variables via le gestionnaire de services ou un environnement privé, sans les committer :

| Variables | Valeur attendue |
| --- | --- |
| `NODE_ENV`, `PORT` | `production`, port interne (par exemple 8080) |
| `OGEN_CONTRACT_VALIDATOR` | Chemin absolu du binaire hôte `gen-app-tool`, obligatoire en production |
| `STORE_PUBLIC_URL` | Origine HTTPS exacte, sans chemin, identifiants ou query |
| `STORE_CLOUD_SERVICE_KEY` | Pool Cloud admis du registre (défaut `ogen-cloud`), avec endpoints internes publishing |
| `GEN_NODE_INSTANCE_KEY` | Identifiant stable, unique pour cette instance |
| `STORE_KEY_FILE`, `STORE_OBJECTS_DIR` | Racine Gen-Cypher 64 octets et répertoire privé des artefacts |
| `GEN_NODE_STATE_KEY_FILE` | Chemin vers `.private/node-state.key` |
| `GEN_ADMIN_SETUP_TOKEN_FILE` | Chemin vers `.private/admin-setup.token` |
| `GEN_ADMIN_MFA_ENROLLMENT_TOKEN_FILE` | Chemin vers `.private/admin-mfa-enrollment.token` |
| `MONGO_CORE_HOST/PORT/NAME/USERNAME/PASSWORD` | Base de contrôle Gen-Node, par exemple `ogen_control` |
| `MONGO_STORE_HOST/PORT/NAME/USERNAME/PASSWORD` | Base catalogue/éditeurs, par exemple `ogen_store` |
| `REDIS_SECURITY_HOST/PORT/PASSWORD` | Redis privé authentifié pour les nonces et limites de tentative |

Les comptes Mongo doivent s'authentifier dans `admin`, contrat du pilote publié. Donner à chacun des droits sur sa propre base, pas un compte root de production. Mongo et Redis doivent être sur un réseau privé de confiance ; le profil de test ne constitue pas une configuration de déploiement distante. Les modules internes utilisent la base `gen_core`, les collections métier la base `store`.

Après configuration, `npm start` depuis `server/store` démarre le serveur. La bibliothèque publiée écoute le port HTTP sur les interfaces disponibles : ce port doit être accessible uniquement au proxy TLS placé sur le même hôte/réseau de confiance. La configuration fait confiance aux en-têtes de proxy uniquement depuis la boucle locale. L'origine déclarée doit correspondre au certificat et à l'origine vue dans le navigateur. Pour le client OS actuel, fournir une chaîne ECDSA P-256 validable avec sa CA embarquée ; il n'accepte pas toute chaîne TLS arbitraire.

## Premier démarrage et administration

Ouvrir `/_gen-admin` via le proxy HTTPS. Utiliser le parcours natif de première inscription avec le jeton de setup, puis l'enrôlement TOTP requis avec le jeton d'enrôlement. Les sessions ont une durée de huit heures, un cookie SameSite strict et une liaison à l'agent utilisateur. Aucun jeton administrateur n'est embarqué dans le client OS.

En production, le code doit être approuvé dans l'interface native d'architecture/intégrité du nœud. **Avant cette approbation, `/_gen-node/live` répond 200, `/_gen-node/ready` répond 503 et le catalogue reste fermé.** Ne pas désactiver l'intégrité, les baux ou les nonces distribués pour obtenir artificiellement un état prêt. Chaque nouvelle mesure de code requiert le processus d'approbation prévu par Gen-Node. L'approbation du code du serveur est indépendante de celle d'un éditeur d'applications.

Attribuer explicitement `store.publishers.manage`, `store.releases.stage` et les capacités `store.reviews.read/approve/reject` aux administrateurs concernés. Le portail consommateur se trouve à `/store-review/` et utilise le login/TOTP natif dans un autre onglet. Les contrôleurs exigent les preuves Admin réelles du framework ; les services métier exigent en plus une autorité non sérialisable liée à la capacité. Un champ `actor`, un UID ou un objet transmis par RPC ne constitue jamais cette preuve. Les collections sensibles ne sont pas éditables via le CRUD générique Admin.

| Route | Contrat |
| --- | --- |
| `GET /catalog/v1?after=<AppId hex>` | Anonyme après admission du serveur, page de 24 dernières versions approuvées |
| `GET /catalog/artifact?artifact=<SHA3 hex>` | Paquet public signé ; vérifie l'approbation éditeur avant et après déchiffrement |
| `POST /publishers/pending` | Admin `store.publishers.manage`, liste bornée à16 éditeurs en attente avec curseur |
| `POST /publishers/approve` | Admin `store.publishers.manage`, JSON `{publicKey, label}` ; clé ML-DSA-65 publique en base64 |
| `POST /publishers/revoke` | Même capacité, JSON `{fingerprint}` |
| `POST /catalog/draft` | Admin `store.releases.stage`, JSON `{package}` ; GAPP signé en base64 canonique |
| `POST /reviews/submit` | Même capacité, JSON `{artifacts:[…]}` ; famille immuable de 1–2 ISA |
| `POST /reviews/decide` | Admin `store.reviews.approve` ou `.reject`, confirmation exacte artefact/révision |

Les requêtes Admin utilisent le cookie de session, l'origine et les protections de requête du framework. Le paquet est revérifié côté serveur. Une même version est immuable ; un doublon identique est idempotent. La révocation masque les publications de l'éditeur sans supprimer les objets. Le téléphone conserve son propre choix de confiance et ses propres permissions ; aucune autorisation du serveur ne lui accorde automatiquement caméra, micro ou données.

La [préparation de l’écosystème mobile/PC](../../docs/ecosystem-store.md) conserve
un artefact distinct par ISA, une famille immuable, une revue humaine et un retrait
terminal. Le compte Cloud peut désormais prouver sa clé et recevoir une délégation
courte à présenter aux routes `/publishing/*`, sans recevoir les droits Admin.
La [publication depuis le compagnon](../../docs/ecosystem-publishing.md) décrit
le parcours exécutable, la configuration du lien Cloud, les limites de révocation
et la réconciliation après réponse perdue. Les anciens endpoints de publication
directe restent refusés par `review_required`. L’hébergement fenêtré ne rend pas
un paquet AArch64 exécutable sur un PC x86.

## Chiffrement et charge

La génération est définie dans `src/services/crypto/profile.ts` : version, suite, domaine AAD/HKDF, suffixe du répertoire et collection. Le worker vérifie version et suite du moteur publié avant d’accepter une opération. Les objets vont dans `STORE_OBJECTS_DIR/suite-0309` (défaut `.private/objects/suite-0309`) et les artefacts dans `store_release_artifacts_v2`, les familles/revues dans `store_release_families_v1`. L’ancienne collection `store_releases_0309` reste en lecture pour la migration explicite. Les objets et publications de l’ancienne génération sont conservés séparément, sans migration ni déchiffrement de secours. Les identités éditeur et le contrôle Gen-Node restent inchangés.

Les artefacts sont stockés sous XGF3, avec clé dérivée dans le coffre Gen-Cypher et AAD liée à leur empreinte. Écriture dans un fichier exclusif, `fsync`, lien immuable puis `fsync` du répertoire précèdent la publication Mongo. Une panne DB peut laisser un objet sans référence ; elle ne crée pas de référence vers un objet incomplet. Les lectures bornent la taille et refusent les liens symboliques. Mongo conserve les métadonnées publiques, pas les clés de déchiffrement.

La crypto s'exécute dans un worker dédié, deux opérations en attente au maximum, échéance de 120 secondes et limites de mémoire. Un dépassement arrête le worker et provoque un refus ; il n'existe pas de chiffrement de remplacement. Les paquets sont limités à 2 Mio, le JSON entrant à 3 Mio. La capacité actuelle est celle d'un prototype : mesurer la charge avant exposition publique et ajouter les limites du proxy. Il n'existe pas encore de collecte automatique des artefacts orphelins, de rotation de clé en ligne ou de réplication transactionnelle entre Mongo et le stockage objet.

## Tests et limites vérifiées

Les tests Node vérifient les contrats d'authentification, les preuves d'autorité non forgeables, les clés privées serveur mal protégées, et un vrai paquet signé par Rust puis vérifié/chiffré/déchiffré par le WASM npm. Construire préalablement `gen-app-tool` et `gen-user-counter` selon [le guide applications](../../docs/applications.md).

Depuis la racine, `python3 scripts/smoke_backend.py` démarre un Mongo, un Redis et ce serveur dans un réseau Docker interne jetable, sans port publié. Il ne télécharge aucune image et supprime uniquement ses propres conteneurs. Il vérifie le démarrage réel, le blocage de production avant approbation, les écritures anonymes refusées et l'accès au parcours Admin. Il utilise les images locales `mongo:7.0.32`, `redis:7.4.10-alpine` et l'environnement de processus de `mongo:8.0.34` avec Node local. `GEN_TEST_MONGO_IMAGE` permet de sélectionner une autre image locale compatible.

Mongo 8 présent sur cette machine refuse son noyau Linux 7.0.0 ; l'incompatibilité est décrite dans les [notes officielles MongoDB](https://www.mongodb.com/docs/v8.0/release-notes/8.0/). La fixture 7.x ne modifie pas le noyau ni les bases existantes. Le parcours natif local navigateur d’inscription/TOTP, approbation d’éditeur et famille signée est vérifié dans `artifacts/ecosystem-next/store-publisher-native.json`. Ce profil standalone-observe ne qualifie ni l’admission d’intégrité du contrôle de confiance ni l’HTTPS public du déploiement cible. Le test HTTPS `scripts/smoke_store.py` couvre séparément le parcours complet du téléphone avec un serveur de fixture et le vrai chiffrement.

## Validation canonique partagée avec OGEN

Construire `gen-app-tool` sur l’hôte du serveur et définir
`OGEN_CONTRACT_VALIDATOR=/chemin/absolu/gen-app-tool` en production. La sonde
critique vérifie `contract-version` au démarrage et pendant la disponibilité.
Le processus doit être fourni par l’administrateur, exécutable et non modifiable
par les éditeurs. Pour le développement local, le chemin par défaut est
`../../target/debug/gen-app-tool` depuis `server/store`.

Après vérification cryptographique, `validate-manifest` valide exactement les
octets signés avec `gen-package`/`gen-app-contract`, y compris le profil SVG.
Les limites sont 4 Kio entrants, 2 Kio sortants, deux processus concurrents et
une échéance de deux secondes. Les sous-processus sont arrêtés à la fermeture.
Aucun XML n’est interprété par un navigateur. Les schémas complets restent dans
le paquet ; les réponses du catalogue sont bornées à 64 Kio UTF-8 avec curseur
reprenable, même pour des textes multioctets. Les ABI2–6 et CBOR1–6 restent
reconnus selon leurs contrats ; les formats inconnus sont refusés.

## Programmes Studio et validateur6

Le Store accepte les GAPP3 Studio signés ABI6 en plus des anciens conteneurs.
Le validateur hôte doit répondre `ogen-contract:6`, puis `ogen-package-valid:6`
avec les métadonnées de projet JSON ou `null` pour un ancien paquet. Un binaire5
est refusé à la disponibilité ; il ne peut pas ignorer silencieusement le programme.
Les lecteurs de catalogue doivent demander explicitement `sceneAbi=6` depuis un
hôte compatible. La revue compare la même source de projet sur les deux ISA et
ne modifie ni l’approbation humaine ni les délégations Cloud.
Voir [le contrat GAPP3](../../crates/package/README.md) pour les limites/signatures.

## Publication des versions système

Le module `system` publie les images OS dans une collection et un magasin
d’objets séparés des applications. Il exige des capacités Admin dédiées et le
vérificateur Rust partagé `gen-update-tool`. Il n’a aucun accès aux appareils USB,
aux calibrations ou aux preuves privées du Device Lab.

La configuration de confiance, les routes, la promotion entre canaux et les
limites de la référence OTA sont décrites dans
[Versions système](../../docs/system-releases.md). Sans racine épinglée et
validateur configurés, la publication système est refusée ; le catalogue
applicatif conserve son fonctionnement actuel.
