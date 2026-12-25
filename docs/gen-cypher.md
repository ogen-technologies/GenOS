# Intégration Gen-Cypher 7

La source Rust provient du dossier v7 fourni par l’utilisateur, commit `91871e389341fe66bdb50daefc964036829c3097`, version **7.0.0**, suite **0x0309**. Le sous-ensemble nécessaire, ses tests et ses vecteurs sont conservés sous `vendor/gen-cypher`, avec la provenance dans `ORIGIN.md`. Le dossier temporaire à la racine et ses caches de compilation ne sont pas requis. `.tools/upstream-gen-cypher.git` reste une archive de l’ancienne source v5, pas la source active. Le paquet annonce la licence ISC ; les notices présentes sont conservées.

## Adaptation embarquée

Le crate Rust a été porté vers `no_std + alloc` : imports `core/alloc`, collections sans service système, adaptateur d'IO pour les formats mémoire, fonctions de fichiers conditionnées par `std`, génération aléatoire fournie par l'hôte ou le noyau. Les fonctions historiques desktop restent sous fonctionnalités explicites. Le noyau désactive les fonctionnalités par défaut ; il ne lie ni les adaptateurs Android/JNI, ni Node, ni WASM.

Les algorithmes et les formats Gen-Cypher ne sont pas remplacés. Le port garde le coffre à handles opaques, XGEN3, GCSL et la signature ML-DSA-65. Les nouvelles tables publiques immuables utilisent `once_cell::race::OnceBox`, disponible sans OS ; aucun secret ni message n’entre dans ces caches. Les tests natifs amont, les vecteurs NIST présents et l’interopérabilité avec le WASM du paquet npm **7.0.0** vérifient le port. Cette intégration n’est pas une attestation d’audit indépendant.

`GenCypher::encoded_len` expose le calcul exact de framing du moteur. Le coffre calcule une fois sa borne de lecture : **17 696 octets chiffrés pour 16 384 octets utiles**, avec les options actives. L’ancienne marge arbitraire de 1 Kio était insuffisante. Les limites de travail cryptographique restent celles du moteur ; un dépassement de capacité reste distinct d’une erreur d’authentification.

## Emplois dans l'écosystème

| Objet | Protection |
| --- | --- |
| Racine du profil local | Secret aléatoire conservé dans le coffre ; enveloppes distinctes pour phrase secrète et récupération hors ligne |
| Phrase utilisateur | Argon2id, 32 Mio, trois passes, parallélisme 1, sel aléatoire ; buffers dédiés effacés après utilisation |
| Clés internes | HKDF-SHA3-512 avec domaines séparés pour enveloppement, métadonnées et applications |
| Données privées | Clé par application, XGEN3 authentifié ; AAD avec profil, usage, propriétaire, objet et révision |
| Registre et préférences | Clé système distincte ; aucune exposition via l'ABI EL0 |
| Paquet GAPPv1 | ML-DSA-65, contexte dédié, SHA3-256 pour identités et empreintes |
| Clé éditeur hors ligne | GCSL et fichier de récupération séparé, mode 0600 |
| Artefacts serveur | Gen-Cypher WASM XGF3, racine 64 octets hors Mongo, AAD liée à l'empreinte, fichiers 0600 |

Le hasard du noyau vient de VirtIO RNG, sans remplacement par l'heure ou un générateur déterministe. Sur un appareil physique, un fournisseur d'entropie validé reste à intégrer. Les clés et phrases ne sont pas journalisées. Les erreurs publiques du serveur sont normalisées ; les charges utiles ne sont pas incluses.

TLS suit son protocole standard (AES-GCM et authentification ECDSA). L'état interne d'identité Gen-Node utilise son mécanisme natif de chiffrement/signature avec une clé séparée. Gen-Cypher protège les données et artefacts de l'OS ; il ne remplace pas arbitrairement les primitives imposées par ces protocoles.

## Persistance et limites

La génération active écrit `OGKV v3`, contenant la méthode de verrouillage et la suite `0x0309`, également liée aux domaines authentifiés du coffre. Les en-têtes v1/v2 ou une suite différente sont refusés avant KDF. Le choix est une **nouvelle installation**, sans migration implicite. QEMU utilise `state/devices/qemu-virt/suite-0309/system.img` ; les anciennes images restent intactes. Les identifiants de méthode 0 (phrase), 1 (PIN) et 3 (schéma) sont conservés. La méthode 2 est retirée et rejetée avant KDF ; aucune valeur persistée n’est réaffectée.

Le Store vérifie au démarrage du worker la version du package, l’ABI WASM et la suite. Le domaine authentifié des artefacts est `ogen.store.artifact.v2:suite-0309`, leur répertoire est `STORE_OBJECTS_DIR/suite-0309` (par défaut `.private/objects/suite-0309`) et le catalogue est `store_releases_0309`. Les objets et collections antérieurs sont conservés séparément. Les clés éditeur/signatures GAPP et le contrôle d’identité Gen-Node conservent leur propre contrat. Le lock npm fixe la version 7.0.0 ; `gen-node` reste à 2.6.1.

Le magasin bloc utilise deux répertoires et deux banques de données. Les données sont écrites et vidées avant le répertoire de commit ; les tests simulent des coupures à chaque étape. Une erreur d'écriture empoisonne l'instance jusqu'au remontage et le superviseur ferme le profil. Une corruption n'est pas traitée comme un disque vierge.

La révision authentifiée interdit la substitution entre objets et applications. **Elle ne protège pas contre la restauration d'une ancienne copie complète valide du disque** : il manque un compteur monotone de confiance lié au matériel. Le hachage du répertoire n'est pas une preuve d'authenticité contre son remplacement. Les anciens blocs chiffrés peuvent subsister après suppression logique. Une compromission du noyau déverrouillé, de l'hôte QEMU ou du serveur possédant ses clés peut lire les données ; les handles logiciels ne constituent pas un TEE.

La récupération est locale et n'implique aucun séquestre G-CLOUD. L'absence de phrase et de code de récupération ne donne pas de voie de déchiffrement alternative.

## Mesures de contrôle

Le 6 novembre 2026, le benchmark amont `throughput` du port Rust en release, sans sous-clé, a donné les médianes suivantes sur l’hôte de développement (trois essais de trois opérations, après deux échauffements) :

| Charge utile | Enveloppe | Chiffrement | Déchiffrement |
| --- | --- | --- | --- |
| 2 048 octets | 2 592 octets | 47,1 ms | 46,4 ms |
| 4 096 octets | 5 408 octets | 99,2 ms | 102,0 ms |
| 16 384 octets | 17 696 octets | 294,3 ms | 271,6 ms |

Ces mesures sous charge de validation ne sont ni un gain par rapport à v5, ni une mesure de fluidité GPU ou de performance sur téléphone. Elles confirment la nécessité de conserver les opérations cryptographiques dans l’acteur de service natif / worker serveur, hors du rendu et des handlers HTTP.
