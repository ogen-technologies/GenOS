# Durcissement du cœur XGEN — livraison v7

La livraison **7.0.0**, protocole 3 et suite **`0x0309`**, conserve les
corrections de propriété mémoire, l’authentification préalable, les voies de
clés et les limites de ressources. Elle conserve les S-box algébriques à propriétés
locales bornées, une MDS complète 16×16, une diffusion Feistel/KMAC à huit micro-tours fixes et une
paire substitution → rotation obligatoire dans chaque voie/tour. Les 6 à 9 tours et les 7 à 13 étapes par voie/tour sont dérivés. Les neuf
familles apparaissent sur chaque paire de tours consécutifs de chaque voie. Le wrapping conserve
sa révision 5, liée à la nouvelle suite.

Voir [VERSIONING.md](VERSIONING.md) pour les formules, coûts, limites des garanties
et migration des anciennes données. Les budgets et pauses d’exécution ne
participent pas aux transcriptions cryptographiques. Les changements de
composants et de suite, eux, modifient les chiffrés et les engagements.

| Point | Traitement |
|---|---|
| GCS-01 | Correction de propriété mémoire conservée : copies indépendantes des clés et options, y compris les vues `Buffer`. Régressions JS et Rust maintenues. |
| GCS-02 | Admission avant framing/aléa, validation précoce de l’AAD, compteurs par opération, pauses JS pendant les permutations, le calendrier et le pipeline, moins de copies et nettoyage des résultats partiels. |
| GCS-04 | Contrat explicité. Le wrapping ne prouve pas l’identité de l’émetteur. Aucune couche de signature ou d’identité ajoutée. |
| GCS-05 | MAC vérifié puis engagement comparé à celui de la clé publique associée à la clé privée destinataire. Extraction par les API des bibliothèques ML-KEM dans les deux langages. |
| GCS-06 | Fuites de longueur et de configuration documentées ; enveloppe et padding conservés. |
| GCS-07 | Suppression du seed dans l’API publique JS. Rejet explicite d’un deuxième argument. Helper déterministe limité aux tests. L’API Rust était déjà aléatoire. |
| GCS-08 | Pas de garantie de temps constant pour XGEN, en JS comme en Rust. Shuffle et diagonales ont un parcours fixe dans leurs noyaux ; S-box, placement et calendrier restent dépendants de secrets. |
| GCS-09 | Rejeu, identité de clé et migration restent hors du cœur symétrique. Aucun état de protocole ajouté. |

## Politique de calcul

Le budget historique de 256 Mio d’octets-transformations et l’estimation
mémoire du calendrier restent en place. Une deuxième admission estime les
appels KMAC de préparation, de Fisher-Yates, des S-box et des blocs. Elle
compte les occurrences réellement générées, ainsi que les racines
de tour et le redimensionnement du dernier bloc. Le contrôle avant framing utilise
le minimum garanti ; le contrôle exact précède les blocs. L’estimation
ne suppose qu’un premier essai de permutation : les essais supplémentaires sont
facturés aux compteurs d’exécution. Les S-box sont maintenant construites sans rejet.

La diffusion Feistel compte neuf appels KMAC par occurrence/bloc, soit
`9n + 392` octets cumulés d’entrées/sorties KDF. Les masques de demi-bloc sont
effacés après chaque micro-tour, les huit clés en sortie et l’état partiel sur erreur.

Les compteurs couvrent le calendrier et le pipeline, y compris les
rechargements du flux de tirage. Les plafonds par opération sont :

- 1 048 576 appels KMAC ;
- 268 435 456 octets cumulés des parties fournies et des sorties KMAC ;
- 268 435 456 unités de parcours : visite commune par octet, puis coûts propres
  aux familles. Le moteur réserve notamment 160 unités par octet de rotation/MDS,
  16 par octet de diffusion Feistel et 32 768 par construction de S-box. Les coûts du
  calendrier contraint, des réseaux shuffle et des diagonales sont aussi comptés.

Le compteur d’octets n’inclut pas l’encodage interne de KMAC/PAE. Les unités de
parcours provisionnent aussi les validations et ne représentent pas des
instructions machine. Les phases de framing, d’authentification et de layout
restent limitées séparément par les tailles d’entrée. Le rejet d’un tirage
uniforme est limité à 32 essais par indice ; les plafonds préexistants de
16 permutations demeure inchangé. Le rejet de candidates S-box est supprimé.
Dépasser une limite provoque
un échec, jamais un calendrier plus faible.

En JS, les points de contrôle vérifient l’état de l’instance et cèdent par
`setTimeout(0)` après 128 appels KMAC ou environ 8 ms depuis la dernière pause.
Les permutations passent par un point de contrôle toutes les 64 positions.
Ces seuils ne garantissent pas une latence maximale : une primitive, une phase
d’authentification ou le ramasse-miettes peut prendre davantage de temps.
Cette politique ne remplace pas une limite de concurrence entre opérations.
Rust reste synchrone et son appelant choisit le thread d’exécution.

Les entrées JS nécessaires au calcul sont possédées ou condensées avant la
première pause. Une opération possède ses compteurs et ses tableaux dérivés.
`destroy()` interdit les nouveaux appels et provoque le rejet des opérations
suspendues à leur prochain contrôle. Les tableaux suivis sont effacés sur les
sorties normales et exceptionnelles. L’effacement physique de toutes les
copies du runtime JS n’est pas garanti.

## Limites conservées

Toute personne détenant la clé publique ML-KEM peut encapsuler, produire le
MAC du wrapping et déclarer une AAD. Le contrôle d’engagement lie les
métadonnées à la clé destinataire ; il n’établit pas l’identité de l’émetteur.
L’inspecteur reste explicitement non authentifiant.

L’absence de marqueur fixe n’assure pas la confidentialité des métadonnées.
La longueur expose les classes de padding et contraint la configuration.
Chaque sous-clé ajoute 64 octets. Pour les classes usuelles, le mode de sel
fourni ou embarqué se distingue par la longueur modulo 64, respectivement
0 ou 32. Les métadonnées du wrapping sont masquées avec un masque public et
restent récupérables.

Les indices des S-box, permutations et séquences dépendent de secrets. Le
portage Rust et l’usage de primitives éprouvées ne rendent pas tout XGEN
constant-time. Cette correction ne démontre pas la sécurité cryptanalytique
du concept de chiffrement.

Une enveloppe valide peut être acceptée à nouveau. L’enveloppe symétrique
n’expose ni identifiant de clé ni mécanisme de négociation de version. L’AAD
peut lier un contexte convenu, mais ne maintient aucun historique de rejeu et
n’apporte pas, seule, une politique de migration.

## Calendrier 7.0.0

La suite `0x0309` dérive le nombre de tours sous l'engagement multivoie,
avant extraction IV/sel, et l'authentifie dans les paramètres. La racine par
voie/tour lie ce nombre et les limites 7/13. Le nombre d'étapes, l'ordre et les
matériaux ont des domaines séparés. Substitution, MDS, XOR, addition et Feistel
sont obligatoires à chaque tour. Deux paires complémentaires de déplacements
assurent les neuf familles sur deux tours. Au-delà de neuf étapes, les insertions
préservent les contraintes et limitent chaque famille à deux occurrences.

Les nombres dérivés ne sont pas des secrets à confidentialité démontrée : les
variations de temps peuvent les révéler. Un tirage long peut dépasser le budget
pour une entrée acceptée sous un autre nonce ; aucun retirage ou raccourcissement
n'est effectué. La sécurité cryptanalytique du minimum de six tours et de la
composition variable n'est pas démontrée. Voir [VERSIONING.md](VERSIONING.md)
pour les transcriptions et la migration.

## Compatibilité et vérification

