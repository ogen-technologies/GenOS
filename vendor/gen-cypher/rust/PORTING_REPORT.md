# Port natif OGEN — Gen-Cypher 7.0.0

Provenance et périmètre : [ORIGIN.md](../ORIGIN.md).
Intégration et limites : [docs/gen-cypher.md](../../../docs/gen-cypher.md).

Le noyau utilise `no_std + alloc`, sans les adaptateurs Node, Android ou WASM.
Les algorithmes, transcriptions et budgets amont sont conservés. Les adaptations
portent sur IO mémoire, collections, entropie, handles et caches publics.

Validation du moteur :

```sh
cargo test --manifest-path vendor/gen-cypher/rust/Cargo.toml --locked --offline --lib --no-default-features --features std
cargo test --manifest-path vendor/gen-cypher/rust/Cargo.toml --locked --offline --test xgen_version
```

Les tests OS couvrent aussi le framing maximal, les domaines authentifiés,
le refus des anciennes générations sans écriture, la persistance et la reprise
native dans QEMU. Les tests Store vérifient un paquet signé en Rust avec le WASM
7.0.0 publié, ainsi que le chiffrement des artefacts dans la suite 0x0309.
