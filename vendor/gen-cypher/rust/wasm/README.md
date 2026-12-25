# XGEN V3 · Rust dans un navigateur

Le sous-chemin **`@ogen-technologies/gen-cypher/wasm`** charge le moteur Rust dans
un navigateur ou un worker ES module. Il fournit une façade JavaScript typée,
un binaire WebAssembly et une initialisation explicite. Le consommateur npm
n’a besoin ni de Rust, ni de `wasm-bindgen`, ni d’un plugin WASM pour ce mode ESM.

Les dérivations, sous-clés ordonnées, S-box dynamiques, IV masqué et dispersé,
calendrier de transformations et authentifications restent ceux du cœur Rust
V3. Le package 5.0.0 utilise la suite `0x0305` (incompatible avec `0x0301`, `0x0302`, `0x0303` et `0x0304`) : messages suite `0x0305`,
fichiers `XGF3` et persistance de secrets `GCSL` V3.

## Intégration dans votre worker existant

Importer l’entrée `/wasm` **dans le worker de calcul**, puis initialiser le
module une fois. Seule l’initialisation est asynchrone ; les opérations Rust
suivantes sont synchrones. Le package ne définit pas votre protocole
`postMessage`, votre file d’attente ou votre service worker PWA.

```ts
// Code exécuté dans votre worker ES module.
import {
  initGenCypherWasm,
  GenCypherWasm,
} from '@ogen-technologies/gen-cypher/wasm';

await initGenCypherWasm();

const master = crypto.getRandomValues(new Uint8Array(32));
const subkey = crypto.getRandomValues(new Uint8Array(32));
const aad = new TextEncoder().encode('document=42|purpose=content');
let cipher: GenCypherWasm | undefined;
try {
  cipher = GenCypherWasm.createCypher(master, [subkey]);
  // La session possède ses copies. Conserver les clés séparément si les
  // données doivent être relues après fermeture du worker.
  master.fill(0);
  subkey.fill(0);
  const envelope = cipher.encode(new TextEncoder().encode('Bonjour, XGEN !'), aad);
  const plaintext = cipher.decode(envelope, aad);
  // envelope et plaintext sont des Uint8Array indépendants de la mémoire WASM.
  // Ils peuvent être transférés par votre protocole postMessage existant.
  plaintext.fill(0); // Après utilisation par votre application.
} finally {
  cipher?.destroy();
  master.fill(0);
  subkey.fill(0);
}
```

Votre création de worker conserve sa forme habituelle :

```ts
const worker = new Worker(new URL('./crypto.worker.ts', import.meta.url), {
  type: 'module',
});
```

Pour une installation statique sans bundler, importer `index.js` depuis le
répertoire publié des assets WASM. Conserver côte à côte `index.js`,
`gen_cypher_wasm.js` et `gen_cypher_wasm_bg.wasm`. L’initialisation par défaut
résout le binaire relativement à `index.js` et le charge depuis cette URL.

### URL explicite, bundler et cache hors ligne

Si le bundler déplace ou renomme les assets, fournir l’URL qu’il produit. Par
exemple, avec un bundler prenant en charge l’import d’assets `?url` :

```ts
import { initGenCypherWasm } from '@ogen-technologies/gen-cypher/wasm';
import wasmUrl from '@ogen-technologies/gen-cypher/wasm/gen_cypher_wasm_bg.wasm?url';

await initGenCypherWasm({ moduleOrPath: wasmUrl });
```

L’option accepte aussi une `Response`, des octets, un `WebAssembly.Module`
précompilé ou une promesse de ces valeurs. Un module compilé peut être envoyé
par structured clone à plusieurs workers ; chacun obtient sa propre instance,
sa mémoire et ses secrets. Un handle de secret ne se partage pas entre workers.