Les neuf vecteurs de `__test__/fixtures/symmetric-suite-0309.json` reprennent les
entrées des références V2, avec les identifiants et domaines V3. Les tests JS
et Rust vérifient leur reproduction exacte et leur déchiffrement : clés de
32/64 octets, sous-clés mixtes, AAD, pepper, modes de sel et frontières de
blocs. Ils vérifient également le rejet des anciennes enveloppes de suite
`0x0301` à `0x0308`, leurs fichiers et wrappings, et des formats V2 historiques.
Les vecteurs de `layout-suite-0309.json` figent séparément tailles, ordre,
positions et reconstruction en JS/Rust. Les limites de tirages, les échecs de
capacité, les budgets et l’annulation pendant le placement sont testés. Le
décodage conserve `CipherWorkLimitError` pendant l’extraction IV/sel, comme
pendant le calendrier et le pipeline ; les erreurs d’authentification restent
normalisées. Le contrôle du gate vérifie, en dehors du gestionnaire d’erreurs
du décodeur, qu’aucune extraction ne démarre sur une enveloppe altérée. Un
témoin valide confirme que l’instrumentation observe bien les deux extractions.
Cela contrôle ces régressions,
sans constituer une preuve générale de sécurité du chiffrement.

Les mesures d'avalanche gardent l'aléa et l'AAD constants, changent un bit du
clair ou d'une seule voie de clé, et observent le pipeline avant insertion de
l'IV/sel. Le test du clair suit les tours réellement dérivés ; celui des clés couvre chaque
voie. Le diagnostic `test-correlation` fait varier séparément l'aléa du message,
sans compter les tags ni retirer les octets constants. Les distances entre
paires réutilisent les mêmes échantillons. Une moyenne proche de 50 % reste un
contrôle empirique de régression, pas une preuve de sécurité de la composition.

Les tests de wrapping construisent une enveloppe avec un engagement
destinataire incohérent et un MAC valide. Les tests JS couvrent aussi les
timers pendant le calcul, les mutations d’entrées, les appels concurrents,
l’annulation et l’effacement après dépassement de budget. Les tests croisés
JS/Rust couvrent les enveloppes, fichiers, streams et les deux suites ML-KEM.

Les appels publics avec seed ML-KEM restent refusés ; certaines tailles et
configurations acceptées avant le durcissement peuvent dépasser les budgets.
Une métadonnée destinataire incohérente reste refusée. La migration v7 ajoute
la rupture de compatibilité documentée avec les enveloppes précédentes.

## Validation de la suite 0x0309

Les résultats de livraison, coûts et empreintes de cette section décrivent la
validation initiale, avant les optimisations d’implémentation précisées plus bas.

