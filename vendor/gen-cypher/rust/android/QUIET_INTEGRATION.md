# Compléments Quiet — AAR 5.0.0, extension PQ 3

Cette livraison utilise XGEN v3 (`0x03`, suite `0x0305`), JNI ABI 3, ML-KEM-768 et ML-DSA-65
pur. Les nouvelles opérations exécutent toutes les primitives dans Rust. Les champs publics,
leur sérialisation canonique, la machine d'état du ratchet et le pont RN appartiennent à Quiet.

Le contrat a été relevé dans le dépôt local `quiet-android` : `QuietVaultCrypto.kt`,
`QuietVaultPairingService.kt`, `QuietHybridRatchetKdf.kt` et `QuietVaultMaterialCipher.kt`.
`tests/vectors/quiet-protocol.json` livre leur commit de base et leurs SHA3-512, ainsi que les
vecteurs de l'oracle Bouncy Castle 1.85.2. Les domaines Quiet v1/v3/v4 ci-dessous sont ceux de ce
protocole ; ils sont indépendants de la version XGEN. Les adapter changerait ses résultats.

## Imports à sens unique

| Entrée Kotlin | Taille | Résultat |
|---|---:|---|
| `GenCypherPq.importSharedSecretBlocking(bytes)` | 32 | `GenCypherSharedSecret` |
| `GenCypherPq.importKdfSecretBlocking(bytes)` | 64 | `GenCypherKdfSecret` |
| `GenCypherPq.importKdfSecret32Blocking(bytes)` | 32 | `GenCypherKdfSecret32` |

L'import partagé convient à la sortie ECDH P-256 de Quiet. Il conserve exactement les octets,
rejette la mauvaise longueur et la valeur entièrement nulle, et ne hache ni ne complète l'entrée.
Le fournisseur ECDH doit avoir validé la clé publique distante et l'accord. Les imports KDF
acceptent une sortie de KDF achevée, notamment le facteur scrypt de 32 octets ; ils ne réalisent
ni ECDH ni scrypt eux-mêmes. Aucun import de seed PQ privée n'est ajouté.

Le tableau entrant est **consommé et effacé sur succès comme sur erreur**, par JNI et dans le
`finally` Kotlin. Rust efface aussi sa copie temporaire et les buffers fournis à son import public.
L'appelant ne doit pas modifier simultanément ce tableau. Ses éventuelles copies précédentes
restent à sa charge. Il n'existe aucune opération inverse d'export brut.

## Composition et HKDF avec sel secret

`GenCypherKdfPart.Secret(handle)` et `.Public(bytes)` forment une liste ordonnée. Les trois méthodes
`hkdfSha3_512ComposedBlocking`, `kmac256ComposedBlocking`, `blake3DeriveKeyComposedBlocking`
acceptent cette liste et un `GenCypherKdfEncoding` final facultatif :

| Encodage | Octets exacts du matériau |
|---|---|
| `CONCAT` (défaut) | `P1 || P2 || ... || Pn` |
| `LENGTH_PREFIXED_BE32` | `BE32(len(P1)) || P1 || ... || BE32(len(Pn)) || Pn` |

Les longueurs des secrets sont récupérées dans le registre Rust. Il n'y a aucun tag de type,
compteur global, domaine ou préhachage implicite. Le second encodage correspond exactement à
`QuietVaultCrypto.lengthPrefixed`, y compris pour un champ public vide. Les anciens KDF à liste
de handles conservent la concaténation simple. Une liste doit contenir au moins un secret.

Le matériau composé devient l'IKM HKDF, la clé KMAC ou le key material BLAKE3. Les paramètres
`salt/info`, `message/customization` et le contexte BLAKE3 gardent leur sens standard.
Le transcript et les en-têtes reçus doivent être validés et sérialisés par Quiet avant l'appel.

`hkdfSha3_512ComposedWithSaltBlocking(parts, saltHandle, info, output, encoding)` utilise
directement un `GenCypherKdfInput` comme sel HKDF, sans l'exporter.
`hkdfSha3_512PairBlocking(parts, salt, info, first, second, encoding)` accepte un sel
`GenCypherKdfSalt.Public(bytes)` ou `.Secret(handle)` et renvoie un `GenCypherDerivedPair<A, B>`.
Il effectue **une seule expansion** de longueur `size(A) + size(B)` et répartit ses deux segments
consécutifs. Deux sorties `.KDF_SECRET` reproduisent donc les 128 octets du root/chain step Quiet.
Les deux handles sont créés atomiquement ; l'échec de publication JNI les détruit tous les deux.
Fermer la paire avec `use`, ou ses deux membres séparément.

```kotlin
import com.ogentechnologies.gencypher.v3.*

fun classicalStep(root: GenCypherKdfSecret, ecdhOutput: ByteArray) {
    GenCypherPq.importSharedSecretBlocking(ecdhOutput).use { dh ->
        GenCypherPq.hkdfSha3_512PairBlocking(
            listOf(GenCypherKdfPart.Secret(dh)),
            GenCypherKdfSalt.Secret(root),
            "quiet:triple-ratchet:classical-root-chain:hkdf-sha3-512:v1".encodeToByteArray(),
            GenCypherMaterialType.KDF_SECRET,
            GenCypherMaterialType.KDF_SECRET,
        ).use { next ->
            // next.first = nouvelle racine ; next.second = nouvelle chaîne.
            // Les consommer/sceller dans cette portée, sans extraire leurs octets.
        }
    }
}

fun messageKey(primary: GenCypherKdfSecret, classical: GenCypherKdfSecret,
    postQuantum: GenCypherKdfSecret, canonicalHeader: ByteArray): GenCypherXgenK512 =
    GenCypherPq.blake3DeriveKeyComposedBlocking(
        listOf(GenCypherKdfPart.Secret(primary), GenCypherKdfPart.Secret(classical),
            GenCypherKdfPart.Secret(postQuantum), GenCypherKdfPart.Public(canonicalHeader)),
        "org.ogen.quiet 2026 hybrid-message-xgen-k512 blake3 v1",
        GenCypherMaterialType.XGEN_K512,
        GenCypherKdfEncoding.LENGTH_PREFIXED_BE32,
    ) // À fermer après ouverture de la session XGEN, qui possède sa propre copie.
```

