# Store public, revue et contrats du créateur

Le Store consomme les exports publics du paquet `@ogen-technologies/gen-node`
`latest`, avec la version exacte conservée par npm dans le lockfile. Le runtime,
l'Admin embarqué et ses primitives TOTP ne sont pas modifiés dans ce dépôt.
Un contexte navigateur, un compte Cloud, une clé éditeur et une session Admin
sont des autorités distinctes.

## Paquets et sélection effective

GAPP conserve ses conteneurs v1/v2 et sa signature ML-DSA-65 existante. Le format
canonique CBOR/5 ajoute une cible signée, obligatoire pour ABI5 : ISA AArch64 ou
x86-64, surfaces compact/windowed, viewport minimum/maximum et entrées requises.
La clé11 contient `[1, EM, surfaces, minW, minH, maxW, maxH, inputs]` ; la clé10
contient les intégrations ou `null`. Les formats1–4 restent décodables sans
réinterprétation ; ils sélectionnent l'ancien exécutable AArch64 et l'adaptateur
natif480×640. Le plafond global de déclaration est1600×1200 ; le BSP et le
profil mémoire peuvent admettre une surface plus petite.

Exemple pour le futur créateur et `gen-app-tool pack` :

```json
{"abi":5,"target":{"architecture":"x86_64","surfaces":["windowed"],"viewport":{"minWidth":240,"minHeight":220,"maxWidth":1600,"maxHeight":1000},"requiredInputs":["pointer","keyboard"]}}
```

Chaque artefact conserve **un seul ELF**. Le validateur compare réellement
EM183/EM62 à la cible signée ; pages superposées, W+X et entrée hors des octets
exécutables restent refusés. Les anciens paquets ne deviennent pas compatibles
x86 par un changement d'étiquette.

Le noyau dérive la requête et le parseur du même `service::execution_target()`
issu du BSP et de son profil : ISA, ABI, surface, dimensions de contenu, entrées.
`/catalog/v1` reçoit ces sélecteurs publics, sans identifiant matériel ni compte.
La réponse reste bornée à24 éléments et64Kio. Un client ancien sans sélecteur
conserve AArch64/ABI4/compact. Le catalogue est une projection non fiable ; le
Runtime vérifie encore signature, identité et capacités effectives au chargement.

Le Store réutilise l'unique propriétaire réseau du superviseur. Internet est
requis ; la coupure Wifi ne représente pas une coupure du lien Ethernet. Son
GET HTTPS porte un contexte public explicite `Origin` et `x-app`; cela ne donne
aucun droit de publication et ne remplace ni TLS ni les contrôles des paquets.

## Projets Studio signés

GAPP3 ajoute un programme typé, borné à1Mio, au runner ELF et aux ressources
existantes ; le paquet complet reste limité à2Mio. Les octets des GAPP1/GAPP2
sont conservés. `PROJECT_ABI_VERSION=6` est un choix explicite ; les générateurs
natifs gardent `ABI_VERSION=5`. CBOR6 réutilise les champs de CBOR5, avec ses tags
d’ABI/format propres. Le BSP n’annonce ABI6 au catalogue que si son hôte de
programme est disponible ; un ancien client continue de filtrer ces publications.

Le transcript signé inclut l’entête24octets, le manifeste et les digests séparés
de l’ELF, des ressources et du programme. Le validateur Rust commun vérifie le
modèle/graphique/expressions typés et leur identité, version et permissions exactes
face au manifeste. Il retourne les métadonnées publiques du projet sous le contrat6.
Le worker Gen-Cypher vérifie indépendamment la signature et chaque digest ; aucun
second parseur de programme JavaScript n’est ajouté. La limite existante de deux
processus,2s et2048octets de sortie reste inchangée.

Les variantes ARM/x86 doivent partager l’identifiant de projet, sa révision, le
digest de sa source canonique et celui du programme. Ces faits sont dérivés des
octets signés ; ils sont conservés pour la revue et revérifiés avant approbation.
La [description du paquet](../crates/package/README.md) fixe le format et les
preuves de compatibilité historique. Le marqueur ELF n’est pas une copie d’une
application système ; son hôte admissible interprète le programme sous l’identité
et les permissions de l’application installée.

Le [propriétaire natif Studio](native-studio.md) relie le navigateur de projets,
la source chiffrée, la construction réelle et la revue locale d’installation.
Construire ne rend pas l’éditeur fiable : son empreinte et les accès demandés
sont présentés avant la confirmation explicite. Cette confiance locale ne
constitue ni une validation d’éditeur Cloud ni une approbation du Store public.

## Une version, une famille immuable

