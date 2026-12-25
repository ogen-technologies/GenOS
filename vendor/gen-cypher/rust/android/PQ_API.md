# Contrat Quiet — Gen Cypher Android 5.0.0

L'AAR `com.ogentechnologies:gen-cypher-android:5.0.0` fournit l'extension PQ 3 à JNI ABI 3.
Il fournit `GenCypherV3Session`, XGEN **v3**, K256/K512, le sel, le pepper, les sous-clés,
et les AAD statiques/dynamiques. XGEN utilise la version `0x03`, la suite `0x0305` et les domaines
`xgen:v3`. La structure des messages et du conteneur XGF3 reste identique, mais leur authentification
et les métadonnées de suite changent : les anciens chiffrés doivent être déchiffrés avec leur
ancienne implémentation puis rechiffrés en v3. Le nouveau chemin
K512 accepte une clé dérivée native, un sel optionnel et un AAD statique. Les méthodes de session
existantes acceptent l'AAD dynamique. Le pont React Native et les services Quiet restent dans l'app.
K512 désigne une clé de 64 octets ; `session.cipherWidth` expose la largeur de travail calculée
par Rust (256 sans sous-clés), qui est distincte de la taille de clé.

Toutes les primitives décrites ici s'exécutent en Rust. Kotlin possède les objets de cycle de vie,
valide les résultats publics et traduit les erreurs. Bouncy Castle est exclusivement un oracle de
test ; il ne figure pas dans les dépendances ni les classes de l'AAR.

La version **5.0.0 / extension PQ 3** fournit l'import ECDH/KDF à sens unique, les compositions
ordonnées avec champs publics et préfixes BE32, le sel HKDF opaque et les sorties HKDF doubles,
les MAC KMAC256, le SAS et les empreintes Quiet. Voir [QUIET_INTEGRATION.md](QUIET_INTEGRATION.md)
pour les signatures, les formules exactes et les exemples de remplacement côté application.

## Primitives et encodages

| Primitive | Contrat public |
|---|---|
| ML-KEM-768 | FIPS 203 final ; clé publique brute canonique 1 184 octets ; ciphertext 1 088 octets ; secret partagé de 32 octets exclusivement natif |
| ML-DSA-65 | FIPS 204 final, **pur** ; clé publique brute 1 952 octets ; signature brute 3 309 octets ; contexte de 0 à 255 octets |
| HKDF-SHA3-512 | Extract puis Expand, HMAC-SHA3-512, paramètres `salt` et `info` explicites |
| KMAC256 | SP 800-185, sortie de longueur fixe, paramètres `message` et `customization` explicites ; ce n'est pas KMACXOF256 |
| BLAKE3 | mode `derive_key`, contexte UTF-8 non vide, sortie XOF 32 ou 64 octets |

Les octets publics sont les encodages FIPS, sans ASN.1, SPKI, PKCS#8 ni Base64. La validation
ML-KEM vérifie longueur **et coefficients canoniques**, conformément à la section 7.2.
ML-DSA ne préhache pas le message ; il signe `0x00 || byte(ctx.size) || ctx || message` via
l'algorithme interne standard. Quiet omet actuellement `context`, donc utilise le contexte vide.
Les SHA3/SHAKE internes FIPS restent ceux des dépendances RustCrypto, sans substitution par les KDF
de l'application. Chaque génération, encapsulation et signature obtient son aléa du système.

Une décapsulation de ciphertext de longueur valide applique le **rejet implicite FIPS 203** : une
altération produit un autre secret, sans erreur d'authentification à ce stade. Quiet doit authentifier
la suite du protocole (par exemple le premier message XGEN) et lier le transcript/les identités.
Une signature invalide renvoie `false` ; une entrée surdimensionnée ou une clé de mauvaise taille
produit une erreur typée. Aucun mécanisme déterministe ni import de clé privée brute n'est exposé
par Kotlin/JNI. Les vecteurs déterministes vivent uniquement dans les exécutables de test Rust.