Les appels d’initialisation concurrents partagent la même promesse. Après le
choix d’une source, demander explicitement une autre source provoque
`E_INIT_CONFLICT` ; recharger une autre édition nécessite un nouveau worker.
Les erreurs de transport restent des erreurs de chargement JavaScript et
peuvent être retentées. Aucun moteur JavaScript de secours n’est sélectionné.

Pour une PWA, mettre en cache dans votre service worker **l’ensemble des assets
JavaScript et WASM issus du même build**, avec votre stratégie de mise à jour
atomique. Les fichiers n’ont aucune dépendance envers un CDN. Le manifeste
`@ogen-technologies/gen-cypher/wasm/manifest.json` contient versions, outils et
empreintes SHA-256 pour vérifier la livraison ; il ne constitue pas une
signature et n’est pas vérifié automatiquement par le chargeur navigateur.

## API et cycle de vie

| Besoin | Entrée |
|---|---|
| Charger et vérifier ABI `3` / suite `0x0305` | `initGenCypherWasm()` |
| Ouvrir une session avec clé maître et sous-clés brutes | `GenCypherWasm.createCypher(master, subkeys, options)` |
| Chiffrer / authentifier puis déchiffrer des octets | `cipher.encode(plaintext, aad?)` / `cipher.decode(envelope, aad?)` |
| Chiffrer / déchiffrer un fichier XGF3 en mémoire | `cipher.encodeFile(bytes, options?)` / `cipher.decodeFile(bytes, options?)` |
| Gérer des secrets par handles Rust opaques | `new GenCypherVaultWasm()` |
| Fermer une session ou un registre | `destroy()` ; idempotent |

La clé maître et chaque sous-clé font 32 ou 64 octets. Leur ordre et les options
`{ salt?, pepper?, aadStatic? }` sont identiques au contrat V3 existant. Un sel
explicite fait 32 octets. L’AAD de message se fournit à chaque opération.
Les entrées et sorties publiques sont des `Uint8Array` ; pour le texte, employer
`TextEncoder` / `TextDecoder`. Aucun encodage Base64 implicite n’est ajouté.

La façade copie les entrées vers des allocations Rust effaçables ; elle ne
modifie pas les tableaux de l’appelant, y compris les `Buffer` Node. Les
résultats sont recopiés dans de nouveaux tableaux JavaScript avant effacement
des buffers Rust correspondants. Les entrées détachées ou reposant sur un
`SharedArrayBuffer` sont refusées. L’appelant reste responsable de ses propres
copies et de l’effacement du clair après utilisation.

Utiliser `destroy()` dans un `finally`. La fermeture efface les secrets
possédés par les objets Rust et invalide la façade ; un appel ultérieur échoue
avec `E_CLOSED`. Le ramasse-miettes n’est pas un calendrier de destruction.

### Fichiers XGF3

```ts
// Dans une session ouverte, à l’intérieur du worker :
const input = new Uint8Array(await file.arrayBuffer());
try {
  const encrypted = cipher.encodeFile(input, { aad, chunkSize: 2 * 1024 });
  const restored = cipher.decodeFile(encrypted, {
    aad,
    maxOutputBytes: 16 * 1024 * 1024,
  });
  // Utiliser restored, puis l’effacer quand il n’est plus nécessaire.
  restored.fill(0);
} finally {
  input.fill(0);
}
```

Ce pont expose un traitement **en mémoire**, avec limites d’entrée et de sortie.
Il ne fournit pas encore d’adaptateur `ReadableStream` / `WritableStream` ni de
progression intermédiaire. Le déchiffrement ne retourne aucun clair avant la
validation complète du manifeste, des records et de la fin de fichier. Un
échec tardif efface la sortie temporaire. Seul XGF3 est accepté ; aucun essai
de décodage dans un conteneur historique n’est effectué.

### Secrets conservés dans le registre Rust

