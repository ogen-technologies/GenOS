# Gen Cypher Android V3 · 5.0.0

Ce sous-projet produit un AAR autonome utilisable depuis une application Android Kotlin/Java et
comme cœur natif d'un module React Native. Les primitives de l'AAR s'exécutent exclusivement dans
le cœur Rust ; Kotlin expose l'API et gère le cycle de vie.

Les numéros ont des rôles distincts :

- artefact Android et API JNI : **5.0.0 / ABI 3**, extension PQ **3** ;
- enveloppe symétrique interopérable : **v3**, suite `0x0305` ;
- conteneur fichier authentifié : **XGF3 v3**.

XGEN v3 est appliqué au format authentifié : version `0x03`, suite `0x0305` et domaines `xgen:v3`.
JavaScript et Rust partagent ce nouveau contrat. Les chiffrés produits avant cette migration
nécessitent l'ancienne implémentation pour être déchiffrés, puis rechiffrés en v3.

La nouvelle API à handles ML-KEM-768 / ML-DSA-65, les dérivations et la persistance native sont
documentées dans [PQ_API.md](PQ_API.md), avec exemples Kotlin et encodages exacts.
Les imports ECDH/KDF, compositions avec transcript/en-têtes, HKDF à sel opaque et sortie double,
MAC, SAS et empreintes Quiet de la version 5.0.0 sont détaillés dans
[QUIET_INTEGRATION.md](QUIET_INTEGRATION.md).

## Architecture

```text
App Android / adaptateur TurboModule
               │ API Kotlin (ByteArray / fichiers privés)
               ▼
      gen-cypher-android:5.0.0 (AAR)
               │ JNI ABI 3, handles opaques
               ▼
       libgen_cypher_android_v3.so
               │ dépendance Rust locale
               ▼
          gen-cypher 5.0.0 core
```

Le registre natif conserve au maximum 128 sessions et emploie des identifiants aléatoires, jamais
des pointeurs. Une opération déjà commencée peut finir pendant un `close()` concurrent ; tout appel
suivant échoue avec `SESSION_CLOSED`. Les erreurs JNI sont volontairement réduites à des codes
stables sans chemin, donnée ou secret.

## Chaîne de compilation verrouillée

- Rust 1.98.0 épinglé par `rust-toolchain.toml` (`rust-version = 1.85` reste le minimum du cœur) ;
- JDK 17 ;
- Gradle 9.5.1, archive contrôlée par SHA-256 dans le wrapper ;
- Android Gradle Plugin 9.3.2 et `compileSdk = 37` ;
- NDK stable r29 (`29.0.14206865`) ;
- API Android minimale 24 ;
- quatre ABI : `arm64-v8a`, `armeabi-v7a`, `x86_64`, `x86`.

Le build appelle directement les wrappers Clang officiels du NDK. Il n'installe ni `cargo-ndk` ni
outil de cross-compilation tiers. Cargo reçoit `--locked`. Chaque ELF est ensuite contrôlé pour
RELRO, BIND_NOW, pile non exécutable, absence de text relocations, alignement 16 Kio de chaque
segment chargeable et présence de toute l'API JNI v3.

### Préparer la machine

`ANDROID_HOME` (ou `ANDROID_SDK_ROOT`) doit désigner le SDK Android. Le script suivant installe les
quatre cibles Rust puis demande au SDK Manager les versions épinglées :

```sh
./scripts/install-toolchains.sh
```

L'acceptation de la licence Android reste une action explicite de l'utilisateur/CI. Aucun secret
de signature Android n'est nécessaire pour construire une bibliothèque AAR.

### Construire et publier localement

Depuis la racine du dépôt :

```sh
npm run build:aar
```

