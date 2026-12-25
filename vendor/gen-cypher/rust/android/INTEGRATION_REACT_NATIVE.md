# Intégration React Native

L'AAR est volontairement indépendant de React Native. C'est la frontière la plus stable : le cœur
Rust/JNI ne change pas lorsque Codegen, Gradle ou l'architecture RN évoluent.

En septembre 2026, React Native 0.87 est la version stable courante. Son Codegen est exécuté depuis
le package `react-native` de l'application et exige une application RN réelle. Il faut donc générer
l'adaptateur contre **la version exacte du projet consommateur**, et non embarquer ici du glue code
potentiellement incompatible.

## 1. Consommer l'AAR

Après publication Maven locale :

```kotlin
// android/app/build.gradle.kts
dependencies {
    implementation("com.ogentechnologies:gen-cypher-android:5.0.0")
}
```

Ou, pour un essai ponctuel, placer `library-release.aar` dans `android/app/libs` et déclarer
`implementation(files("libs/library-release.aar"))`. La publication Maven est préférable car elle
conserve le POM et la résolution de la bibliothèque standard Kotlin.

## 2. Contrat du TurboModule

Créer dans l'application un spec Codegen préfixé par `Native`, par exemple
`specs/NativeGenCypherV3.ts`. Le contrat conseillé est asynchrone :

```ts
import type {TurboModule} from 'react-native';
import {TurboModuleRegistry} from 'react-native';

export interface Spec extends TurboModule {
  openWrappedKey(alias: string, wrappedKeyBase64: string): Promise<string>;
  encode(sessionId: string, plaintextBase64: string, aadBase64: string | null): Promise<string>;
  decode(sessionId: string, envelopeBase64: string, aadBase64: string | null): Promise<string>;
  encodeFile(sessionId: string, inputToken: string, outputToken: string): Promise<Object>;
  decodeFile(
    sessionId: string,
    inputToken: string,
    outputToken: string,
    maxOutputBytes: number,
  ): Promise<Object>;
  close(sessionId: string): void;
}

export default TurboModuleRegistry.getEnforcing<Spec>('NativeGenCypherV3');
```

Points importants du contrat :

- l'identifiant JS est une chaîne aléatoire mappée côté Kotlin vers une `GenCypherV3Session` ; ne
  jamais exposer le handle JNI `Long`, car un `number` JavaScript ne représente pas tous les 64 bits ;
- `openWrappedKey` transporte seulement le blob protégé par Keystore. La clé claire est déballée
  dans Kotlin, copiée dans Rust puis effacée avant la résolution de la Promise ;
- les messages binaires utilisent Base64 uniquement à la frontière JS. Refuser avant décodage une
  chaîne dont la taille maximale estimée dépasse la limite voulue ;
- pour les gros contenus, `inputToken`/`outputToken` doivent désigner des fichiers préautorisés dans
  le sandbox applicatif. Ne jamais accepter directement un chemin arbitraire fourni par JS ;
- toutes les opérations cryptographiques et fichiers retournent une `Promise` et passent par un
  executor borné. Aucun `isBlockingSynchronousMethod` ;
- un code d'erreur stable (`AUTHENTICATION`, `LIMIT`, etc.) devient le code de rejet de Promise. Le
  détail natif et les chemins ne sont jamais renvoyés ;
- `invalidate()` ferme toutes les sessions, vide la map, annule les tâches qui ne sont pas parties et
  arrête l'executor. `close()` et `invalidate()` restent idempotents.

## 3. Générer l'interface

Ajouter le bloc Codegen au `package.json` de l'application en adaptant le package Java/Kotlin :

```json
{
  "codegenConfig": {
    "name": "GenCypherV3Spec",
    "type": "modules",
    "jsSrcsDir": "specs",
    "android": {
      "javaPackageName": "com.example.app.gencypher"
    }
  }
}
```

Puis, depuis le dossier `android` de l'application :

```sh
./gradlew generateCodegenArtifactsFromSchema
```

Implémenter la classe abstraite générée en Kotlin. Cette classe ne doit faire que validation,
conversion Base64, résolution sécurisée des tokens de fichiers, ordonnancement et délégation à
`GenCypherV3Session`.

## 4. Ownership recommandé

```text
Provider / service applicatif (état métier, sessionId)
                    │
                    ▼
Gateway TypeScript (contrat Promise typé)
                    │
                    ▼
TurboModule Kotlin (executor + lifecycle + mapping d'erreurs)
                    │
                    ▼
AAR Gen Cypher v3 (JNI opaque + Rust)
```

Le provider ne stocke jamais la clé. Le TurboModule possède les sessions natives et leur cycle de
vie ; le gateway JS n'expose que des identifiants opaques. Cette séparation convient aussi à une
application RN organisée autour de gateways natives et d'un flux unidirectionnel.

## 5. Tests minimaux dans l'application RN

- fixture chiffrée par le JS historique puis déchiffrée via Rust/AAR ;
- valeur chiffrée via Rust/AAR puis déchiffrée par le JS historique ;
- mauvais AAD, clé, sous-clé et blob tronqué → `AUTHENTICATION` ;
- appel après `close` et double `invalidate` ;
- rotation/recréation de l'Activity sans perte ni double libération ;
- chiffrement hors thread UI, y compris sur appareil lent ;
- APK/AAB inspecté pour chaque ABI retenue et pages 16 Kio ;
- fichier invalide : aucune destination plaintext visible.

Le cœur Rust possède déjà les tests d'interopérabilité croisés. Ces tests RN vérifient surtout le
marshalling, l'ordonnancement et le cycle de vie ajoutés par l'adaptateur.

L’extension PQ et ses handles sont documentés dans [PQ_API.md](PQ_API.md). Le pont de Quiet reste à réaliser côté application.
