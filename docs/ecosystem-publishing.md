# Publication d’applications depuis un compte Cloud

Le compagnon `gen-app-tool` publie des **paquets GAPP déjà construits et signés**.
La compilation de documents Studio typés appartient au propriétaire `gen-studio`,
puis ces mêmes commandes consomment les véritables GAPP3 signés ; le Store ne
compile pas de code source fourni par un éditeur. Sa preuve de possession
utilise une clé ML-DSA-65 existante du portefeuille du compte et le contexte
`ogen.store.publisher.proof.v1`, distinct de l’authentification Cloud et des
signatures de paquets. La clé du paquet doit correspondre à cette clé éditeur.

## Parcours explicite

Compiler `cargo build --locked --offline -p gen-app-tool` après
`source scripts/env.sh`. Fermer QEMU avant d’utiliser son image de profil.
Le mot de passe se transmet par stdin avec saisie cachée, comme dans le
[compagnon Cloud](cloud-recovery-companion.md), jamais dans argv ou l’environnement.

```text
cloud-publisher-enroll <image-fermée> <origine-cloud> <CA-cloud> <alias> <origine-store> <key-id> <version-matériau> <libellé>
cloud-publisher-grant <mêmes-arguments> <nouveau-fichier-grant-privé>
store-enroll <origine-store> <CA-store> <fichier-grant-privé>
store-review <paquet> [second-paquet-ISA]
store-validate <origine-store> <CA-store> <fichier-grant-privé> <paquet>
store-publish <origine-store> <CA-store> <fichier-grant-privé> <nouveau-journal> <set-digest-exact> <paquet> [second-paquet-ISA]
store-reconcile <origine-store> <CA-store> <fichier-grant-privé> <journal>
store-withdraw <origine-store> <CA-store> <fichier-grant-privé> <journal> <set-digest-exact>
cloud-publisher-revoke <image-fermée> <origine-cloud> <CA-cloud> <alias> <fichier-grant-privé>
```

L’enrôlement Cloud prouve la clé ; `cloud-publisher-grant` effectue également
cette preuve et écrit un grant privé exclusif0600, d’une durée maximale600s.
Le token Cloud reste dans le processus et n’est jamais exporté. Sa session
source est conservée jusqu’à expiration, au plus900s, car un logout immédiat
révoquerait le grant dérivé. Révoquer cette session ou son appareil invalide les
admissions suivantes. L’enrôlement sans grant ferme sa session temporaire.

`store-enroll` place la clé dans la file d’éditeurs du portail `/store-review/`.
Un reviewer doté de `store.publishers.manage`, connecté via l’Admin/TOTP natif,
examine compte et clé, recopie l’empreinte complète puis approuve. Il ne certifie
pas une identité légale. Une révocation ne recrée pas automatiquement une demande.
Le mot de passe et le code TOTP ne sont jamais remis au portail consommateur.

`store-review` valide localement signature, manifeste canonique et ELF de chaque
ISA. Il affiche l’ensemble exact et son `setDigest`. Un ou deux artefacts sont
autorisés, du même AppId, éditeur, version et cœur de manifeste ; deux paquets
de même ISA sont refusés. La déclaration ABI5/OGSC7 est une contrainte technique,
pas une certification d’ergonomie responsive ou de compatibilité matérielle.

`store-publish` exige ce digest exact avant I/O distante. Il crée son journal
privé durable, dépose les objets signés, puis soumet la famille à la revue humaine.
Il ne publie rien directement dans le catalogue. `store-validate` est une
vérification serveur indépendante facultative ; le dépôt revérifie déjà le paquet.
Le reviewer examine les mêmes octets, ISA et révision avant approbation/rejet.

Après une réponse perdue, conserver le journal et utiliser `store-reconcile`.
Une famille est retournée avec sa révision et son ensemble exact. Un simple dépôt
observé renvoie `publication_outcome: not_observed` : cela n’autorise pas à
resoumettre automatiquement une mutation dont le résultat est incertain.
Un retrait possède aussi son journal d’opération distinct et reste terminal.
Les fichiers existants, liens symboliques et secrets non privés sont refusés.

## Frontières et configuration serveur

Les serveurs consomment les exports publics npm de gen-node2.7.1. Le Cloud
déclare dans `GEN_NODE.http.endpoints` les producteurs exacts :

