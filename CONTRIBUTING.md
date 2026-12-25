# Contribuer à OGEN OS

Commencer par le [guide d’installation](docs/installation.md) et les [contrats du dépôt](AGENTS.md). Une contribution ciblée avec une reproduction dans QEMU est plus facile à vérifier. Les propositions de nouvelle carte peuvent débuter par un [plan de portage](docs/portage-assiste.md) expurgé.

## Choisir le bon composant

| Changement | Emplacement |
| --- | --- |
| Services, API, interface ou application | `crates/`, `user/` |
| Noyau et code propre à l’architecture processeur | `kernel/`, `kernel/src/arch/` |
| Pilotes, carte, laboratoire | `devices/<identifiant>/`, `devices/support/`, `tools/device-lab/` |
| Outillage et guides | `scripts/`, `docs/` |
| Services en ligne facultatifs | `server/cloud/`, `server/store/` |

Créer une branche de travail. Examiner les fichiers modifiés, limiter le changement à son propriétaire et ajouter un test de régression. Garder les particularités matérielles dans le port de carte et les opérations bloquantes hors de l’interface. Tout nouvel élément tiers doit conserver sa licence et son origine dans les [notices](THIRD_PARTY_NOTICES.md).

## Valider localement

Depuis la racine, avec la chaîne Rust indiquée dans [rust-toolchain.toml](rust-toolchain.toml), exécuter les vérifications pertinentes.

```sh
source scripts/env.sh
export CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2
cargo fetch --locked
make check-public
make fmt
make verify-core
```

Utiliser `make lint` pour Clippy, `make test-tools` pour les outils hôte et `make verify` pour la validation élargie avec QEMU. Consulter la [matrice de validation](docs/performance-contracts.md#validation-selon-le-changement) pour choisir les compléments. Pour le serveur, suivre les instructions propres au service avec des identifiants de développement privés. Aucun accès au registre npm OGEN n’est requis pour les commandes du bloc ci-dessus.

## Proposer le changement

- Décrire le besoin, le résultat, les commandes réellement exécutées et les limites restantes. Pour une optimisation, conserver la référence et comparer dans les mêmes conditions.
- Utiliser des données fictives, des images de test jetables et des extraits de journaux relus. Ne pas joindre `state/`, `artifacts/`, un firmware ou un rapport brut. Pour une vulnérabilité, passer par [SECURITY.md](SECURITY.md).
- Conserver les protections du laboratoire. Une demande de fusion ne nécessite jamais de flasher un appareil personnel.
- En proposant du code original, vérifier que vous pouvez le distribuer sous la [GPL version 3 uniquement](LICENSE). Indiquer l’origine et les conditions des contributions tierces.