`store_release_artifacts_v2` conserve les objets vérifiés, avec unicité
AppId/version/architecture et empreinte unique. `store_release_families_v1`
regroupe un ou deux artefacts signés du même AppId, éditeur, version et cœur de
manifeste. Une seule ISA de chaque type est autorisée. La famille conserve
l'ensemble exact trié et son empreinte ; on ne peut pas ajouter un artefact à une
famille déjà soumise. Une autre construction nécessite une nouvelle version.

Le parcours éditeur utilise les routes `/publishing/stage` puis
`/publishing/submit`, avec une délégation Cloud bornée décrite ci-dessous.
Le parcours Admin de maintenance reste disponible séparément :

1. `POST /catalog/draft {package}` vérifie et conserve chaque GAPP.
2. `POST /reviews/submit {artifacts:[empreinte,…]}` fige la famille en `pending`.
3. Le reviewer examine la famille et confirme son empreinte et sa révision.
4. `POST /reviews/decide {artifact,revision,decision,reason}` approuve ou rejette.
5. `POST /catalog/withdraw {artifact}` retire toute la famille.

La décision relit et vérifie les objets exacts, vérifie l'éditeur courant, puis
compare l'état et la révision dans une mutation atomique d'un seul document.
Elle conserve son reçu et son motif dans ce document et émet l'événement d'audit
Admin. Une répétition identique retrouve le reçu ; une décision concurrente ou
obsolète reçoit un conflit. Une revalidation de la session et des rôles après le
travail cryptographique précède la mutation HTTP. Les anciennes voies de
publication directe répondent `review_required` dans la composition de production.

Le catalogue public et le téléchargement passent par cette approbation. Le
retrait est terminal ; grouper la dernière version avant de masquer le retrait
empêche de faire réapparaître silencieusement une ancienne version. Le service
revérifie approbation et éditeur après lecture de l'objet ; il efface le buffer
s'il constate une révocation. Des octets déjà remis au réseau ne sont pas rappelés.

## Portail reviewer consommateur

`/store-review/` est un document public monté par le bootstrap du module Reviews,
avec CSP liée aux empreintes des scripts/styles locaux. Ce montage ne sert
aucune API métier avant la chaîne de sécurité. Les données dynamiques passent
par `textContent` ; aucune source SVG ou HTML éditeur n'est exécutée.

Le bouton de connexion ouvre l'authentification Admin native dans un autre
onglet. Après connexion/TOTP, l'utilisateur revient au portail ; un contrôle
ponctuel au focus ou au clic récupère sa session. Aucun `returnTo` extérieur à
l'Admin ni nouveau protocole MFA n'est supposé. Le portail ne reçoit jamais le
mot de passe ou le code TOTP.

Toutes ses lectures sont des POST bornés (`/reviews/session`, `/reviews/query`,
`/reviews/detail`) pour transmettre l'Origin réellement émis par le navigateur.
Les identités publiques de contexte sont déclarées séparément dans
`GEN_ADMIN.application`, `APP_STORE_REVIEWER` et `APP_STORE_OS` ; leurs domaines
correspondent exactement à `STORE_PUBLIC_URL`. Aucun identifiant d'application
n'authentifie un reviewer.

La file des éditeurs utilise `POST /publishers/pending`,16 résultats avec
curseur, et exige `store.publishers.manage`. L’approbation demande de recopier
l’empreinte complète de la clé sélectionnée. Les métadonnées sont inertes et
les droits sont relus juste avant la mutation ; un éditeur révoqué ne réapparaît
pas automatiquement comme candidat. Aucun polling au repos n’est ajouté.

Les autres capacités explicites sont `store.reviews.read`, `.approve`, `.reject`,
`store.releases.stage`, `.withdraw` et `.migrate`. Elles sont attribuées dans
l'Admin natif. Les collections techniques, leurs états et leurs décisions sont
interdits au CRUD générique, y compris la véritable collection historique
`store_releases_0309`. Une révocation403 reste un refus de droit ; elle n'est pas
traitée comme une nouvelle tentative de connexion automatique.

## Migration reprenable

`POST /reviews/migrate {after?}` exige `.migrate` et lit au plus8 anciens
artefacts. Chaque objet est relu et revérifié ; les nouveaux index concernent de
nouvelles collections. Aucune ancienne collection ni aucun index n'est détruit.
Le résultat fournit le curseur du lot suivant, à conserver par l'opérateur.
Reprendre un lot ou redémarrer le processus retrouve les mêmes artefacts/familles
immutables. Un ancien retrait reste retiré. Une ancienne publication devient un
candidat à revoir : importer son état n'invente pas une validation humaine.
Les identités incohérentes sont signalées comme `quarantined` ; une panne de
stockage arrête le lot sans convertir les données non vérifiées.