Le script produit `rust/android/library/build/outputs/aar/library-release.aar` avec les quatre ABI
par défaut et la vérification stricte des dépendances. Il respecte les variables d'environnement
définies, détecte les installations usuelles de Rust/Android et réutilise, s'ils existent, les
caches isolés `/tmp/gen-cypher-*` préparés sur cette machine. Les prérequis doivent être installés ;
ce raccourci ne les installe pas. Les options Gradle peuvent être ajoutées après `--`.

Pour les contrôles et la livraison complète, depuis `rust/android` :

```sh
./gradlew --no-daemon --dependency-verification=strict :library:assembleRelease :library:lintRelease
./gradlew --no-daemon --dependency-verification=strict :library:generatePomFileForReleasePublication :library:sourceReleaseJar
python3 scripts/package-release.py
sha256sum library/build/outputs/aar/library-release.aar

# Publication Maven locale, préférable à un simple fichier AAR car le POM conserve les dépendances.
./gradlew --no-daemon :library:publishReleasePublicationToMavenLocal
```

Coordonnées :

```kotlin
dependencies {
    implementation("com.ogentechnologies:gen-cypher-android:5.0.0")
}
```

Pour un APK/AAB de production uniquement 64 bits, le projet appelant peut filtrer
`arm64-v8a` et `x86_64`. L'AAR complet conserve les quatre ABI afin de rester consommable par des
appareils historiques et les deux familles d'émulateurs.

## Utilisation Android

Tous les appels `*Blocking` doivent être exécutés sur un executor, `Dispatchers.Default` pour les
messages, ou `Dispatchers.IO` pour les fichiers. Aucun appel n'impose un ordonnanceur à
l'application et aucune opération coûteuse n'a besoin du thread UI.

```kotlin
val master = loadMasterKeyAsMutableBytes() // 32 ou 64 octets

val session = GenCypherV3Session.openBlocking(
    masterKey = master,
    subkeys = listOf(loadSubkey()),
    options = GenCypherV3Options(
        pepper = loadPepper(),
        staticAad = "tenant=42".encodeToByteArray(),
        eraseInputSecrets = true,
    ),
)

session.use { cipher ->
    val encrypted = cipher.encodeBlocking(
        "bonjour".encodeToByteArray(),
        aad = "record=7".encodeToByteArray(),
    )
    val clear = cipher.decodeBlocking(encrypted, "record=7".encodeToByteArray())
    try {
        check(clear.decodeToString() == "bonjour")
    } finally {
        clear.fill(0)
    }
}
```

Avec `eraseInputSecrets = true` (valeur par défaut), `master`, chaque sous-clé et le pepper sont
remplis de zéros après la création, succès ou échec. Le sel et les AAD ne sont pas effacés car ils
ne sont pas supposés secrets. Une application qui réutilise ses buffers doit demander explicitement
`false` puis les effacer elle-même.

### Fichiers

```kotlin
val encryptedStats = session.encodeFileBlocking(
    input = File(context.filesDir, "document.bin"),
    output = File(context.filesDir, "document.xgf3"),
)

val clearStats = session.decodeFileBlocking(
    input = File(context.filesDir, "document.xgf3"),
    output = File(context.filesDir, "document-restaure.bin"),
    maxOutputBytes = 128L * 1024 * 1024,
)
```

La destination doit être absente. Le natif écrit dans un fichier temporaire de mode `0600`, force
les octets sur stockage, puis la publie avec `renameat2(RENAME_NOREPLACE)` après validation complète :
la publication est atomique et ne peut pas écraser un fichier apparu entre-temps. Ce mécanisme est
compatible avec la politique SELinux Android, qui interdit les liens durs dans les données d'une app.
En cas d'échec d'authentification, le plaintext partiel est supprimé. Pour un `content://`, copier d'abord vers un
fichier privé de l'application : transmettre un chemin externe arbitraire à un module RN élargirait
inutilement sa surface d'accès.

### Protection de la clé au repos

