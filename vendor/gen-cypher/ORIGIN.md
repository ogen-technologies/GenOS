# Gen-Cypher 7.0.0

Source utilisateur : commit `91871e389341fe66bdb50daefc964036829c3097`, suite `0x0309`.

Sous-ensemble natif Rust, tests et vecteurs officiels. Adaptations OGEN : `no_std + alloc`, IO mémoire, handles atomiques, collections bornées par les limites amont, caches publics `once_cell`, calcul de taille d’enveloppe. Les algorithmes, transcriptions et budgets cryptographiques ne sont pas modifiés.

Le Store utilise le package privé 7.0.0 publié (Rust/WASM), verrouillé séparément.

Les sources du dossier fourni ont été comparées à toutes les empreintes du manifeste WASM publié. Les six artefacts installés correspondent également à leurs empreintes ; le binaire WASM a pour SHA-256 `2551d6f3b00753b734ae854c61c0fe34689d4e01480a95e8cd06f1699479e58e`. Les modifications `no_std` locales sont distinctes de cette provenance amont.

La copie contient les vecteurs historiques nécessaires aux tests de refus ; elle ne contient ni build npm ni caches amont. Les tests d’interopérabilité JS historiques nécessitent un bundle externe via `GEN_CYPHER_JS_BUNDLE`. Le test Rust/WASM utilisé par l’OS réside dans `server/store/tests/crypto.test.ts`.