`GenCypherVaultWasm` réutilise le registre natif portable. Les clés privées,
secrets partagés et sorties KDF ne sont pas exportés par cette API. Ses handles
sont des `bigint`, locaux à un registre et à une instance WASM ; ne pas les
convertir en `number`, les sérialiser en JSON ou les conserver pour une autre
session. `destroyHandle(handle)` efface un secret sans fermer le registre.

| Fonctions exposées | Contrat |
|---|---|
| `generate`, `publicKey`, `encapsulate`, `decapsulate` | ML-KEM-768 ; secret partagé sous handle |
| `generate`, `publicKey`, `sign`, `verify` | ML-DSA-65 pure avec contexte explicite optionnel |
| `hkdfSha3_512`, `kmac256`, `blake3DeriveKey` | 1 à 16 handles ordonnés ; domaines fournis par l’appelant |
| `importSecret`, `importRecoveryKey`, `bindUsage` | Imports et restrictions d’usage du registre natif |
| `openCipher` | Maître `XgenK512` de 64 octets, **sans sous-clés supplémentaires**, conformément au registre natif |
| `seal`, `unseal` | Blobs GCSL V3, usage et AAD vérifiés ; clé de scellement requise séparément |
| `macTag`, `verifyMac` | KMAC256 avec clé d’usage MAC/SAS |

Une session ouverte par `openCipher` possède sa clé indépendamment du registre :
fermer le registre ou le handle source ne ferme pas la session. Fermer les deux.
Pour la configuration multi-sous-clés complète, utiliser `createCypher`.
Les helpers applicatifs Quiet, le provisionnement historique à secrets bruts
et ML-KEM-1024 ne sont pas exposés par cette façade.

Exemple de génération entièrement dans Rust après initialisation :

```ts
import { GenCypherVaultWasm, MaterialUsage } from '@ogen-technologies/gen-cypher/wasm';

const vault = new GenCypherVaultWasm();
try {
  const key = vault.generate(MaterialUsage.XgenK512);
  const session = vault.openCipher(key);
  try {
    const envelope = session.encode(new TextEncoder().encode('secret'));
    // Transmettre ou stocker envelope avec votre protocole.
  } finally { session.destroy(); }
} finally { vault.destroy(); }
```

Cet exemple éphémère ne permet pas la relecture après fermeture. Pour une
persistance, `seal` / `unseal` exigent une stratégie de conservation de la clé
de scellement propre à l’application. Aucune intégration Keystore Android ou
stockage navigateur n’est créée. ML-KEM établit un secret partagé ; la
vérification de l’identité et le contrôle du rejeu restent des fonctions de
votre protocole, même si ML-DSA est disponible comme primitive.

## Limites et environnement de sécurité

| Limite du pont | Valeur |
|---|---|
| Entrée d’une opération message | 16 Mio |
| Pepper, AAD statique, AAD de message et contexte KDF | 64 Kio par champ |
| Clair fichier / enveloppe fichier | 16 Mio / 32 Mio |
| AAD fichier | 60 Kio |
| Fragment fichier par défaut / maximum | 2 Kio / 2 Mio |
| Registre de secrets | 256 handles, 16 Kio de secrets |
| Mémoire linéaire de l’instance WASM | maximum 256 Mio, privée, sans threads |

Les plafonds d’entrée **ne sont pas des tailles garanties chiffrables**. Les
budgets CPU et calendrier du cœur Rust s’appliquent aussi et peuvent refuser
des messages ou fragments bien plus petits, selon les sous-clés et le profil.
Un `E_LIMIT` ne réduit jamais les rounds ou les contrôles. Employer le format
fichier et ajuster `chunkSize` au profil mesuré sur les appareils cibles.
Le plafond WASM ne couvre pas les copies JavaScript ni la mémoire du navigateur.

Le chargement demande WebAssembly, les workers ES modules, `BigInt` pour le
registre, **Web Crypto `crypto.getRandomValues` et un contexte sécurisé**.
Déployer en HTTPS ; localhost est utilisable pour le développement. Les trois
versions transitives de `getrandom` activent explicitement leur backend Web
Crypto. L’absence ou l’échec de l’aléa bloque l’opération, sans PRNG de secours.