## Handles et usages

| Type Kotlin | Tag scellé | Matériau natif | Opérations autorisées |
|---|---:|---|---|
| `GenCypherMlKem768Private` | 1 | seed FIPS `d || z`, 64 octets | clé publique, décapsulation, scellement |
| `GenCypherMlDsa65Private` | 2 | seed FIPS `xi`, 32 octets | clé publique, signature, scellement |
| `GenCypherSharedSecret` | 3 | 32 octets | entrée de dérivation, scellement |
| `GenCypherKdfSecret` | 4 | 64 octets | dérivation/sel HKDF, usages restreints, empreinte Quiet, scellement |
| `GenCypherXgenK512` | 5 | 64 octets | ouverture de session XGEN, empreinte Quiet, scellement |
| `GenCypherSealingKey` | 6 | 32 octets | scellement/restauration, scellement par une autre clé |
| `GenCypherKdfSecret32` | 7 | 32 octets | dérivation/sel HKDF, usage scellement, empreinte Quiet, scellement |
| `GenCypherMacKey` | 8 | 64 octets | tag KMAC256 public et vérification, scellement |
| `GenCypherSasKey` | 9 | 64 octets | SAS Quiet public, scellement |

Le registre Rust valide chaque usage, même si un appel JNI contourne le typage Kotlin. Les tokens
positifs sont un compteur global à point de départ aléatoire ; ils ne sont jamais réutilisés dans
le processus et ne sont jamais des adresses. Ils ne constituent pas une ACL entre composants d'un
même processus. Un handle appartient à son registre et n'est pas valable après destruction.
**Ni l'objet Kotlin ni son identifiant ne sont persistables.**

`close()` Kotlin est idempotent et efface atomiquement le token local. Le registre détruit le matériau
avec `Zeroizing` ; ses buffers temporaires et les copies JNI sont également effacés à la sortie,
y compris sur erreur. Les clés PQ expansées sont temporaires et utilisent les options `zeroize`
des dépendances ; les états SHA3/SHAKE/BLAKE3 utilisés activent aussi l'effacement disponible.
La remise à zéro des copies invisibles à Rust (compilateur, registres, OS, ART) reste best effort.
Aucun getter de seed, clé privée, secret partagé ou sortie de dérivation n'existe dans cette API.

Les opérations PQ sont sérialisées sous mutex, de la copie JNI jusqu'à la publication du résultat.
L'import ECDH/KDF copie et efface d'abord son tableau entrant (64 octets maximum copiés), puis
prend ce même mutex ; l'effacement a ainsi lieu aussi en cas d'échec d'accès au registre.
Si une opération possède déjà le verrou, elle peut finir avant `close` ; après destruction dans le
registre, les appels échouent. Une session XGEN ouverte possède sa propre durée de vie et doit être
fermée séparément. Une panne interne qui empoisonne le mutex ferme l'accès au registre (`INTERNAL`).

Limites natives : 256 handles / 16 Kio de matériau stocké, 16 secrets et 32 parties par dérivation,
64 Kio cumulés de parties publiques, 64 Kio par
paramètre public/AAD, 16 Mio par message, 255 octets de contexte ML-DSA, 112 octets par blob scellé.
Ces chiffres ne désignent pas le RSS total : les objets de registre, expansions PQ temporaires et
le travail XGEN s'ajoutent. XGEN conserve ses propres budgets et sa limite de 128 sessions.
Fermer les ressources avec `use` ; il n'existe pas de finalizer dépendant du passage du GC.

## Composition sans export

Les trois KDF historiques acceptent une liste **ordonnée**, non vide, de `GenCypherKdfInput`
(secret partagé ou secret KDF de 32/64 octets), et uniquement ces usages. Le matériau d'entrée est exactement
`S1 || S2 || ... || Sn`, sans octets de framing implicites. Les tailles de chaque entrée sont celles
du tableau précédent. Le protocole appelant doit fixer l'ordre et le type des entrées et authentifier
ce choix. Ce contrat permet de reproduire la dérivation dans une autre implémentation standard.