`GenCypherV3KeyStore` chiffre une clé maître avec une clé AES-256-GCM non exportable d'Android
Keystore. Le blob `GenCypherV3WrappedKey.encode()` peut ensuite être stocké dans les préférences ou
une base de données.

```kotlin
val wrapped = GenCypherV3KeyStore.wrapBlocking(
    alias = "gen-cypher-v3-master",
    masterKey = master,
    requireStrongBox = false,
)

val restored = GenCypherV3KeyStore.unwrapBlocking(
    "gen-cypher-v3-master",
    GenCypherV3WrappedKey.decode(wrapped.encode()),
)
val session = GenCypherV3Session.openBlocking(restored) // restored est effacé par défaut
```

Mettre `requireStrongBox = true` exige Android 9/API 28 et un appareil StrongBox ; il n'existe aucun
fallback silencieux. Keystore protège le secret persistant, pas un processus compromis pendant que
la session est ouverte.

## Variantes contrôlées

Les propriétés sont surchargeables pour une migration explicite :

```sh
./gradlew :library:assembleRelease \
  -PgenCypherAndroidAbis=arm64-v8a,x86_64 \
  -PgenCypherNdkVersion=29.0.14206865 \
  -PgenCypherAndroidApi=24
```

Ne pas abaisser l'API sous 24 dans la branche v3. Un NDK plus ancien peut compiler grâce aux flags
16 Kio explicites, mais la distribution officielle reste épinglée sur r29.

Voir [SECURITY.md](SECURITY.md), [INTEGRATION_REACT_NATIVE.md](INTEGRATION_REACT_NATIVE.md) et
[VALIDATION.md](VALIDATION.md).

## Références officielles

- [plateformes Android prises en charge par Rust](https://doc.rust-lang.org/rustc/platform-support/android.html) ;
- [utiliser le NDK depuis un autre système de build](https://developer.android.com/ndk/guides/other_build_systems) ;
- [compatibilité d'Android Gradle Plugin 9.3](https://developer.android.com/build/releases/agp-9-3-0-release-notes) ;
- [compatibilité des pages mémoire de 16 Kio](https://developer.android.com/guide/practices/page-sizes) ;
- [Android Keystore](https://developer.android.com/privacy-and-security/keystore) ;
- [Codegen React Native](https://reactnative.dev/docs/the-new-architecture/using-codegen) et
  [cycle de vie des modules natifs](https://reactnative.dev/docs/the-new-architecture/native-modules-lifecycle).

## Validation PQ et livraison

Depuis `rust/android`, avec Cargo, JDK et SDK configurés :

```sh
./scripts/test-pq-interop.sh
cargo test --manifest-path ../Cargo.toml --workspace --locked
cargo clippy --manifest-path ../Cargo.toml --workspace --all-targets --locked -- -D warnings
```

`scripts/package-release.py` peut préparer `release/5.0.0/`, contenant l'AAR universel, le POM, les sources Kotlin/JNI/Rust/TypeScript et les vecteurs NIST,
le SBOM CycloneDX, les verrous Cargo/Gradle, les empreintes SHA3-512 et une provenance locale
**non signée** identifiant le commit de base et chaque fichier source modifié. Le SBOM couvre le
graphe Cargo Android (dépendances normales et de compilation) et les dépendances JVM de l'AAR ;
les outils Gradle sont inventoriés dans les lockfiles livrés. L'oracle BC est identifié séparément.
Aucune publication distante n'est effectuée par ces commandes. Le rapport `VALIDATION.md`
conserve la campagne 3.0.0 et ses empreintes ; reconstruire et revalider l'AAR 5.0.0
avant toute livraison Android, sans réutiliser ces résultats historiques.

Le projet `tests/device` consomme le fichier AAR via `-PgenCypherAar=/chemin/absolu.aar`, active R8
et produit un APK de validation uniquement. Copier ce projet et `gradle/verification-metadata.xml`
dans un répertoire temporaire avant compilation ; voir `VALIDATION.md` pour le résultat.
