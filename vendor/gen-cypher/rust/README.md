# Gen Cypher 7.0.0 — implémentation Rust

Ce projet est un port natif, indépendant du code JavaScript, des formats binaires publics de
Gen Cypher. Il produit et consomme les mêmes enveloppes que la version JavaScript actuelle.

La livraison 7.0.0 utilise la suite `0x0309` : **6 à 9 tours par message**,
**7 à 13 étapes par clé/tour**, selon des domaines de dérivation séparés.
Substitution, rotation/MDS, XOR, addition et Feistel/KMAC sont présents à chaque tour ;
les quatre déplacements couvrent deux tours consécutifs de chaque voie. Les
insertions supplémentaires préservent la paire substitution → rotation,
l'absence de voisins identiques et l'accompagnement des diagonales.
Chaque occurrence a ses paramètres propres. Le nombre de tours est authentifié
et calculable avant extraction IV/sel ; aucun contrôle public ne l'abaisse.

La diffusion utilise maintenant huit micro-tours Feistel/KMAC fixes sur le bloc entier.
S-box DU 4, MDS de branchement 17 et placement IV/sel sont conservés.
Ces garanties locales ne prouvent pas la résistance du chiffrement composé.
Les coûts sont variables ; les limites restent fixes, sans retirage ni repli.
Rust/WASM ne garantit pas le temps constant. Les anciennes suites, dont
`0x0308`, exigent une [migration](../VERSIONING.md#migration).
Les formats de persistance GCSL V3 et GCK3 restent inchangés.

## Compatibilité couverte

| Fonction | Format | Compatibilité JS ↔ Rust |
|---|---|---|
| Chiffrement symétrique | v3, suite `0x0309` | testée dans les deux sens |
| Fichiers authentifiés | `XGF3` v3 | testée dans les deux sens |
| Streams Node historiques | legacy v1 | testée dans les deux sens |
| Provisionnement post-quantique | révision 5, ML-KEM-768/1024 | clés et enveloppes testées dans les deux sens |
| Représentations texte | UTF-8, UTF-16LE, hex, Base64 | mêmes formes canoniques |

Le port conserve notamment le PAE little-endian, les domaines KMAC256, les ordres de
sous-clés, les longueurs, les masques, les permutations, le framing et les règles AAD du JS.

Le calendrier et les transformations appliquent la même politique de coût que
le JS : estimation des appels KMAC avant le framing, puis comptage des appels,
des octets d’entrée/sortie et des parcours réellement engagés, essais inclus.
Un dépassement produit `Error::Limit`, sans réduction des rounds. L’API Rust
reste synchrone. Les temporaires du calendrier et du pipeline sont effacés par
des gardes RAII sur les chemins de succès et d’erreur.

Le déwrapping de révision 5 vérifie aussi la liaison entre `public_key_commit` et la clé
publique obtenue depuis la clé privée destinataire validée par `ml-kem`.
La génération publique reste exclusivement aléatoire. Les limites de modèle
et de compatibilité sont détaillées dans [SECURITY_HARDENING.md](../SECURITY_HARDENING.md).

## Construire et tester

Prérequis : Rust 1.85 ou plus récent et Node.js pour les tests croisés.

```sh
# Depuis la racine du dépôt : construit le bundle CJS utilisé comme oracle.
npm test

cd rust
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release

# Micro-benchmark natif : octets, itérations, sous-clés (0..2), essais médians.
cargo run --release --example throughput -- 4096 5 0 3
```

Les quatre tests d’intégration exécutent réellement `../bin/index.cjs`. Ils vérifient :

- JS chiffre, Rust déchiffre ;
- Rust chiffre, JS déchiffre ;
- la même chose pour `XGF3` et le stream legacy ;
- les clés déterministes via un helper de test non exporté, commitments,
  encapsulations et désencapsulations ML-KEM-768/1024.

## API Rust

```rust
use gen_cypher::{GenCypher, SymmetricOptions};

let master: Vec<u8> = (1u8..=64).collect();
let subkey: Vec<u8> = (101u8..=132).collect();
let cipher = GenCypher::new(
    &master,
    &[subkey.as_slice()],
    SymmetricOptions::default(),
)?;

let envelope = cipher.encode(b"message", Some(b"tenant=42"))?;
let plaintext = cipher.decode(&envelope, Some(b"tenant=42"))?;
assert_eq!(plaintext, b"message");
# Ok::<(), gen_cypher::Error>(())
```

Pour un fichier `XGF3`, utiliser `FileCipher::encode_v3`/`decode_v3` avec des objets
`Read`/`Write`, ou les raccourcis `encode_v3_file`/`decode_file`. Le chemin historique est
disponible avec `encode_legacy_v1`/`decode_legacy_v1`.

Le provisionnement est exposé par `generate_post_quantum_key_pair`,
`wrap_symmetric_key`, `unwrap_symmetric_key` et `inspect_wrapped_key`.

## Navigateurs et PWA · WebAssembly

Le membre de workspace [`wasm/`](wasm/) compile le même cœur Rust pour
`wasm32-unknown-unknown`, avec une façade ESM typée dans le sous-chemin npm
`@ogen-technologies/gen-cypher/wasm`. Les entrées sont copiées dans des buffers
Rust effaçables et les sorties sont des `Uint8Array` indépendants. Les secrets
du registre PQ/KDF restent accessibles par handles opaques.

```sh
# Depuis la racine du dépôt, avec Node.js et un compilateur natif :
npm run setup:wasm
npm run build:package
npm run test:wasm
npm run test:wasm:types
npm run test:wasm:browser
```

Le build produit `bin/wasm/` et un manifeste d’empreintes. Le profil
`wasm-release` conserve les formats V3 et ne modifie pas la compilation Android.
La façade doit être appelée depuis le worker de calcul de l’application,
car le cœur reste synchrone. Elle couvre les messages, les fichiers XGF3 en
mémoire bornée et un sous-ensemble portable du registre ML-KEM-768/ML-DSA-65/KDF.
Voir le [guide WebAssembly / PWA](wasm/README.md) pour le chargement, la CSP,
le cache hors ligne, les limites et les fonctions exposées.

## Android

Le dossier [`android/`](android/) construit l'artefact Maven/AAR
`com.ogentechnologies:gen-cypher-android:7.0.0`. Il contient une façade Kotlin et la bibliothèque
Rust durcie pour `arm64-v8a`, `armeabi-v7a`, `x86_64` et `x86`, sans modifier le code JavaScript.

```sh
cd android
./scripts/install-toolchains.sh
./gradlew :library:assembleRelease
```

Le résultat se trouve dans `android/library/build/outputs/aar/library-release.aar`. Les méthodes
Kotlin de chiffrement sont nommées `*Blocking` afin que l'appelant les place explicitement sur un
worker. Pour React Native, conserver cet AAR comme couche native stable et ajouter un TurboModule
Codegen mince dans l'application consommatrice ; voir
[`android/INTEGRATION_REACT_NATIVE.md`](android/INTEGRATION_REACT_NATIVE.md).
Les handles PQ/KDF et les compléments natifs Quiet (imports, compositions, MAC, SAS et empreintes)
sont documentés dans [`android/PQ_API.md`](android/PQ_API.md) et
[`android/QUIET_INTEGRATION.md`](android/QUIET_INTEGRATION.md).

## CLI

```sh
cargo run --release --bin gen-cypher -- --help

# Chiffrement binaire depuis stdin ; sortie Base64.
printf 'bonjour' | cargo run --release --bin gen-cypher -- encode \
  --key-file ./master.key --cipher-format base64

# Déchiffrement d’un conteneur XGF3 en auto-détection.
cargo run --release --bin gen-cypher -- decode-file \
  --key-file ./master.key --input ./archive.xgf3 --output ./archive.bin \
  --decode-format auto
```

Le CLI accepte les clés en fichier binaire ou en hexadécimal, les sous-clés répétées dans
l’ordre du pipeline, le sel fixe, le pepper, les AAD statique/dynamique et les limites fichier.
Une clé passée en argument peut être visible dans la liste des processus : préférer
`--key-file` avec des permissions restreintes.

## Limites de sécurité

- Cette implémentation reproduit un chiffrement propriétaire pour assurer l’interopérabilité.
  Une égalité octet pour octet et des tests de propriétés ne remplacent pas une cryptanalyse
  publique ou une preuve de sécurité.
- Les clés possédées par les types Rust sont effacées au `Drop` avec `zeroize`. Cela reste un
  effort raisonnable : les copies faites par l’appelant, le système ou l’allocateur échappent à
  cette garantie.
- `inspect_wrapped_key` ne s’authentifie pas, comme l’inspecteur JS. Ne prendre aucune décision
  de sécurité à partir de ses métadonnées avant `unwrap_symmetric_key`.
- Les décodeurs streaming livrent chaque record après son authentification. Si une erreur finale
  survient (troncature, record supplémentaire, manifeste incohérent), le consommateur doit
  rejeter toute la sortie déjà reçue.
- La génération ML-KEM publique utilise exclusivement l'aléa système. Les seeds déterministes
  sont réservées aux exécutables de test.
- Android Keystore peut protéger la clé maître au repos, mais le chiffrement propriétaire exige
  nécessairement sa présence temporaire en mémoire lors de l'ouverture d'une session Rust.

Voir aussi [PORTING_REPORT.md](PORTING_REPORT.md) pour la cartographie et les constats sur le
projet JavaScript d’origine.

L’API native à handles PQ est détaillée dans [android/PQ_API.md](android/PQ_API.md). Le feature
`legacy-interop` conserve le provisionnement brut desktop/JS et est exclu de l’AAR
et du pont WebAssembly.