- HKDF utilise cette concaténation comme IKM ; sel et info vides sont acceptés.
- KMAC utilise cette concaténation comme clé `K`, `message` comme `X`, `customization` comme `S`,
  et `L = 8 * taille_sortie`. Le `right_encode(L)` standard est conservé.
- BLAKE3 utilise cette concaténation comme key material et le contexte UTF-8 fourni comme contexte
  du mode derive-key. La sortie est le préfixe de longueur demandée de son XOF.

La sortie est choisie par `GenCypherMaterialType.KDF_SECRET` (64 octets), `.KDF_SECRET_32` (32),
`.XGEN_K512` (64), `.SEALING_KEY` (32), `.MAC_KEY` (64) ou `.SAS_KEY` (64).
**Quiet doit séparer les domaines par usage et longueur** dans `info`,
`customization` ou le contexte BLAKE3 : le tag Rust ne modifie pas le KDF et ne sépare pas ses sorties
mathématiques. Une clé K512 de 64 octets ne relève pas le niveau de sécurité de ML-KEM-768.

```kotlin
import com.ogentechnologies.gencypher.v3.*

// Exemple de test local à exécuter sur un worker ; les deux pairs seraient distincts en réseau.
GenCypherPq.generateMlKem768Blocking().use { recipient ->
    val publicKey = recipient.publicKeyBlocking()
    GenCypherPq.validateMlKem768PublicKeyBlocking(publicKey)
    val sent = GenCypherPq.encapsulateMlKem768Blocking(publicKey)
    sent.sharedSecret.use { senderSecret ->
        recipient.decapsulateBlocking(sent.ciphertext).use { receiverSecret ->
            val salt = "test-transcript".encodeToByteArray()
            val info = "Quiet/example/v1/xgen-k512/64".encodeToByteArray()
            GenCypherPq.hkdfSha3_512Blocking(listOf(senderSecret), salt, info,
                GenCypherMaterialType.XGEN_K512).use { sendKey ->
                GenCypherPq.hkdfSha3_512Blocking(listOf(receiverSecret), salt, info,
                    GenCypherMaterialType.XGEN_K512).use { receiveKey ->
                    sendKey.openSessionBlocking(staticAad = publicKey).use { send ->
                        receiveKey.openSessionBlocking(staticAad = publicKey).use { receive ->
                            val aad = "message=1".encodeToByteArray()
                            val ciphertext = send.encodeBlocking("bonjour".encodeToByteArray(), aad)
                            val plaintext = receive.decodeBlocking(ciphertext, aad)
                            try { check(plaintext.decodeToString() == "bonjour") }
                            finally { plaintext.fill(0) }
                        }
                    }
                }
            }
        }
    }
}

GenCypherPq.generateMlDsa65Blocking().use { signing ->
    val message = "transcript Quiet".encodeToByteArray()
    val signature = signing.signBlocking(message) // pur, contexte vide, aléatoire
    check(GenCypherPq.verifyMlDsa65Blocking(signing.publicKeyBlocking(), message, signature))
}
```

Les autres dérivations utilisent les mêmes handles sans extraction intermédiaire :

```kotlin
fun deriveExample(shared: GenCypherSharedSecret, local: GenCypherKdfSecret) {
    GenCypherPq.kmac256Blocking(listOf(shared, local), byteArrayOf(),
        "Quiet/example/v1/intermediate/64".encodeToByteArray(),
        GenCypherMaterialType.KDF_SECRET).use { intermediate ->
        GenCypherPq.blake3DeriveKeyBlocking(listOf(intermediate),
            "Quiet example 2026-09-05 sealing key 32 bytes",
            GenCypherMaterialType.SEALING_KEY).use { sealing ->
            // Utiliser sealing pour sealBlocking/restoreBlocking.
        }
    }
}
```