## Publication du compte Cloud et futur créateur

Le transport Cloud→Store est implémenté. Le compagnon Rust connecte un profil
fermé au compte Cloud, prouve la possession d’une clé ML-DSA-65 existante du
portefeuille, puis obtient un grant opaque lié au compte, à la session/appareil,
à la clé et sa version, à l’origine Store exacte et aux opérations autorisées.
La preuve utilise un transcript canonique borné et un contexte de signature
spécifique ; le serveur n’accepte pas un objet contenant seulement un UID.

`store-enroll` crée un éditeur en attente dans la file du portail. Une personne
possédant le rôle Admin/TOTP approuve sa clé avant tout dépôt de paquet. Les
routes éditeur `/publishing/validate`, `/stage`, `/submit`, `/reconcile`,
`/candidate` et `/withdraw` utilisent ce grant, sans cookie Admin ni transmission
au Store du bearer Cloud. La validation humaine de chaque famille reste requise.
L’approbation d’un compte et d’une clé n’est pas une certification d’identité légale.

Le Store consomme les endpoints internes déclarés `publisherIntrospect` et
`publisherAdmit` de Cloud via les exports publics gen-node2.7.1. Le registre doit
admettre le lien, ses signatures V2, audiences et politiques exactes. Le service
Cloud revalide son propriétaire de session/appareil/compte et la clé avant chaque
admission ; il conserve un reçu lié à l’opération et au digest exact.
L’admission Cloud est le point de linéarisation. Une écriture déjà admise peut
finir pendant son bail de15s : les bases des deux serveurs ne forment pas une
transaction atomique. Après révocation, aucune nouvelle admission n’est accordée.

Les grants expirent au plus après900s et jamais après leur session source ; le
compagnon choisit600s. Chaque compte admet16 grants actifs, un index borné à32
entrées actives/récentes et64 admissions distinctes par grant. Les grants expirés
libèrent la capacité active ; leurs tombstones de token empêchent une réutilisation.
Les journaux persistants nécessitent une politique d’archivage séparée. Un délai
réseau ne prouve pas l’absence de commit : la commande `store-reconcile` consulte
la famille ou l’état de dépôt, sans relancer automatiquement une mutation incertaine.

`authoring::ports` conserve les commandes asynchrones bornées par projet,
révision et empreinte de source et les reçus par ISA/famille. L’adaptateur
`gen_store::authoring` vérifie réellement les paquets existants avant confirmation
de l’ensemble exact. Le [compagnon de publication](ecosystem-publishing.md)
permet de valider, soumettre, réconcilier et retirer ces paquets aujourd’hui.
Le propriétaire natif Studio construit les documents typés validés et signe leurs
GAPP3. Les actions `authoring_*` du compagnon demeurent soumises aux permissions et
confirmations du broker ; leur délégation Cloud ne donne aucune autorité Admin.
Le Store reçoit les véritables GAPP3 signés. Le port `build` de cet adaptateur
Store reste Unsupported, car la construction appartient au propriétaire Studio.
Aucun compilateur de code Rust/JS fourni par un document n’est simulé.

## Validation

Les tests Rust couvrent manifeste canonique/ISA/viewport, signature, legacy,
contraintes d'entrées, sélection/cursors et corrélation des reçus du créateur.
Les tests serveur couvrent famille multi-ISA immuable, objet changé, révision
obsolète, révocation et décisions concurrentes. Le script
`server/store/scripts/reviewer-browser.cjs` utilise Chromium réel pour le DOM, les vrais
headers Origin du navigateur, le parcours de lien natif et le refus après
révocation ; sa fixture d'authentification ne qualifie pas Mongo/TOTP de production.
`server/store/scripts/reviewer-native.cjs` a aussi exercé les véritables modules
Store et gen-node2.7.1, Mongo7 en replica set, Redis, inscription/enrôlement/TOTP
natifs, refus de rejeu, approbation Chromium d'une paire ARM/x86 signée et
révocation du facteur. Cette preuve utilise un profil **standalone local en
observation** ; elle ne qualifie pas l'admission du contrôle de confiance de
production ni son HTTPS public. Les rapports sont dans
`artifacts/ecosystem-next/store-*.json` et les journaux ciblés adjacents.
Les preuves additionnelles `publishing-native-http.json`,
`store-publisher-native.json` et `store-publisher-browser.json` couvrent le
parcours Cloud signé, la file d’éditeurs et son approbation avec le véritable
Admin/TOTP. Les fixtures restent distinctes d’un déploiement admis de production.
L'infrastructure jetable `scripts/eco_infra.py` appartient aux tests locaux et
ne doit jamais recevoir un volume ou un coffre utilisateur.