Servir le binaire avec `Content-Type: application/wasm`. Pour une CSP, autoriser
le chargement local des modules et l’exécution de WebAssembly, par exemple :

```http
Content-Security-Policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; connect-src 'self'
```

Adapter cette politique aux ressources de votre PWA. Le module ne requiert ni
`'unsafe-eval'` général, ni WASI, ni mémoire partagée, ni isolation COOP/COEP.
Les assets doivent être servis depuis une origine autorisée ; privilégier
les assets de l’application.

Un appel synchrone en cours ne traite pas de message d’annulation. Pour un
arrêt immédiat, l’application peut terminer le worker puis en créer un autre ;
elle perd alors ses sessions. Un trap WASM/panic invalide toute la façade avec
`E_WASM_FAILED` : terminer ce worker et ne pas réutiliser ses objets. Ce chemin
peut contourner les destructeurs Rust et ne garantit donc pas leur effacement.

La séparation des handles évite les exports accidentels de secrets ; WebAssembly
et le worker ne sont pas une enclave contre du JavaScript malveillant de même
origine. La compilation ne confère pas de garantie constant-time au pipeline
XGEN. Les buffers JS, les instantanés du processus et les copies système ne
sont pas couverts par `zeroize`.

Les erreurs cryptographiques sont des `Error` avec `name: 'GenCypherError'`
et un `code` stable. Les types exposent la liste : notamment `E_AUTHENTICATION`,
`E_LIMIT`, `E_INVALID_ARGUMENT`, `E_HANDLE_USAGE`, `E_HANDLE_CLOSED`, `E_RANDOM`
et les erreurs de cycle de vie. Ne jamais restituer un résultat partiel après
une erreur ; traiter une erreur de chargement avant d’ouvrir les sessions.

## Compilation et distribution du package

Depuis la racine du dépôt, avec Node.js 24 et un compilateur natif disponible
(par exemple `cc` sous Linux, les Command Line Tools sous macOS ou MSVC sous Windows) :

```sh
npm install
npm run setup:wasm       # Installe Rustup si nécessaire, Rust, la cible WASM et wasm-bindgen.
npm run build:package    # Sorties JavaScript existantes + Rust/WASM.
npm run check:package    # Exports présents, versions et empreintes cohérentes.
npm run test:wasm        # Vecteurs V3 et interopérabilité JS/Rust réelle.
npm run test:wasm:types
npm run test:wasm:toolchain
npm run test:wasm:browser # Chromium local ; variable XGEN_CHROMIUM si nécessaire.
npm pack --dry-run
```

Pour reconstruire uniquement le pont : `npm run build:wasm`. Le build JavaScript
historique reste disponible avec `npm run build`. `prepublishOnly` produit le
package complet et `prepack` refuse des assets WASM manquants ou obsolètes.
Une installation du package publié ne compile rien.

`setup:wasm` conserve les outils dans **`.build-tools/wasm/` à la racine du dépôt**,
un dossier ignoré par Git et absent du package publié. Ce chemin persiste après
le nettoyage de `/tmp` et ne demande aucune modification du `PATH` du terminal.
Les scripts résolvent les exécutables directement dans cette installation.
La préparation est sans téléchargement lorsque les outils attendus sont déjà
installés ; elle est à refaire sur un nouveau clone ou après suppression de
`.build-tools/`. La première installation peut prendre plusieurs minutes.

Pour utiliser une installation gérée ailleurs, fournir `CARGO_HOME` et
`RUSTUP_HOME` à la préparation **et** à la compilation. Une variable omise
prend le chemin local au projet. Le téléchargement initial de Rustup utilise
un installeur officiel versionné, dont l’empreinte SHA-256 est vérifiée avant
exécution, sans modification des profils shell. L’installation automatique
couvre GNU Linux, macOS et Windows sur x64/arm64 ; sur un autre hôte, fournir
une installation Rustup existante via ces variables.