## Persistance GCSL v3

Le contrat de scellement est **XChaCha20-Poly1305**, clé 256 bits, nonce aléatoire indépendant de
192 bits par export, tag 128 bits. Les blobs sont binaires et de taille exacte, sans padding.

| Offset | Taille | Champ |
|---:|---:|---|
| 0 | 4 | ASCII `GCSL` |
| 4 | 1 | version `0x03` |
| 5 | 1 | suite `0x01` = XChaCha20-Poly1305 |
| 6 | 1 | usage du matériau, tableau ci-dessus |
| 7 | 1 | réservé, obligatoirement zéro |
| 8 | 24 | nonce |
| 32 | 32 ou 64 | ciphertext du matériau exact |
| fin−16 | 16 | tag Poly1305 |

L'AAD de l'AEAD est exactement `UTF8("gen-cypher:sealed-material:v3") || blob[0..32] ||
LE64(aad.size) || aad`. L'AAD utilisateur est obligatoire dans les méthodes, même s'il est
explicitement vide. Il doit lier compte, usage applicatif, identifiant et révision du secret selon
un encodage non ambigu défini par Quiet. L'import exige aussi le type attendu et rejette toute
incohérence. Les seeds privées ne sont reconstruits qu'à l'intérieur de Rust ; aucune clé expansée
arbitraire n'est acceptée depuis JNI. Le handle résultant est toujours neuf.

Ce format assure confidentialité et authenticité, **pas anti-rejeu ni anti-rollback**. Quiet doit
stocker une révision fiable et vérifier celle attendue dans l'AAD. Il conserve également les options
publiques XGEN nécessaires à une réouverture identique. Pour la récupération sur un autre appareil,
il faut disposer de la même racine de scellement et du même AAD, indépendamment du blob.

La racine peut être dérivée d'autres handles, ou importée par `importRecoveryKeyBlocking` depuis
32 octets uniformément aléatoires provenant du mécanisme de récupération de l'app. **Un mot de passe
n'est pas une racine valide** ; cette API ne fournit pas de KDF de mot de passe. Le tableau entrant
est effacé au retour de la méthode, même en cas d'erreur. Une racine générée en Rust peut elle-même
être scellée sous une autre racine ; l'auto-scellement avec le même handle est refusé. La perte de
toutes les racines rend les blobs irrécupérables.

```kotlin
fun backupAndRestore(recoveryRoot: ByteArray) {
    GenCypherPq.importRecoveryKeyBlocking(recoveryRoot).use { root -> // efface le tableau
        val aad = "Quiet/example/account=42/signing/revision=1".encodeToByteArray()
        val saved = GenCypherPq.generateMlDsa65Blocking().use { it.sealBlocking(root, aad) }
        // saved et aad peuvent être persistés. Lors d'une récupération, réimporter la même racine.
        GenCypherPq.restoreBlocking(saved, root, aad, GenCypherMaterialType.ML_DSA_65).use {
            val publicKey = it.publicKeyBlocking()
            check(publicKey.size == GenCypherPq.capabilities.mlDsa65PublicKeyBytes)
        }
    }
}
```

`GenCypherV3KeyStore` reste le helper historique pour les clés maîtres fournies par l'app. Il n'est
pas utilisé comme fallback PQ et ne reçoit pas les matériaux privés créés par la nouvelle API.

## Capacités, erreurs et JNI

`GenCypherPq.capabilities` interroge le moteur chargé, vérifie l'extension PQ 3 et expose tailles,
budgets, version du scellement et bits d'algorithmes. Un ancien `.so` incompatible provoque une erreur
de linkage. `GenCypherV3Exception.code` conserve les codes historiques et ajoute `INVALID_KEY`,
`HANDLE_CLOSED`, `HANDLE_USAGE`. `RANDOM` indique un échec de la source d'aléa ; `LIMIT` un budget
dépassé ; `AUTHENTICATION` un échec de scellement/XGEN ; `INTERNAL` une défaillance interne.
Les messages sont assainis et n'incluent pas de cause, secret ou donnée de l'appelant.

