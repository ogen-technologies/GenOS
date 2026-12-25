# Licences et provenance

Les sources originales d’OGEN OS sont proposées sous [GPL v3 uniquement](LICENSE). Les composants repris gardent leurs propres licences, mentions d’origine et restrictions éventuelles sur les marques. Les fichiers ci-dessous permettent de remonter aux sources et aux conditions correspondantes.

## Composants inclus dans le dépôt

| Composant | Origine et conditions |
| --- | --- |
| Gen-Cypher Rust 7.0.0 | [Provenance et adaptations](vendor/gen-cypher/ORIGIN.md). Les [métadonnées Rust](vendor/gen-cypher/rust/Cargo.toml) et la [documentation amont](vendor/gen-cypher/README.md) déclarent ISC. Le [texte ISC fourni séparément](LICENSES/ISC-Gen-Cypher.txt) reprend cette déclaration et la référence du paquet publié. La copie source reçue ne comprenait pas de fichier LICENSE autonome. |
| Vecteurs de test NIST | [Provenance des vecteurs et empreintes](vendor/gen-cypher/rust/tests/vectors/nist/PROVENANCE.json). Leur emploi pour les tests ne constitue pas une certification. |
| Gradle Wrapper du projet Android amont | [Wrapper](vendor/gen-cypher/rust/android/gradle/wrapper/gradle-wrapper.jar), [licence Apache 2.0](LICENSES/Apache-2.0.txt). Les scripts et mentions embarqués sont conservés. Le démarrage QEMU n’exécute pas Gradle. |
| smoltcp 0.14.0 | [Origine et modifications](vendor/smoltcp/ORIGIN.md), [licence 0BSD](vendor/smoltcp/LICENSE-0BSD.txt). |
| mqtt-protocol-core 0.7.9 | [Paquet](vendor/mqtt-protocol-core/Cargo.toml), [licence MIT et attribution](vendor/mqtt-protocol-core/LICENSE). |
| Police Lato, atlas et données dérivées | Łukasz Dziedzic, [SIL Open Font License 1.1](crates/ui/assets/OFL.txt). [Génération CPU](scripts/bake_ui_fonts.py) et [GPU](scripts/bake_gpu_fonts.py). |
| Fuseaux horaires | Tables issues des données [IANA tz](https://www.iana.org/time-zones), produites depuis le tzdata de l’hôte par le [générateur](scripts/generate-timezones.py). |

Le [logo OGEN](crates/ui/assets/brand/manifest.json) a été fourni par le propriétaire du projet. Les captures de l’interface illustrent le système. L’utilisation des noms et visuels ne doit pas laisser entendre qu’une version dérivée est officielle.

## Dépendances et ressources séparées

- Les [versions Cargo](Cargo.lock) et les fichiers de verrouillage des outils autonomes déterminent les dépendances récupérées lors de la compilation. Examiner leurs notices et celles des bibliothèques liées pour chaque ensemble de binaires diffusé. Depuis la racine, `cargo metadata --format-version 1 --locked --offline` restitue notamment les champs `license` et `license_file` des paquets résolus.
- Les [outils de shaders](tools/gpu-shaders/README.md) documentent la compilation hors ligne, ses sources et sa dépendance externe à Mesa. Les binaires de shaders du port de recherche sont spécifiques au GPU visé.
- L’[inférence locale](docs/assistant-native.md) dispose d’un [manifeste](native/inference/models.lock.json). Les moteurs externes, poids de modèles et leurs conditions sont à vérifier séparément avant redistribution.
- Les serveurs [Cloud](server/cloud/package-lock.json) et [Store](server/store/package-lock.json) ont des dépendances npm distinctes, dont des paquets du registre privé OGEN. L’accès à ce registre et le droit de redistribuer ces paquets ne sont pas fournis avec les sources.
- Les images constructeur, sauvegardes de partitions, firmwares extraits, identités de signature, disques virtuels et preuves privées du laboratoire sont exclus de la distribution. QEMU, OVMF, Rust et le SDK Android s’installent séparément.

Avant une publication de sources ou de binaires, suivre la [revue de publication](docs/publication.md), notamment pour confirmer les attributions et les droits des éléments provenant d’un tiers.