La livraison 7.0.0 remplace la diffusion aller/retour par huit micro-tours
Feistel/KMAC fixes, sans variante de substitution locale. Les domaines figés,
la migration et le comptage sont spécifiés dans [VERSIONING.md](VERSIONING.md#diffusion-feistelkmac-à-huit-micro-tours).
Les mesures de la suite 0x0308 et du prototype restent archivées ci-dessous.

Validation locale du **6 novembre 2026**, Node **24.18.0**, Rust **1.98.0**.
Les contrôles de livraison ont réussi : `npm test` (12 fichiers de tests et audit
fonctionnel encode/decode), nettoyage, compilation ESM/CJS/types/WASM,
`check:package`, tests WASM et types, et vrai worker Chromium sous CSP.
Les contrôles natifs couvrent **67 tests réussis** ; les trois tests d'interopérabilité
externe Bouncy Castle restent ignorés, faute d'exécution de cette campagne dédiée.
Clippy du cœur, tous targets, passe avec `-D warnings`. L'audit npm des dépendances
de développement et runtime signale **zéro vulnérabilité connue** à cette date ;
un audit d'avis Cargo n'a pas été effectué.

Les oracles indépendants et vecteurs figés vérifient Feistel dans les deux sens,
les longueurs 64/128/192/512/4096, l'encodage des indices et tailles, les huit clés,
les neuf appels KMAC, les compteurs exacts, les `Buffer` et l'effacement des clés,
masques et états partiels après chaque erreur KDF injectée. Le moteur natif
reproduit les vecteurs JS ; WASM reproduit les enveloppes complètes. Les neuf
vecteurs couvrent les quatre nombres de tours 6, 7, 8 et 9. Les données 0x0308,
fichiers et wrappings compris, sont explicitement refusées.

Les tests adversariaux valident **16 010 rejets par moteur JS et Rust/WASM** :
mutations de bits, troncatures, concaténations, greffes de champs, AAD/clé/contexte
incorrects, 1 536 mutations d'un bit de clé et quatre nombres de tours falsifiés
avec tags cohérents. Les falsifications observées sont rejetées avant extraction
ou préparation coûteuse ; le mauvais sel externe nécessite une extraction IV,
puis échoue avant calendrier et pipeline. Une enveloppe valide reste rejouable.

### Mesures sur les tours de la nouvelle suite

Commande : `npm run test:security:screen`. Six contextes fixes, **4 096 entrées**
par contexte, quatre différences de bit, **132 096 évaluations de blocs** au total,
mesurées aux frontières réelles de chaque tour avant les tags et le placement.
La famille de 565 686 hypothèses utilise alpha = 0,01 et un seuil d'écart absolu
à la probabilité cible de **4,7578 points**. Les seuils et corpus n'ont pas été
ajustés aux résultats. Les 24 576 classes de différences d'octets ont leur propre
calibration, avec alerte à partir de 43 occurrences sur 4 096.

| Contexte (bloc, tailles de clés, graine) | Tours | Écart SAC maximal au premier tour (points) | Écart au dernier tour (points) | Alertes tous tours |
|---|---:|---:|---:|---:|
| `64:32:A` | 8 | 2.4170 | 3.1006 | 0 |
| `64:32:B` | 8 | 2.5879 | 2.6855 | 0 |
| `128:32:A` | 9 | 2.7832 | 3.5889 | 0 |
| `128:32:B` | 9 | 2.9541 | 2.9785 | 0 |
| `512:64-32-64:A` | 6 | 3.4180 | 3.3203 | 0 |
| `512:64-32-64:B` | 8 | 3.2959 | 3.1250 | 0 |

Aucune alerte d'équilibre, SAC, probabilités conjointes ou corrélations linéaires
sur les préfixes testés ; aucune dérivée d'ordre deux identiquement nulle et
aucun ensemble intégral entièrement équilibré dans ce corpus. Les différences
d'octets atteignent au plus **34/4 096**, sous le seuil 43. L'avalanche moyenne
finale va de **49,9903 % à 50,0135 %**. Les S-box échantillonnées gardent leur
uniformité boomerang locale de 6. Le témoin affine est bien détecté malgré une
avalanche moyenne de 50,4822 %.

Ces six calendriers complets ont 6, 8 ou 9 tours ; sept tours est couvert par les
vecteurs fonctionnels et les préfixes, pas par un septième contexte statistique
complet. La suite et ses dérivations changent : cette comparaison avec 0x0308
n'isole pas le seul remplacement de diffusion. L'expérience contrôlée du prototype
est conservée plus bas. L'absence d'alerte ne prouve ni la pseudorandomness, ni une
marge cryptanalytique, ni une sécurité N-of-N ou quantique du chiffrement entier.

### Coût et capacité après intégration

Les capacités contrôlées JS passent à **32 Kio / une clé de 32 octets**,
**8 Kio / trois clés de 64 octets**, **2 Kio / neuf clés de 64 octets**.
Rust/WASM passe les profils à aléa frais **16/4/1 Kio** respectivement. Ce sont
des cas testés, pas des maxima garantis pour tous les calendriers. Aucun plafond
n'a été relevé. Un refus de budget ne déclenche jamais un chiffrement affaibli.

Mesure CPU locale par l'API `encode` 7.0.0, pauses et compteurs réels compris,
une clé de 32 octets, médianes de cinq mesures alternées après deux chauffes, sans autre test
de cette campagne exécuté en parallèle. Un témoin temporaire réutilise l'ancien
feedback sous les **mêmes calendriers 0x0309**, uniquement pour isoler le coût de
la nouvelle diffusion. Ce témoin n'est ni exporté ni disponible dans le package.

| Clair (octets) | Tours | Témoin feedback | Feistel livré | Temps d'encodage | Débit |
|---|---:|---:|---:|---:|---:|
| 1 016 | 9 | 94.55 ms | 119.24 ms | +26.12 % | −20.71 % |
| 4 088 | 7 | 213.88 ms | 273.53 ms | +27.89 % | −21.81 % |

Le surcoût mesuré ici est donc d'environ **26–28 % en durée**, soit **21–22 % de
débit en moins**. Il dépend du calendrier, des clés, de la longueur et du moteur ;
ce n'est ni un chiffre universel ni une mesure Rust/WASM. Les estimations initiales
du prototype n'intégraient pas tous ces compteurs et pauses.

Le binaire WASM de cette validation initiale contient **728 997 octets**. Son manifeste annonce package
7.0.0, ABI 3, suite 777 et contrôle les empreintes des sources et artefacts. Les
métadonnées Android sont alignées, mais l'AAR et les tests sur appareil n'ont pas
été reconstruits dans cette campagne. `npm pack --dry-run` contrôle 37 fichiers,
avec le WASM et son manifeste, sans les prototypes ni les fixtures de recherche.
Aucun paquet n'a été publié.

Empreintes des sources de cette validation initiale :

```text
src/gen-symetric.ts
0de73d55a233bd80227c40d7f37f47dbae3cd39219e0a5c421a3a3948d31b65f
src/internal/feistel-diffusion.ts
06177e1c02c0e5e0c00178f93c78e61418038656e6d6b2f328b93fa1496810e2
src/internal/cipher-work.ts
e1642b45cc6acbd80a583aaf82e150c184883985cf60cffc07f6e360a22eb7a9
rust/src/feistel_diffusion.rs
b9ae68900bfe32b15f9aabe6f795d14a8a59e6326f4c003e3925207ecb46ae80
rust/src/symmetric.rs
2001c8ce62129f0884019774720a63b52c8d219aa93961a84deda1e71cb4c4d5
__test__/helpers/fixed-pipeline.js
db89cddcaceb89d26b35f0d21e2d2b3e7b66191ddea52fc0617ac66d2ddf0014
__test__/cryptanalysis-screen.mjs
59df3838e779c5f840bc5606c1dbb13306a5306ce0fe0b90e8f66c4c453d0cf8
```

### Optimisations conservant les octets de la suite 0x0309

Ces changements d’implémentation conservent la suite, les domaines KMAC, toutes
les dérivations et tous les paramètres cryptographiques de la v7. Les vecteurs
figés ne sont pas régénérés. Les admissions, compteurs, pauses et effacements
restent en place, y compris la charge conservatrice de 160 unités par octet MDS.

- **MDS JS/Rust** : les huit puissances `xtime` de chaque octet sont calculées
  une fois et partagées entre les seize lignes. Quatre lignes sont regroupées
  dans un mot de 32 bits, avec des masques précalculés à partir des seuls
  coefficients publics. L’identité distributive dans GF(256) conserve le
  produit matriciel exact, dans les deux sens. Les indices et bornes de boucle
  restent publics ; aucune table n’est indexée par un octet secret. Le tampon
  d’accumulation est effacé avec `finally` en JS et `Zeroizing` en Rust.
- **Framing JS** : le PAE est écrit directement dans une allocation unique,
  après contrôle de sa taille. Le plafond de 16 Mio borne les nombres de parties
  et leurs longueurs sous `2^32` ; les mots hauts des champs u64 restent nuls
  dans le nouveau tampon initialisé à zéro. Les autres u64 utilisent
  `DataView.setBigUint64` en little-endian, avec le contrôle d’intervalle conservé.
  Le tampon PAE partiellement rempli est effacé si la copie échoue.
- **KMAC Rust/WASM** : un `LazyLock` conserve uniquement l’état cSHAKE après
  absorption du nom public `KMAC` et de la personnalisation publique. Chaque
  appel clone cet état avant d’absorber sa clé et son message. Aucun état après
  absorption d’un secret n’est conservé dans le cache ni partagé entre appels.

Les régressions ciblées comparent le MDS à un oracle scalaire pour les 256
valeurs de chaque colonne, dans les deux sens, y compris des vues décalées.
Elles contrôlent les parcours mémoire JS, l’effacement sur erreur, le framing
aux frontières d’octets et l’indépendance des clones KMAC entre threads. Les
tests de compatibilité restent fondés sur les neuf enveloppes v7 existantes.
Cette équivalence n’ajoute aucune garantie de temps constant au moteur entier
et ne modifie pas les limites cryptanalytiques documentées.

Validation après intégration, **6 novembre 2026**, Node 24.18.0 / Rust 1.98.0 :
`npm test`, **69 tests natifs Rust**, Clippy avec `-D warnings`, compilation
ESM/CJS/types/WASM, `check:package`, tests WASM et frontières de sécurité,
typage WASM et worker Chromium sous CSP réussissent. Les trois tests externes
Bouncy Castle restent ignorés. Les neuf références chiffrées demeurent inchangées.
Le WASM recompilé contient **735 534 octets**, soit 6 537 octets supplémentaires
pour ces optimisations. L’AAR Android n’est pas reconstruit par cette validation.

Mesures locales par l’API `encode`, avant/après sur les mêmes clés, messages et
graines de test : quatre chauffes puis 13 paires JS ou 31 paires WASM, ordre
alterné, sans autre test de cette campagne en parallèle. Les pourcentages sont
les médianes des réductions relatives de durée par paire. Les comptes de tours
restent dérivés et identiques dans chaque paire ; les pauses JS restent actives.
Chaque mesure vérifie aussi l’égalité des enveloppes et leur déchiffrement.

| Clair (octets) | Tailles des clés (maître puis sous-clés, octets) | Temps d’encodage JS en moins | Temps d’encodage WASM en moins |
|---|---|---:|---:|
| 1 016 | 32 | 4,29 % | 8,89 % |
| 4 088 | 32 | 5,55 % | 7,87 % |
| 1 016 | 64 / 32 / 64 | 4,89 % | 5,83 % |

Ces mesures portent sur le chiffrement complet, pas seulement sur le noyau MDS.
Elles dépendent du matériel, du moteur et du calendrier ; le gain natif Rust
n’est pas chiffré ici. Aucun paramètre de sécurité ni plafond n’a été diminué.

## Validation de la suite 0x0308

**Archive 6.2.0 : les résultats de cette section ne valident pas la suite 0x0309.**

La campagne du 5 novembre 2026 utilise le moteur 6.2.0 et le calendrier dérivé,
avec 4 096 entrées de base par contexte et quatre différences d'un bit par entrée.
L'évaluateur vérifie chaque étape contre le moteur réel et relève ses frontières
de tours, sans supposer neuf étapes par voie. Les témoins, seuils, masques et corpus
sont définis avant les observations. Commande : `npm run test:security:screen`.

| Contexte synthétique | Tours dérivés | Avalanche finale moyenne |
|---|---:|---:|
| 64 octets, clé 32, A | 8 | 50,0055 % |
| 64 octets, clé 32, B | 6 | 49,9892 % |
| 128 octets, clé 32, A | 8 | 50,0176 % |
| 128 octets, clé 32, B | 7 | 50,0022 % |
| 512 octets, clés 64/32/64, A | 8 | 50,0031 % |
| 512 octets, clés 64/32/64, B | 8 | 50,0009 % |

**132 096 évaluations de blocs**, hors préparation et vérifications de l'évaluateur.
Aucune alerte finale selon les sondes de balance, SAC, corrélations sélectionnées,
différences d'octets, différences d'ordre deux et structures intégrales.
Les douze S-box échantillonnées ont une uniformité boomerang de 6.
Le seuil absolu SAC vaut 4,7579 points de pourcentage (borne d'union sur
565 686 hypothèses au maximum, alpha 0,01). Le biais final maximal vaut 3,6377
points. Les limites et hypothèses statistiques sont celles du script ; aucune
conclusion de sécurité générale ne découle de ces seules mesures.

**Cinq alertes SAC apparaissent au premier tour** du contexte 64/32/A, avec un
écart maximal de 10,7422 points. Les autres tours de ces contextes ne déclenchent
pas ces alertes. Ce préfixe n'est pas un mode de chiffrement exposé ; son observation
signale une structure désormais localisée dans le couplage des deux passes de
diffusion, détaillée ci-dessous, sans établir une attaque sur les 6 à 9 tours.
Cette campagne statistique couvre des calendriers à 6, 7 et 8 tours ; le cas à
9 tours est couvert fonctionnellement par les vecteurs croisés et les tests de
calendrier, sans extrapoler les sondes statistiques à tous les calendriers.

Les neuf vecteurs d'enveloppes couvrent les quatre nombres de tours. Les 90
vecteurs de racines couvrent chaque tour et trois voies pour chacun des nombres
6, 7, 8 et 9. Les tests énumèrent indépendamment tous les ordres de base des onze
sous-ensembles et leurs profils de frontières, puis vérifient les extensions,
les limites 7–13, les occurrences au plus doubles, la couverture sur deux tours,
les annulations et l'effacement. Les contrôles adverses vérifient 16 006 refus
par moteur JS/WASM : altérations, troncatures, greffes et clés incorrectes.
Le gate continue de rejeter avant extraction/préparation les enveloppes invalides.

### Revue complémentaire des implémentations — 5 novembre 2026

Périmètre : calendrier variable, séparation des dérivations, ordre des contrôles
d'authentification, budgets, propriété mémoire et cohérence JS/Rust/WASM.
Aucun contournement d'authentification ni restitution de clair non authentifié
n'a été identifié dans les chemins examinés et les cas exécutés. Cette revue
ne constitue pas une recherche exhaustive de vulnérabilités.

Deux corrections de maintenance Rust conservent les octets de la suite :

- Les listes temporaires d'ordre et de candidats réservent leur capacité
  maximale **avant** de recevoir des valeurs dérivées des secrets. Cela évite
  qu'une croissance de `Vec` libère une ancienne allocation avant son effacement
  par `Zeroizing`. Il s'agit d'hygiène mémoire ; aucune récupération de clé
  exploitant cette ancienne copie n'a été démontrée.
- Les racines de voies sont regroupées dans une structure à champs effacés à
  la destruction. La dérivation est extraite dans une fonction dédiée ; la
  liaison temporaire au maître est effacée dès la fin de cette fonction.
  Les domaines et leurs transcriptions sont inchangés. Le générateur des tests
  du calendrier utilise aussi une arithmétique explicite sur 32 bits avec
  débordement modulaire ; ce générateur ne sert jamais au chiffrement.

Les régressions ajoutées vérifient :

- Pour chacun des nombres 6, 7, 8 et 9, une enveloppe construite avec des tags
  cohérents sous un **autre nombre de tours autorisé** est refusée par JS et
  WASM. Les observateurs JS confirment zéro extraction, zéro préparation et
  zéro pipeline ; des témoins valides exercent ces trois phases. Le test WASM
  observe le rejet public, sans instrumenter ses phases internes.
- Des transformations réellement répétées dans un calendrier multivoie
  reçoivent des labels et clés d'étape distincts, sans alias entre allocations
  de clés. Les clés suivies sont effacées après chiffrement, déchiffrement et
  erreur injectée dans le pipeline. Cela vérifie ces exécutions, sans établir
  une garantie d'effacement physique de toutes les copies du runtime.

Validation après correction : **66 tests Rust réussis**, trois tests
d'interopérabilité externe Bouncy Castle ignorés par leur configuration ;
Clippy du cœur avec `--all-targets -- -D warnings` réussi ; quatre tests JS
de dérivations réussis ; suites WASM et frontières de sécurité réussies.
Les quatre nouveaux refus portent le corpus adverse à **16 010 cas par moteur**.
Les vecteurs figés restent identiques et le contrôle des exports, versions,
empreintes des sources et artefacts WASM réussit. La livraison reste
**6.2.0 / 0x0308** ; aucun changement de format n'est introduit par cette revue.
`npm audit --include=dev` ne signale aucune vulnérabilité connue lors de ce
contrôle ; ce résultat ne porte pas sur les dépendances Cargo.

Les sondes statistiques précédentes sont réutilisées : les quatre sources
empreintées ci-dessous sont inchangées. Les cinq alertes du préfixe à un tour
restent consignées. La marge à six tours, la résistance aux attaques avec clés
compromises et l'absence de fuites temporelles ne sont toujours pas démontrées.
En particulier, le calendrier variable et certains accès mémoire dépendent de
secrets ; compiler en Rust/WASM ne leur donne pas une garantie de temps constant.

### Cause mathématique du biais au premier tour — 5 novembre 2026

**Résultat : une corrélation locale dans la diffusion aller/retour explique
l'alerte.** Ce diagnostic concerne les paramètres effectivement dérivés du
contexte synthétique `64:32:A` de la suite `0x0308`. Il ne s'agit ni d'un défaut
d'affichage, ni d'une permutation de shuffle incorrecte, ni d'un écart propre
au JavaScript. Le moteur et ses paramètres restent inchangés pendant l'analyse.

Le premier tour contient exactement :

```text
addition → permute → diagonal-up-left → substitute → rotate/MDS
         → xor → diagonal-up-right → diffusion → shuffle
```

La reproduction des 4 096 entrées initiales retrouve les cinq alertes, les
mêmes compteurs et le même écart maximal. L'observation par étape localise
les quatre alertes principales au **bit 6 de l'octet 61**, dès la sortie de
`diffusion`. Le shuffle place ensuite cet octet en position 19, donc le bit
devient `19 × 8 + 6 = 158`. La cinquième alerte concerne le bit voisin 159.
Indices à partir de zéro ; bit 0 = bit de poids faible.

Une permutation d'octets conserve exactement ces compteurs en changeant leurs
positions. Elle ne corrige donc pas cette dépendance. Pour les quatre différences
d'entrée étudiées (bits 0, 7, 256 et 511), la différence après MDS et diagonale
occupe les octets 0–15 ou 16–31 ; les octets 62 et 63 sont identiques dans chaque
paire. La diffusion propage l'influence vers la fin du bloc, mais ses deux passes
partagent des valeurs intermédiaires susceptibles de produire des compensations.

**Réduction exacte à trois octets.** Notons `X` la multiplication par 2 dans
GF(256), de polynôme `0x11b`, et `Rr` la rotation à gauche de `r` bits sur un
octet. Toutes les additions ci-dessous sont modulo 256. Soient `u` l'état
après la passe aller à l'octet 61, et `a,b` les octets 62,63 avant la diffusion.
Les paramètres de la fin du bloc sont :

| Position | Addition aller | Rotation aller | Addition retour | Rotation retour |
|---|---:|---:|---:|---:|
| 61 | 24 | 2 | 153 | 5 |
| 62 | 27 | 3 | 145 | 3 |
| 63 | 1 | 1 | 188 | 6 |

L'octet de sortie 61, noté `h`, est exactement :

```text
v = R3((a XOR X(u)) + 27)
w = R1((b XOR X(v)) + 1)
z = R6(w + 188)
t = R3((v XOR X(z)) + 145)
h = R5((u XOR X(t)) + 153)
```

L'expansion du bit 6 donne d'abord
`h6 = u0 XOR u1 XOR bit5((v XOR X(z)) + 145)`.
En développant les rotations et les additions, les contributions directes
`u0` et `u1` se compensent et l'identité devient :

```text
h6 = a0 XOR a1 XOR a2 XOR b5 XOR 1 XOR c2 XOR c5f XOR c6b XOR c5b

c2  = floor((((a XOR X(u)) mod 4)  + 3)  / 4)
c5f = floor((((b XOR X(v)) mod 32) + 1)  / 32)
c6b = floor(((w mod 64)           + 60) / 64)
c5b = floor((((v XOR X(z)) mod 32) + 17) / 32)
```

Les quatre `c` sont des retenues binaires. **La dépendance à `u` n'a pas disparu :
elle subsiste dans les retenues**, avec une répartition déséquilibrée. La
réversibilité de la transformation complète et l'injectivité locale de chaque
récurrence n'impliquent pas l'équilibrage de cette dépendance.

L'énumération des **256³ = 16 777 216** triplets `(u,a,b)` vérifie cette identité
sans échantillonnage. Pour chaque paire `(a,b)` fixée, le nombre de `u` produisant
`h6=1` appartient à `{56,64,72,80,176,184,192,200}` sur 256 ; il n'est jamais 128.
Une transformée de Walsh sur `(a,b)` identifie la relation :

```text
q = 1 XOR parity(a AND 0x07) XOR parity(b AND 0x31)
Pr[h6 = q] = 369/512 = 72,0703125 %
```

Cette probabilité est exacte pour un triplet uniformément distribué ; elle
ne signifie pas que l'on peut prédire un bit du chiffré final avec cette
probabilité. Le contexte, les positions et les valeurs internes sont ici connus
de l'expérimentateur. L'accès à un tel oracle interne n'est pas une API publique.
Le calcul Rust réel de `feedback_diffusion::apply`, importé sans modification
dans un harnais temporaire à trois octets, a également été exécuté pour tous
les triplets : même histogramme et même corrélation `-113/256` avec la parité
non complémentée. Le WASM utilise ce même composant Rust ; aucune mesure interne
spécifique au binaire WASM n'est revendiquée pour cette analyse.

**Lien avec les quelque 40 % observés.** Si `p(a,b)` est la fréquence de `h6=1`
en faisant varier `u`, deux états `u,u'` uniformes indépendants, avec les mêmes
`a,b`, donnent une probabilité de différence `2p(a,b)(1-p(a,b))`. La moyenne
exacte sur `(a,b)` vaut :

```text
E[2p(1-p)] = 3277/8192 = 40,00244140625 %
```

En imposant `u != u'`, la valeur devient `3277/8160`, soit 40,1593 %. Ce modèle
explique le mécanisme et l'ordre de grandeur ; l'indépendance des deux états
internes n'est pas démontrée pour les paires du pipeline. Il ne faut donc pas
présenter cette fraction comme une probabilité SAC exacte du premier tour.

Un corpus distinct de **16 384 entrées** confirme le biais dans le pipeline :

| Bit d'entrée modifié | Bit 158 après un tour : corpus initial | Nouveau corpus |
|---|---:|---:|
| 0 | 39,2578 % | 39,8315 % |
| 7 | 39,7949 % | 39,9780 % |
| 256 | 41,0400 % | 39,7461 % |
| 511 | 39,4531 % | 39,8865 % |

Le nouveau seuil conservateur est 2,3789 points, avec le même budget maximal
de 565 686 hypothèses et alpha 0,01. Douze alertes apparaissent au premier tour :
les bits 155, 158 et 159 pour chacune des quatre différences d'entrée. Le corpus
plus grand détecte aussi les biais plus faibles des bits voisins. Au deuxième
tour, aucune alerte SAC et un biais maximal de 1,2878 point ; au huitième tour,
aucune alerte SAC et un biais maximal de 1,4099 point. Ces nouvelles mesures
portent sur ce seul calendrier à huit tours, sans nouvelle conclusion sur tous
les calendriers ni sur le minimum de six tours. Elles ne remplacent pas les
autres sondes de la campagne précédente.

**Portée et suite logique.** Le couplage aller/retour de la diffusion présente
une faiblesse locale de dépendance aux entrées pour ces paramètres. Le calendrier
termine ce tour par diffusion puis shuffle, ce qui conserve le biais jusqu'à
sa frontière. Davantage de permutations finales ne changerait pas le résultat.
Une éventuelle correction doit analyser ce couplage et la composition avec les
couches non linéaires ; ajouter des rotations aléatoires ou filtrer ce seul
exemple ne suffit pas à établir une garantie. Aucun changement de primitive,
de calendrier, de version ou de format n'est appliqué ici. Une borne sur la
composition multi-tour reste à établir ; la démarche de comptage des S-box
actives et d'analyse des chemins est notamment décrite dans la proposition
primaire [Rijndael, §8.2](https://csrc.nist.gov/CSRC/media/Projects/Cryptographic-Standards-and-Guidelines/documents/aes-development/Rijndael-ammended.pdf).

Reproduction, avec le build CJS correspondant à 6.2.0 déjà présent :

```bash
node __test__/feedback-bias-analysis.mjs
```

Ce diagnostic de recherche recapture les paramètres du vrai moteur, énumère
le modèle réduit, le compare au composant TS sur 65 536 entrées et reproduit
les corpus initial et distinct sur les tours 1, 2 et 8. Il exécute 102 400
évaluations de blocs complets, hors préparation et vérifications de l'évaluateur.
Il émet ses résultats et les empreintes des sources en JSON ; il ne fait pas
partie des exports ni des tests bloquants de livraison. Le moteur, le calendrier
et l'évaluateur existant conservent leurs empreintes ci-dessous.

| Source du diagnostic | SHA-256 |
|---|---|
| `src/internal/feedback-diffusion.ts` | `397cd335dd134521e4170d727335491614acd4386e8b706fbe329bded1cafdd1` |
| `rust/src/feedback_diffusion.rs` | `4cc25c749f7977a1eadc9fbfd3ab203d4befc1eaa81b385dde8656213a83a9d8` |
| `__test__/feedback-bias-analysis.mjs` | `d91f9e1793bddda33f63546bb0e0ccf555b734f611bcd00b12f1e88734ce25e0` |

### Prototype préparatoire : diffusion Feistel/KMAC

**Périmètre historique : prototype évalué avant intégration dans la version 7.0.0.**
Les mesures ci-dessous concernent ce prototype ; les contrôles de la livraison
figurent dans la section 0x0309. La solution retenue remplace le composant `diffusion` par un Feistel équilibré à
**huit micro-tours fixes**, alimenté par KMAC256. Aucune option de substitution
locale n'est proposée. Les huit micro-tours appartiennent à cette transformation ;
ils ne remplacent pas les 6–9 tours externes ni les 7–13 étapes par voie/tour.
Les voies de clés, les S-box dynamiques existantes, la rotation/MDS, les diagonales,
les shuffles, le masquage et la dispersion IV/sel restent dans l'architecture.

Le mécanisme aller/retour responsable de l'identité précédente est retiré du
composant proposé. Il n'y a plus de retenues d'addition ni de rotation d'octet
dans cette diffusion. Chaque fonction interne absorbe une moitié entière du
bloc et produit un masque de la même longueur.

Pour un bloc de `n` octets, `64 <= n <= 4096`, multiple de 64 :

```text
L, R = les deux moitiés de n/2 octets
K0 || ... || K7 = KDF_KMAC(256 octets, domaine-clés,
                         [liaison-du-bloc, n], clé-de-l'étape)

Pour i = 0..7 :
    F_i(R) = KDF_KMAC(n/2 octets, domaine-fonction, [n, i, R], Ki)
    (L, R) = (R, L XOR F_i(R))
```

Les transcriptions utilisent l'encodage PAE et les domaines distincts de XGEN.
La liaison correspond au flux déjà dérivé pour l'étape et le bloc ; elle dépend
du contexte de message, de la voie, du tour, de la position de l'étape et de
l'enchaînement des blocs. Le nombre interne huit est fixé dans les domaines,
la taille apparaît dans les deux dérivations, et l'indice interne apparaît dans
chaque fonction. La génération des huit clés coûte une seule expansion de 256
octets. Les clés occupent des segments disjoints ; leur indépendance
cryptographique est une hypothèse sur la dérivation, pas une conséquence de
leur seule séparation mémoire.

L'inverse utilise `i = 7..0` et
`(L, R) = (R XOR F_i(L), L)`. Cette réversibilité est exacte pour toute fonction
`F_i`, sans exiger d'inverser KMAC. La résistance cryptographique, elle, dépend
du caractère pseudorandom des fonctions et de leur séparation. Les indices
mémoire du noyau de Feistel ne dépendent que des tailles et des compteurs publics ;
cela ne certifie pas le temps constant du runtime, de KMAC ou du reste de XGEN.

**Fondement classique et quantique.** Les résultats de Luby–Rackoff fournissent
un argument de permutation pseudorandom forte pour quatre tours avec des
fonctions pseudorandom indépendantes, sous leur modèle. Voir la formulation
dans [Ramzan–Reyzin, théorème 1](https://www.cs.bu.edu/~reyzin/papers/roundsec.pdf).
Les huit tours retenus ne sont pas déduits d'un pourcentage d'avalanche.
[Carolan, *Compressed Permutation Oracles*, théorème 6.5](https://arxiv.org/pdf/2509.18586)
établit un résultat quantique pour sept tours de Feistel avec des fonctions
aléatoires indépendantes. Une huitième ronde indépendante n'enlève pas la
pseudorandomness du composant, par composition avec une permutation indépendante.
Transposer cet argument à des clés dérivées et à KMAC exige néanmoins des
hypothèses de PRF résistante aux requêtes quantiques et une réduction explicite.

La borne quantique citée est asymptotique et peu serrée :
`O(q^3 / N^(1/4))`, où `N` est le nombre de blocs possibles. Pour un bloc de
64 octets, `N = 2^512`. **Elle ne permet pas d'annoncer 128 bits de sécurité
quantique pour cette proposition**, et une borne peu serrée n'est pas une
attaque de coût correspondant. La sécurité de la composition XGEN, ses tags,
les domaines multiples et le cas des clés compromises restent à établir.
Il faut distinguer calcul quantique avec accès classique aux API et accès en
superposition à un oracle secret ; voir
[Kaplan et al., *Quantum Differential and Linear Cryptanalysis*](https://arxiv.org/abs/1510.05836).
Ni la longueur des clés ni l'imprévisibilité du calendrier ne dispensent de
cette analyse.

**Mesures du prototype.** Les six contextes synthétiques précédents ont été
recapturés dans le moteur réel. Les paramètres et les ordres ont été gelés,
puis seules les occurrences de `diffusion` ont été remplacées dans les deux
premiers tours. Corpus distinct : 4 096 entrées SHAKE256 par contexte,
étiquetées `solution:holdout:<contexte>:<indice>`, avec quatre différences aux
bits `0`, `7`, `bits/2` et `bits-1`. Cela représente **122 880 évaluations de
préfixes pour Feistel**, en plus des témoins. Le seuil SAC conservé est
4,6621 points, budget conservateur de 270 336 hypothèses, alpha 0,01.

| Contexte | Biais SAC maximal, tour 1 | Biais SAC maximal, tour 2 | Alertes Feistel |
|---|---:|---:|---:|
| 64/32/A | 3,0273 points | 2,8076 points | 0 |
| 64/32/B | 3,1738 points | 2,7588 points | 0 |
| 128/32/A | 3,4668 points | 2,9053 points | 0 |
| 128/32/B | 2,9541 points | 3,7109 points | 0 |
| 512/64-32-64/A | 2,9541 points | 3,3691 points | 0 |
| 512/64-32-64/B | 3,3203 points | 3,1006 points | 0 |

Dans le témoin 64/32/A, le composant actuel produit sept alertes avec ce nouveau
corpus et ce seuil. Le bit 158, pour la différence d'entrée au bit 0, change
dans 40,0879 % des cas ; avec Feistel, 50,2930 %. Aucun gain de sécurité en bits
ni absence générale de biais ne découle de cette disparition dans les sondes.
Les statistiques du chiffrement complet, les chemins différentiels/linéaires,
les comportements adverses et l'interopérabilité de la future suite restent
à vérifier après intégration. Le prototype n'a pas été porté en Rust/WASM.

Le [prototype conservé](__test__/feedback-feistel-prototype.mjs) correspond
octet pour octet au candidat testé sur 24 contrôles de 64, 128 et 512 octets.
Son auto-test couvre 12 allers-retours de 64 à 4 096 octets, le déterminisme
à contexte fixé, la séparation des liaisons, la conservation des entrées et
l'effacement des clés suivies. Exécution :

```bash
node __test__/feedback-feistel-prototype.mjs
```

SHA-256 : `991c6164916447305a0fa7701556c54a0b78e5b549eeb529850992cba2c17739`.
Ce fichier de recherche est exclu des exports et du package distribué.

**Coût et conditions d'intégration.** Un essai Node 24.18.0 avec une clé de
32 octets et trois répétitions mesurées après chauffe donne :

| Clair | Tours externes dérivés | Encodage 6.2.0, médiane | Prototype Feistel, médiane |
|---|---:|---:|---:|
| 1 016 octets | 6 | 66,18 ms | 74,85 ms (+13,10 %) |
| 4 088 octets | 9 | 334,25 ms | 393,15 ms (+17,62 %) |

Il s'agit de mesures locales indicatives. Le prototype n'intègre pas encore
les compteurs et pauses supplémentaires ; ces chiffres ne prédisent donc ni
la latence définitive ni les capacités maximales. Par occurrence et bloc de
`n` octets, la dérivation propre à la diffusion passe de **1 à 9 appels KMAC**.
Avec les transcriptions du prototype, ses entrées/sorties comptées passent de
`5n + 8` à `9n + 392` octets, hors encodage interne PAE et appels communs au
pipeline. La mémoire des clés vaut 256 octets et l'espace de travail reste `O(n)`.

La version 7.0.0 intègre maintenant ce mécanisme sous la suite 0x0309, avec ses
propres domaines, budgets et vecteurs. Les tests et capacités de cette livraison
sont décrits plus haut. Aucun mode affaibli, retirage de calendrier ou relèvement
des plafonds n'accompagne cette intégration ; les chiffrés 0x0308 restent incompatibles.

Empreintes SHA-256 du moteur et du calendrier utilisés :

```text
src/gen-symetric.ts
4053c32c000d7cedb256e6bc6ccd84bb6050eb056e10ef2ccb72e2842ae4ce4d
src/internal/round-schedule.ts
30212e0c300e07dc2a4badbc97db017edb11e223d8f9870dc2975ef7d8280683
__test__/helpers/fixed-pipeline.js
3728d103293417ff00944e739ef4ab6554d3d7c539255b0405e626b29ae15b88
__test__/cryptanalysis-screen.mjs
d5f502e980e1b66918d296fd403df45ad29f69cb8b328b668b1e2ffb623ff70e
```

Les chiffres ci-dessus sont des observations de non-régression à corpus fini.
Ils n'établissent ni une marge cryptanalytique à six tours, ni un gain de sécurité
par rapport à 0x0307, ni une garantie constant-time ou N-of-N.

Les mesures ci-dessous sont historiques et ne doivent pas être attribuées à 0x0308.

## Analyse avancée de la suite 0x0307 — 5 novembre 2026

Campagne des 4–5 novembre 2026. Périmètre : moteur 6.1.0 du commit `a0131f8`,
Node 24.18.0, cœurs JavaScript
et Rust compilé en WASM. Les ajouts de cette campagne sont des tests et de la
documentation ; les algorithmes, les paramètres et les formats restent ceux
de cette livraison. Les résultats statistiques ci-dessous concernent le
pipeline JavaScript ; les tests adverses d'authentification exécutent les deux
moteurs. Ils ne sont pas une certification ni une cryptanalyse exhaustive.

### Propriétés mathématiques locales

| Composant | Propriété établie et portée |
|---|---|
| S-box | `S(x) = B(inv(A(x) XOR a)) XOR b`. Les matrices binaires `A` et `B` sont des produits d'additions de lignes distinctes, donc toujours inversibles. Les translations et l'inversion dans GF(256), avec `inv(0)=0`, sont bijectives. Toute S-box ainsi construite est une permutation. |
| Différentiel de S-box | Une transformation affine inversible permute les lignes/colonnes non nulles de la DDT de l'inversion. L'uniformité différentielle est donc 4 : maximum local de `4/256` pour une différence non nulle. |
| Linéaire de S-box | L'équivalence affine conserve les amplitudes de Walsh : maximum 32, non-linéarité 112, degré algébrique 7. Cela ne borne pas les corrélations à travers plusieurs tours. |
| Rotation/MDS | `C[i,j] = 1 / (i XOR (16+j))`, avec deux ensembles disjoints de 16 éléments distincts. La formule du déterminant de Cauchy rend tous les mineurs carrés non nuls. Le nombre de branchement en octets est 17 dans chaque tuile de 16 octets, également après les rotations de bits qui préservent les octets nuls/non nuls. |
| Feedback | Chaque récurrence, pour le précédent fixé, compose XOR, addition modulo 256 et rotation inversibles. Chaque parcours est triangulaire et inversible ; leur composition l'est aussi. Cela ne prouve pas sa résistance différentielle. |
| Calendrier | Chaque voie/tour contient les neuf familles une fois, dont une seule substitution. La racine lie le contexte, la voie et le tour. Le catalogue et les 80 profils ont été comparés à une énumération indépendante des 9! permutations. |

Les 13 tests existants de composants, racines et calendriers ont été réexécutés
avec succès : notamment les 65 536 produits de GF(256), les DDT et spectres de
Walsh complets sur huit S-box, et tous les rangs des profils du calendrier.
La campagne ajoute **12 tables BCT complètes** : pour chaque S-box sélectionnée,
les 255 × 255 différences non nulles et les 256 entrées sont examinées.
L'uniformité boomerang mesurée vaut **6** dans les 12 cas. Cette propriété locale
est cohérente avec l'équivalence affine à l'inversion ; elle ne constitue pas
une borne sur une attaque boomerang du chiffrement complet.

Une restriction algébrique demeure : la matrice MDS isolée vérifie
`C² = 0x5a · I`. Deux applications isolées reviennent à une multiplication
indépendante de chaque octet. Le pipeline réel intercale rotations, substitutions
et autres opérations ; ce constat n'est donc pas une attaque complète, mais
interdit d'additionner naïvement les garanties de diffusion de plusieurs couches.

### Sondes différentielles, linéaires et à plusieurs entrées

Le [banc reproductible](__test__/cryptanalysis-screen.mjs) capture les paramètres
d'une vraie exécution, puis fixe clés, IV, sel, nonce, calendrier et flux de bloc.
Son [évaluateur](__test__/helpers/fixed-pipeline.js) réutilise les noyaux réels ;
les permutations sont préparées une fois. Chaque étape est comparée au moteur
sur la trace capturée, sur zéro, sur `FF` et sur une entrée non périodique.
Les sorties des sept tours sont également comparées à la trace réelle.

Le périmètre est la permutation d'un bloc brut, après le masque d'entrée et avant
celui de sortie, sans framing, tags ni insertion IV/sel dans les mesures. Les
versions à moins de tours sont des **préfixes du calendrier à sept tours**,
pas de nouvelles suites disponibles dans l'API. Les entrées et clés du banc
sont synthétiques, déterminées par SHAKE256 et des labels publics.

Trois profils, chacun sous deux contextes A/B : bloc de 64 octets avec une clé
de 32 octets, bloc de 128 octets avec une clé de 32 octets, bloc de 512 octets
avec un maître de 64 octets et deux sous-clés de 32 et 64 octets.

| Contrôle | Volume et résultat |
|---|---|
| Évaluations | **132 096 blocs**, donnant chacun sept états intermédiaires, hors préparation et vérification de l'évaluateur. |
| Différences d'un bit | **98 304 paires** : 4 différences prédéfinies × 4 096 entrées × 6 contextes. Tous les bits de sortie sont mesurés pour ces quatre différences ; tous les bits d'entrée ne sont pas couverts. |
| Moyenne finale des bits modifiés | De **49,9651 % à 50,0135 %** suivant le contexte. |
| Avalanche par bit | Plus grand écart final à 50 % : **3,4912 points**. Seuil de signalement : **4,7255 points**. Aucune alerte. |
| Dépendances de sortie | 64 paires de bits prédéfinies par différence ; les quatre fréquences conjointes sont mesurées. Aucune alerte. Cela ne teste pas toutes les dépendances ni toutes les paires possibles. |
| Relations linéaires | 65 couples de masques prédéfinis par contexte, dont la parité globale. Plus grande corrélation absolue empirique sur tous les tours : **0,0557**, sous le seuil **0,0945**. Aucune borne sur tous les masques n'en découle. |
| Différences par octet | 24 576 cases de fréquences sur quatre octets de sortie au dernier tour. Maximum : **33/4 096**, seuil de signalement **43/4 096**. Aucun dépassement. |
| Différences d'ordre deux | **768 parallélogrammes d'entrées**, observés aux sept tours. Aucun XOR global nul. |
| Structures intégrales | **24 ensembles de 256 entrées** faisant varier un octet. Aucun XOR global nul ; 0 à 5 octets individuellement équilibrés selon le tour et le contexte. Ces occurrences locales ne sont pas des attaques. |
| Témoin faible | Une bijection affine dense atteint **50,4822 %** d'avalanche moyenne, alors que ses dérivées sont constantes et celles d'ordre deux nulles. Le contrôle d'ordre deux retrouve cette faiblesse. |

Les seuils sont fixés avant la mesure. Pour les 439 978 comparaisons binaires,
conjointes et linéaires, le seuil absolu est
`sqrt(ln(2H/0,01)/(2N))`, avec `H=439978` et `N=4096` : borne de Hoeffding
et union des événements. Les 24 576 cases différentielles par octet utilisent
séparément une borne supérieure de Chernoff/KL à `p=1/256`, avec budget 0,01.
Ces calibrations supposent des observations idéales uniformes indépendantes
entre essais ; les expériences emploient un corpus pseudorandom déterministe.
La correction ne suppose pas l'indépendance entre les différents masques testés.
**Un écart inférieur au seuil n'est ni une preuve de nullité du biais ni une
borne de sécurité en bits.** Les faibles biais et les masques non testés restent
hors de portée de cette campagne.

**Les préfixes à un tour passent aussi ces sondes dans les six contextes.**
L'absence d'alerte jusqu'à sept tours ne permet donc pas de mesurer la marge
cryptanalytique ni de déterminer un nombre minimal sûr de tours. Aucune attaque
de récupération de clé, recherche exhaustive de trails différentiels/linéaires,
analyse complète de leurs regroupements, ou réduction IND-CCA n'est fournie.

### Authentification, clés voisines et comportements de protocole

Les [tests adverses](__test__/security-boundaries.test.mjs) exécutent les API JS
et Rust/WASM sur quatre configurations : une ou trois clés, sel intégré ou
externe. Chaque enveloppe témoin se déchiffre dans les deux sens entre moteurs.

- **12 800 mutations d'un bit**, couvrant tous les bits de quatre enveloppes ;
- **1 600 troncatures**, couvrant toutes leurs longueurs plus courtes ;
- **48 cas** supplémentaires d'extension, de greffe de champs provenant d'une
  autre enveloppe valide, ou d'AAD erronée/absente ;
- **1 536 clés voisines**, couvrant chaque bit du maître et des sous-clés des
  profils `[32]` et `[64,32,64]`, les autres clés restant correctes ;
- **22 cas** supplémentaires de clé, ordre/nombre de sous-clés, pepper, AAD
  statique ou sel externe incorrects.

Soit **16 006 rejets par moteur**, aucun cas accepté. Pour les enveloppes/AAD
altérées et les clés voisines, les observateurs JS confirment zéro extraction,
zéro préparation du calendrier et zéro passage dans le pipeline. Des témoins
valides vérifient que ces observateurs voient effectivement les trois phases.
Les tests WASM vérifient le rejet public `E_AUTHENTICATION`, sans observation
interne de ces phases.

Exception de séquencement explicite : avec les bonnes clés et un **sel externe
erroné**, le gate reste valide, car sa dérivation ne dépend pas de la valeur
du sel. L'échec est détecté à l'engagement `J`, après une extraction de l'IV
et **avant le calendrier et le pipeline**. Aucun clair n'est restitué. Le gate
authentifie l'enveloppe avant extraction ; il ne valide pas à lui seul toute
la configuration locale du décodeur.

Le rejeu d'une enveloppe valide est accepté par les deux moteurs : la primitive
est sans état anti-rejeu. La répétition de tout l'aléa du message, forcée
uniquement dans le test JS, reproduit la même enveloppe pour le même clair/AAD.
Ce test ne modélise pas la seule répétition du nonce avec un IV/sel encore frais.

### Garanties restant conditionnelles ou ouvertes

Le modèle pertinent suppose des clés secrètes à entropie suffisante, un aléa
fiable, et un adversaire connaissant la construction, pouvant demander des
chiffrements et soumettre des enveloppes au décodeur. La longueur et les
caractéristiques documentées de l'enveloppe restent observables. Il faut
distinguer la confidentialité, l'intégrité et la résistance aux canaux auxiliaires.

KMAC256 est une primitive standardisée ; sa sécurité ne prouve pas celle de
XGEN. Dans un modèle idéal de tags de 512 bits, deviner un tag inédit en `v`
tentatives contribue `v/2^512`. Une borne réelle devrait **ajouter et borner**
les avantages contre les dérivations et la composition. Le document ne fournit
pas ces réductions et n'attribue pas 512 bits de sécurité à XGEN.
[Référence KMAC : NIST SP 800-185](https://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.800-185.pdf).

Le rejet des 1 536 clés voisines établit une dépendance sur ces exemples, pas
une preuve N-of-N lorsque toutes les clés sauf une sont compromises. En
particulier, lorsque le maître est connu, le mélange final de `keyCommit`
utilise une clé de KMAC connue et des engagements de sous-clés éventuellement
inconnus : la propriété PRF sous clé secrète ne suffit pas, à elle seule, à
démontrer ce cas. Cela identifie une obligation de preuve, pas une récupération
de clé démontrée. Les clés malicieusement corrélées, la sécurité multi-utilisateur
et les collisions/réutilisations de contextes demandent aussi des analyses propres.

Le calendrier choisit parmi **1 440 ordres**, soit au plus `log2(1440) ≈ 10,49`
bits de choix par voie/tour avant les restrictions de frontière. Il s'agit
d'une diversification dérivée des secrets, pas d'entropie indépendante ajoutée
à leur sécurité. Les 63 étapes par voie contiennent sept couches de substitution ;
elles ne constituent pas 63 tours comparables à ceux d'un autre chiffrement.

L'absence de temps constant global est confirmée par lecture des deux moteurs :
indexation de S-box et de `permute` par des valeurs secrètes, sélection du
calendrier, placement. Le réseau shuffle ne supprime pas ces autres accès.
Aucune mesure de temps sous Node, ni la compilation Rust/WASM, ne serait une
preuve contraire. Cette campagne ne quantifie pas leur exploitabilité.

Conclusion : aucune nouvelle attaque complète ni régression fonctionnelle
observée dans ce périmètre. Les garanties locales sont précises et les rejets
d'enveloppes ont été renforcés par des tests adverses. **La résistance globale
à sept tours, un niveau de sécurité en bits et la propriété N-of-N restent
à établir.** Les tests statistiques ne remplacent pas la cryptanalyse,
comme le précise aussi [NIST SP 800-22](https://csrc.nist.gov/pubs/sp/800/22/r1/upd1/final).

### Reproduction

Après `npm run build:package` :

```bash
node --test --test-isolation=none __test__/algebraic-components.test.js __test__/round-keys.test.js __test__/round-schedule.test.js
node --test --test-isolation=none __test__/security-boundaries.test.mjs
node __test__/cryptanalysis-screen.mjs
```

Le dernier programme émet ses résultats JSON sur stdout et sa progression sur
stderr ; il termine avec le code 2 en cas d'alerte à sept tours. La variable
`XGEN_SCREEN_SAMPLES` permet de choisir de 1 024 à 65 536 essais par contexte ;
les résultats de cette section utilisent **4 096**, sans modification des
seuils après observation. Augmenter le nombre d'essais augmente aussi la durée.
Les préfixes à moins de tours sont rapportés même s'ils déclenchent une alerte.
Les artefacts Android, les fuites physiques et les environnements de production
ne sont pas testés par ces commandes.

Empreintes SHA-256 de la campagne :

| Fichier | Empreinte |
|---|---|
| `src/gen-symetric.ts` | `9b15ae139b0ffb9042916788f0450fef500a24bc5ea03736bbe3f73a89cbf6a5` |
| `bin/index.cjs` | `f8ae12f6ac43ac3438db7536b828bc118fa2737fe47930b9caee7981b6c22e1a` |
| `__test__/cryptanalysis-screen.mjs` | `0b08043c35d35aae68db607fe020e8ca9b0f6da939507fe7f7bc90b86aa34f8c` |
| `__test__/helpers/fixed-pipeline.js` | `db087293d6203c2c25be2a0a2889b24e637d1feb5f73eea5a021e85e012434e0` |

### Vérifications historiques du durcissement V2

Ces résultats ont été obtenus avant le changement de version. Le
[rapport Android 3.0.0](rust/android/VALIDATION.md) décrit également une campagne
historique et ne vaut pas validation de l’AAR 6.1.0.

- 33 tests JS réussis, dont le contrôle de la limite de 32 tirages ;
- 38 tests Rust réussis, dont les quatre tests d’interopérabilité et les
  vecteurs NIST existants ; trois tests préexistants nécessitant Bouncy Castle
  1.85.2 restent ignorés par la suite standard ;
- typage TypeScript, builds CJS/ESM, contrôle du format Rust, Clippy avec
  `-D warnings` et compilation Rust sans les features par défaut réussis ;
- contrôle ESM sur un vecteur figé et le rejet du seed public réussi.

Un aller-retour supplémentaire V2 de 64 Kio, clé maître de 32 octets sans
sous-clé, a réussi sous Node.js 24.18.0. Pour ce tirage, le chiffrement a
engagé 318 554 appels KMAC, 49 272 260 octets comptabilisés et 15 962 112
unités de parcours. Il a pris environ 14,6 secondes pendant l’exécution
concurrente d’autres tests ; cette observation ne constitue pas un benchmark
isolé. Les timers ont continué à s’exécuter. Le coût de calcul du concept
demeure donc une contrainte malgré l’exécution coopérative.