Les 20 exports de l'extension PQ suivent le préfixe
`Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_` : `nativeCapabilities`,
`nativeGenerateMaterial`, `nativeDestroyMaterial`, `nativeImportRecoveryKey`, `nativePublicKey`,
`nativeValidateKemPublicKey`, `nativeEncapsulate`, `nativeDecapsulate`, `nativeSign`, `nativeVerify`,
`nativeDerive`, `nativeOpenXgen`, `nativeSeal`, `nativeUnseal`, `nativeImportSecret`,
`nativeBindSecret`, `nativeDeriveComposed`, `nativeHkdfPair`, `nativeProtocolOutput`, `nativeVerifyMac`.
Avec les 8 exports historiques, l'AAR expose 28 méthodes JNI.
Leur signature exacte est versionnée dans `GenCypherV3Native.kt`. Le résultat encapsulation JNI
est `LE64(token) || ciphertext` (1 096 octets) ; Kotlin le transforme en objet typé. Les paramètres
de `nativeDerive` sont `(algorithm, long[] handles, first, second, usage)` : algorithme 1 = HKDF
avec sel/info ; 2 = KMAC avec message/customization ; 3 = BLAKE3 avec contexte UTF-8/second vide.
Ces conventions internes ne doivent pas être appelées directement par un adaptateur RN.
Les règles R8 de l'AAR conservent les noms des méthodes JNI.

## Vérification et portée

`tests/vectors/nist/PROVENANCE.json` donne le commit NIST, les URLs et SHA3-512 des fichiers
d'origine et de leur sélection non modifiée : **195 cas** ML-KEM-768 / ML-DSA-65. Les KAT couvrent
keygen, encapsulation, décapsulation/rejet implicite, contrôles de clés, signatures déterministes
et aléatoires fournies par NIST, vérification positive/négative, interfaces pure et interne sans μ
externe. HashML-DSA n'est ni exposé ni annoncé. Il ne s'agit pas d'une certification CMVP/FIPS du
module. Les dépendances RustCrypto déclarent ne pas avoir fait l'objet d'un audit indépendant.

L'oracle BC **1.85.2** est téléchargé avec une empreinte épinglée par `scripts/test-pq-interop.sh`.
Les tests comparent keygen, échanges dans les deux sens, ML-DSA pur (contextes 0/255), et chaque
KDF avec des sorties 32/64 octets. La distribution et la portée d'exécution des ABI figurent dans
[VALIDATION.md](VALIDATION.md). Le bundle contient sources, SBOM, verrous, provenance et SHA3-512.
Les vecteurs `tests/vectors/quiet-protocol.json` figent aussi les compositions, le HKDF de 128 octets,
le MAC, le SAS et l'empreinte de Quiet ; ils identifient les sources applicatives consultées par
commit de base et empreinte SHA3-512. Les tests BC couvrent les tags KMAC de 16/32/64/128 octets.

Sources normatives : [FIPS 203](https://csrc.nist.gov/pubs/fips/203/final),
[FIPS 204](https://csrc.nist.gov/pubs/fips/204/final),
[SP 800-185](https://csrc.nist.gov/pubs/sp/800/185/final),
[HKDF RFC 5869](https://www.rfc-editor.org/rfc/rfc5869),
[BLAKE3](https://github.com/BLAKE3-team/BLAKE3),
[corpus NIST ACVP](https://github.com/usnistgov/ACVP-Server/tree/975de31eb83d87039ec88934fdc47d8c312b892d/gen-val/json-files),
[Bouncy Castle Java](https://github.com/bcgit/bc-java).