Si une publication signale un outil manquant (`wasm-bindgen`, `cargo`, `rustup`),
exécuter **`npm run setup:wasm`**, puis relancer `npm run publish-private`.
`prebuild:package` vérifie les outils avant la compilation JavaScript, et
`npm run check:wasm:toolchain` permet de faire ce diagnostic seul. La préparation
ne lance aucune publication.

Les versions de Rustup, de Rust, de `wasm-bindgen` et la cible sont épinglées dans
[`toolchain.json`](toolchain.json) ; les dépendances sont verrouillées par le
`Cargo.lock` du workspace. Le profil `wasm-release` ne
modifie pas le profil Android. Les fichiers produits sont dans `bin/wasm/` :

```text
index.js                      Façade publique et gestion du cycle de vie
index.d.ts                    Contrat TypeScript public
gen_cypher_wasm.js             Glue ESM générée par wasm-bindgen
gen_cypher_wasm.d.ts           Types internes générés
gen_cypher_wasm_bg.wasm        Moteur compilé
gen_cypher_wasm_bg.wasm.d.ts    Types internes du binaire
manifest.json                 Versions, plafond mémoire et empreintes
```

Les types générés et la glue sont internes ; importer l’entrée publique `/wasm`.
Le build compile avec `--locked`, contrôle les versions npm/Rust, l’absence
de WASI et de mémoire importée/partagée, ainsi que le plafond mémoire effectif
dans le binaire. Il refuse aussi un changement de sources pendant la compilation.
Le manifeste permet de relier les artefacts aux sources exactes du build ;
il ne prétend pas établir une reproductibilité bit à bit entre systèmes.

```mermaid
flowchart LR
  PWA[PWA] --> Worker[Worker de calcul existant]
  Worker --> API[Façade ESM /wasm]
  API --> Bridge[wasm-bindgen · Rust]
  Bridge --> Core[Cœur Gen Cypher V3]
  Core --> RNG[Web Crypto CSPRNG]
```

Références de construction : [déploiement ESM wasm-bindgen](https://wasm-bindgen.github.io/wasm-bindgen/reference/deployment.html),
[getrandom et Web Crypto](https://docs.rs/getrandom/0.3.4/getrandom/#webassembly-support),
[installeurs archivés Rustup](https://rust-lang.github.io/rustup/installation/other.html#manual-installation).
Le contrat de chiffrement demeure celui du [moteur Rust](../README.md) et du
[versioning V3](../../VERSIONING.md).

## Migration vers la suite 0x0305

La façade `/wasm` conserve ses méthodes et l’ABI `3`. `suiteId` vaut désormais
`773` (`0x0305`). Le module Rust réutilise la rotation/MDS, le shuffle à réseau
bitonique, les deux diagonales obligatoires dans chaque voie/tour et le découpage IV/sel du
moteur natif. Chaque voie/tour contient douze étapes couvrant les neuf familles,
sans deux familles identiques à la suite, même entre voies, tours et blocs.
Aucune réimplémentation n’est exécutée dans le worker. Shuffle et
diagonales ont un parcours mémoire indépendant de leurs commandes secrètes ;
cela ne garantit pas le temps constant du chiffrement entier.
Le fragment fichier par défaut passe à 2 Kio, sous réserve du budget des voies.
Mettre à jour ensemble façade ESM, glue, binaire WASM et manifeste, y compris
les caches PWA. Un worker et un chargeur de suites différentes ne doivent pas être
assemblés. Les anciennes enveloppes et les fichiers XGF3 de suites `0x0301`, `0x0302`, `0x0303` et `0x0304`
nécessitent l’ancien moteur pour la migration ; aucun fallback n’est activé.
Voir le [contrat de version](../../VERSIONING.md#migration).