| Endpoint du contrat | Méthode et chemin | Borne |
| --- | --- | --- |
| `publisherIntrospect` | `POST /publishing/introspect` | JSON4Kio, réponse16Kio,5s |
| `publisherAdmit` | `POST /publishing/admit` | JSON4Kio, réponse16Kio,5s |

Configurer `CLOUD_STORE_PUBLIC_URL` avec l’origine HTTPS Store exacte et
`CLOUD_STORE_CALLERS` avec la liste JSON des identités physiques Store admises.
Le Store utilise `STORE_PUBLIC_URL` et `STORE_CLOUD_SERVICE_KEY` (défaut
`ogen-cloud`). Le registre propriétaire doit admettre le lien, le pool, les
identités, les signatures V2 et les politiques exactes `type:endpoint` pour ces
deux clés, méthodes et chemins. Aucune URL fournie par l’éditeur ni fallback HTTP
non signé n’est utilisé ; une dépendance absente refuse la publication.

Les routes publiques Cloud `/publishing/key/challenge`, `/key/complete`,
`/grant`, `/grants`, `/revoke` exigent la vraie session Cloud. La preuve de clé
expire après120s, n’est utilisable qu’une fois et relit la clé active du compte.
Les routes Store `/publishing/enroll`, `/validate`, `/stage`, `/submit`,
`/reconcile`, `/candidate`, `/withdraw` utilisent un bearer de délégation Store,
distinct des sessions Cloud et Admin. Les ressources métier vérifient également
le compte, la clé/version, l’audience, l’opération et la propriété de l’artefact.

Cloud conserve uniquement le digest du token et des références de session,
jamais le bearer de session source. Chaque appel interne vérifie les nonces
distribués du transport ; chaque mutation lie son admission à un operationId et
un digest immuables. L’état actif de session/appareil/compte, le grant et sa clé
sont relus et clôturés par CAS dans la transaction Cloud.

Cette transaction d’admission est le point de linéarisation. Le Store vérifie
encore son bail juste avant son écriture ; une action déjà admise peut finir
pendant15s. Ce contrat **ne promet pas une transaction atomique entre les deux
bases**, ni le rappel d’octets déjà transmis. Une révocation interdit les nouvelles
admissions et les rejeux d’admission sous un grant désormais révoqué.

Les bornes sont16 grants actifs par compte,32 références actives/récentes dans
l’index,16 résultats de liste et64 admissions distinctes par grant. L’expiration
libère l’index actif, sans effacer les tombstones de tokens. Les journaux
persistants et l’audit propriétaire restent soumis à une politique d’archivage
opérationnelle ; ce service n’invente pas une transparence externe de l’audit.

Le transport du compagnon partage le propriétaire HTTPS Cloud existant : CA
explicite, TLS1.3, aucun proxy d’environnement, redirect ou retry automatique.
La voie Store autorise au plus3Mio de requête,64Kio de réponse et127s d’échéance
de processus ; la voie Cloud conserve ses limites existantes. Secrets et corps
sensibles passent par stdin et buffers effacés, pas par les arguments de curl.

## Adaptation au futur créateur et validation

`gen_store::authoring` produit des faits vérifiés liés au projet, à sa révision,
au manifeste signé, aux artefacts et à l’ensemble soumis. Les codecs
`gen_cloud::publishing` réemploient le contrat commun sans dépendre du vérificateur
de paquet. Le Runtime ne dépend pas du codec JSON : il reconstruit lui-même le
transcript borné avant de signer. Le futur propriétaire de services raccordera
ces opérations et leurs reçus à `authoring::ports` et au broker existant ; aucune
UI ne reçoit un compilateur ou une clé privée. Le port de construction de l’adaptateur Store reste explicitement Unsupported :
le propriétaire Studio compile les documents typés et signe leurs GAPP3 avant
la soumission. Les reçus de projet lient l’id, la révision et le digest de la
source canonique, séparément de l’AppId et des digests d’artefacts.

Les preuves sont dans `artifacts/ecosystem-next/publishing-validation.json`.
Les tests natifs utilisent Mongo/Redis et le véritable runtime gen-node sur un
profil jetable standalone-observe : ils qualifient ces parcours locaux, **pas**
l’admission d’intégrité d’un déploiement de production ni son HTTPS public.
Aucun serveur réel, coffre personnel ou périphérique physique n’est modifié.
