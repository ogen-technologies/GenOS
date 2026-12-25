# Validation Gen Cypher V3 · 3.0.0

Campagne locale du 6 septembre 2026 sur les sources V3. Les résultats et
empreintes de la livraison 2.2.0 restent dans le [rapport historique](../../docs/history/ANDROID_VALIDATION_2.2.0.md).

## Résultats obtenus

| Vérification | Résultat |
|---|---|
| Suite JS de propriété mémoire, compatibilité, budgets et ML-KEM | 36 tests réussis |
| Audit ciblé JS : voies, croissance, clés, budgets, provisioning | Réussi |
| Workspace Rust : cœur, interopérabilité, propriété mémoire, NIST, migration, JNI | 42 tests réussis ; 3 tests Bouncy Castle ignorés par la suite standard |
| Neuf vecteurs V3 reproduits par JS et Rust | Réussi ; octets V2 historiques rejetés |
| Ancien XGF2 refusé dans les trois modes de lecture | Réussi en JS et Rust |
| Ancien wrapping ML-KEM refusé pour les deux suites | Réussi en JS |
| TypeScript sans émission, builds CJS et ESM | Réussis |
| Clippy workspace / toutes cibles avec `-D warnings` | Réussi |
| AAR release universel, Kotlin et Rust | Réussi pour arm64-v8a, armeabi-v7a, x86_64, x86 |
| Contrôles ELF et 28 exports JNI V3 | Réussis pour les quatre ABI |
| POM V3 et sources Kotlin | Générés |
| Android lint release | Réussi |
| Contenu AAR | 4 bibliothèques `libgen_cypher_android_v3.so`, 47 classes du package Kotlin `.v3` |

Les commandes JS ont été exécutées après construction du CJS ; les 36 tests
ont également été lancés avec `node --test --test-isolation=none`. Les tests
Rust ont utilisé `cargo test --offline --locked --workspace`. La génération
Android a utilisé la vérification stricte des dépendances Gradle.

## Artefact construit

- Coordonnées Maven configurées : `com.ogentechnologies:gen-cypher-android:3.0.0`.
- Fichier local : `library/build/outputs/aar/library-release.aar`.
- Taille : 2 023 853 octets.
- SHA3-512 :

```text
836950233dc925028c7ee27967589029fcbfcc0c2b129920b9dc1cc2af4f20690f2500735f7a0c5bba481446c68936fd3f382976468a870c3296db842be806c1
```

La publication Maven et npm n’a pas été exécutée. Le changement de version
n’actualise pas les anciens bundles archivés ; un bundle local V3 peut être
préparé avec le script de packaging après cette validation.

## Portée

XGEN utilise `VERSION = 0x03`, `SUITE_ID = 0x0301`, les domaines V3 et les
conteneurs XGF3/XGM3. Les versions JNI, PQ, GCSL et GCK3 sont alignées.
Les algorithmes et formats des dépendances et du protocole Quiet conservent
leurs identifiants propres. Voir [VERSIONING.md](../../VERSIONING.md).

Les tests Bouncy Castle ignorés, l’exécution sur appareil physique et le
scénario R8 du projet de test n’ont pas été relancés pour V3. Les succès de
l’ancienne campagne Android ne sont pas attribués à ce nouvel artefact.
Ces contrôles établissent les comportements testés et l’interopérabilité ;
ils ne constituent pas une preuve générale de sécurité cryptographique.