## Usages d'un matériau déjà dérivé

Un secret KDF64 expose `bindMacKeyBlocking`, `bindSasKeyBlocking`, `bindXgenK512Blocking`.
Un secret KDF32 expose `bindSealingKeyBlocking`. Ces méthodes créent un handle indépendant de
type plus restreint portant **les mêmes octets**, sans KDF supplémentaire. Cela permet notamment
au contrôle Quiet de servir à une dérivation et à son MAC existant sans changer sa clé.
Chaque copie compte dans le budget mémoire et doit être fermée. Il n'existe pas de conversion
inverse d'une clé MAC/SAS/XGEN/scellement vers un secret KDF, ni depuis une clé privée PQ.
Cette restriction de type ne remplace pas la séparation cryptographique des usages : les domaines
de dérivation restent à fixer conformément au protocole.

## MAC, SAS et empreintes publics

| API | Résultat et contrat |
|---|---|
| `GenCypherMacKey.tagBlocking(message, customization, outputBytes = 64)` | KMAC256 SP 800-185, tag de 16 à 128 octets |
| `GenCypherMacKey.verifyBlocking(message, customization, tag)` | comparaison native en temps constant pour la longueur publique valide ; `false` si incorrect |
| `GenCypherSasKey.quietPairingSasBlocking(transcriptHash)` | SAS Quiet de six chiffres, transcript brut de 32 octets |
| `quietFingerprintBlocking()` sur KDF32, KDF64 ou XGEN K512 | empreinte Quiet brute de 32 octets, affichable en hexadécimal minuscule |

Pour un MAC, `L = 8 * outputBytes` entre dans `right_encode(L)` ; un tag de 32 octets est calculé
avec L=256 et ne s'obtient pas en tronquant un tag de 64 octets. La personnalisation est explicite ;
Quiet passe ses constantes de protocole. Une clé MAC terminale ne peut pas entrer dans un KDF.

Le SAS est calculé exclusivement dans Rust avec les formules observées dans Quiet :

```text
M = ASCII("quiet:pairing-sas:v3:") || ASCII(Base64_standard_avec_padding(transcriptHash))
T = KMAC256(exporter64, M, L=512, S=ASCII("quiet:pairing-sas:kmac256:v4"))
SAS = decimal_6_chiffres(BE24(T[0..3]) mod 1_000_000)
```

Seuls les six chiffres traversent JNI. Le tag intermédiaire complet est effacé. Le modulo conserve
exactement le comportement existant, y compris ses probabilités légèrement inégales ; Quiet gère
la comparaison humaine, les tentatives et l'authentification complète du protocole.

L'empreinte de matériau est exactement :

```text
SHA3-512(ASCII("quiet:conversation-key-fingerprint:sha3-512:v1") || secret)[0..32]
```

Elle est volontairement publique ; elle ne permet pas d'exporter la clé. Aucun préfixe de hash
arbitraire n'est accepté et les seeds PQ, secrets partagés, clés MAC/SAS/scellement sont refusés.
Les empreintes de clés **publiques** PQ peuvent déjà être calculées à partir de `publicKeyBlocking()`
et suivent un domaine applicatif distinct ; cette fonction concerne les matériaux de conversation.

```kotlin
fun authenticate(control: GenCypherKdfSecret, payload: ByteArray): ByteArray =
    control.bindMacKeyBlocking().use { key ->
        val domain = "quiet:material-authentication:kmac256:v1".encodeToByteArray()
        key.tagBlocking(payload, domain, 32).also { check(key.verifyBlocking(payload, domain, it)) }
    }
```

## Capacités, limites et livraison

`capabilities.pqApiVersion == 3`, `xgenFormatVersion == 3`, `algorithmFlags == 0x1fff`.
Les bits 0..5 conservent ML-KEM, ML-DSA pur, HKDF, KMAC, BLAKE3 et GCSL ; les bits 6..12 ajoutent
import, composition, HKDF avec sel opaque/sortie double, MAC/vérification, SAS Quiet, empreinte Quiet,
et restriction d'usage. `maxKdfParts == 32`, `maxMacBytes == 128`.

Maximum : 16 secrets par composition, 64 Kio cumulés de parties publiques, 64 Kio par paramètre,
16 Mio par message MAC. Le registre conserve 256 handles et 16 Kio de secrets ; les nouvelles
copies et sorties doubles consomment ce budget. Les erreurs restent typées : `LIMIT`,
`INVALID_ARGUMENT`, `INVALID_KEY`, `HANDLE_CLOSED`, `HANDLE_USAGE`, etc. Les neuf types peuvent
être scellés/restaurés avec GCSL v3 et son domaine AAD versionné ; leurs tags sont authentifiés.

La nouvelle extension exige les `.so` et classes Kotlin du même AAR 5.0.0. Le contrôle des
capacités échoue explicitement avec un ancien moteur. Aucun fallback n'est présent.
Le consommateur `tests/device` teste les opérations sur le fichier AAR avec R8 activé et les
vecteurs Quiet figés ; le rapport de livraison précise les ABI réellement exécutées.
