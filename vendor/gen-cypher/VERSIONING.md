# Gen Cypher — versions et compatibilité

La livraison **7.0.0**, suite **`0x0309`**, dérive **6 à 9 tours par message**
et **7 à 13 étapes par voie/tour**. Elle remplace le feedback aller/retour par
une diffusion Feistel/KMAC à **huit micro-tours fixes**. Elle conserve S-box, MDS,
shuffle, diagonales, les voies indépendantes, les deux phases de dérivation,
le placement IV/sel et les authentifications. Les transcriptions changent par
rapport à 6.2.0 : les anciennes données nécessitent une migration explicite.
La variabilité n'établit pas une sécurité supérieure. Le minimum de six tours,
la composition variable et ses fuites temporelles restent à analyser.

Les signatures d’API, protocole et ABI **3** restent stables. Le wrapping garde
sa **révision 5** : son format ne change pas, mais sa KDF et ses engagements sont
liés à la nouvelle suite. Aucun lecteur automatique des anciennes suites n’est activé.

## Contrat de version

| Surface | Identifiant | Source |
|---|---|---|
| npm et lockfile | `7.0.0` | [`package.json`](package.json) |
| Crates Rust, JNI et WASM | `7.0.0` | [`rust/Cargo.toml`](rust/Cargo.toml), manifests enfants et lockfile |
| Artefact Android | `com.ogentechnologies:gen-cypher-android:7.0.0` | [Gradle](rust/android/library/build.gradle.kts) |
| Symétrique | Version `0x03`, suite `0x0309` (`777`) | [TypeScript](src/gen-symetric.ts), [Rust](rust/src/lib.rs) |
| KDF et en-tête implicite | `xgen:v3:…`, KDF `v3`, format `[3, 0]` ; suite incluse dans le PAE | [KDF Rust](rust/src/primitives.rs) |
| Fichier / manifeste | `XGF3` / `XGM3`, version fichier `3`, suite `0x0309` | [TypeScript](src/gen-file.ts), [Rust](rust/src/file.rs) |
| Wrapping ML-KEM | Révision `5`, domaine `xgen:v5:pq-keywrap:hidden-header`, labels `pq:keywrap:…:v5` | [Rust](rust/src/post_quantum.rs) |
| Navigateur | ABI `3`, suite `0x0309`, entrée `/wasm`, crate `gen-cypher-wasm-v3` | [guide WASM](rust/wasm/README.md) |
| Android | JNI ABI `3`, extension PQ `3`, namespace Kotlin `.v3`, `libgen_cypher_android_v3.so` | [guide Android](rust/android/README.md) |
| Persistance native | `GCSL` version `3`, Keystore `GCK3` version `3` | [vault](rust/src/vault.rs) |
| CLI | `gen-cypher 7.0.0` ; options fichier `v3` | [CLI](rust/src/bin/gen-cypher.rs) |

Les huit premiers octets d’un fichier de la suite courante sont
`58 47 46 33 03 03 03 09` : magic `XGF3`, version fichier, version symétrique,
puis suite big-endian. L’en-tête conserve ses 64 octets. L’enveloppe symétrique
brute garde un en-tête implicite, sans marqueur public fixe de suite ; son
routage relève du contexte du consommateur. Un échec d’authentification ne
déclenche aucune tentative avec un autre algorithme.

## Calendrier et diagonales de la suite 0x0309

La 7.0.0 utilise `0x0309` ; les suites `0x0303`, `0x0304`, `0x0305`, `0x0306`, `0x0307` et `0x0308`
restent des archives distinctes. Les modules [TypeScript](src/internal/diagonal-shift.ts) et
[Rust](rust/src/diagonal_shift.rs) implémentent `diagonal-up-right` et
`diagonal-up-left`. Le moteur Rust fournit aussi cette exécution à WASM et JNI.
Aucune nouvelle option d’API n’est nécessaire.

Pour `n` octets, lire une grille rangée par lignes, de huit colonnes et `H=n/8`
lignes. Toutes les lignes appartiennent au même bloc, sans découpage en tuiles
de 64 octets. Accepter `16 <= n <= 4096`, multiple de 16, y compris les derniers
blocs ; rejeter toute autre longueur interne. Les coordonnées commencent à zéro.

```
haut droite : (r, c) -> ((r - d) mod H, (c + d) mod 8)
haut gauche : (r, c) -> ((r - d) mod H, (c - d) mod 8)
P = ppcm(H, 8)
d = 1 + OS2IP_BE(matériau) mod (P - 1)
```

Le modulo est mathématique, positif. L’inverse change les signes des déplacements.
Sur une grille 8×8, le déplacement 2 envoie l’octet `(7,0)` vers `(5,2)` à droite
ou `(5,6)` à gauche. Toute position se déplace, mais des octets égaux peuvent
conserver une apparence identique. Ces permutations ne créent aucune entropie
et ne constituent pas seules une diffusion des valeurs.

Le matériau contient 32 octets, dérivés sous la `streamKey` de l’étape avec
`diagonal:shift:up-right:3` ou `diagonal:shift:up-left:3` et les parties
`[ksBlock, u64le(n)]`. Le flux de bloc lie déjà voie, tour, étape, indice de bloc,
longueur, contexte message et chaînage. La KDF commune lie aussi `0x0309`.
La réduction big-endian traite exactement 256 bits, par soustraction et sélection
masquée, sans division ou boucle de rejet secrète. Pour une entrée uniforme,
le biais est inférieur à `2^-245` pour toutes les dimensions admises.

Le calendrier utilise les neuf identifiants canoniques, dans cet ordre :
`rotate`, `substitute`, `xor`, `permute`, `addition`, `diffusion`, `shuffle`,
`diagonal-up-right`, `diagonal-up-left` (indices 0 à 8).

### Nombres, couverture et racines

`choice(label, parts, key, bound)` dérive une graine KMAC de 32 octets,
instancie le flux `slots:stream:*` existant et tire un entier de `[0,bound)`
par rejet u64, au plus 32 essais. Graine et flux sont effacés. Les quatre
usages suivants ont des domaines distincts :

```text
R = 6 + choice("sched:rounds:count:3", [N, u64le(frameLen), u64le(bodyLen)], C, 4)
R_v,r = KDF(64, "sched:round:root:3",
            [scheduleContext, u64le(v), u64le(s+1), u64le(r),
             u64le(R), u64le(7), u64le(13)], K_v)
count_v,r = 7 + choice("sched:steps:count:3",
                       [scheduleContext, u64le(r), UTF8(tag)], R_v,r, 7)
pair_v = choice("sched:coverage:3", [scheduleContext, u64le(v)], K_v, 6)
```

`C` est l'engagement multivoie existant `keyCommit`. Le nombre `R` peut donc
être recalculé sans IV/sel, et entre dans `paramsBlock` authentifié par le gate.
Il n'est pas transporté en clair. La vérification du gate précède toujours
l'extraction et la préparation du calendrier. Aucune option publique ne permet
de choisir un nombre plus bas.

`K_v` est la racine de calendrier de la voie, après binding maître/sous-clés.
`v=0` désigne le maître, les sous-clés vont de 1 à s. Le tag est `base` ou
`sk{v-1}`. Le contexte PAE contient, dans l'ordre : suite, version,
`independent-schedule-lanes`, `u64le(R)`, largeur configurée, largeur de travail,
longueur du frame, nombre de sous-clés, N, IV, sel et pepper de session.
Les dimensions sont encodées en u64 little-endian. Chaque racine de tour est
effacée après préparation, avant traitement des blocs, y compris sur erreur.

Chaque voie/tour contient `rotate`, `substitute`, `xor`, `addition`, `diffusion`.
La sélection de couverture parcourt les paires `[3,6]`, `[3,7]`, `[3,8]`,
`[6,7]`, `[6,8]`, `[7,8]`. Les tours pairs utilisent la paire choisie ; les
impairs son complément parmi `[3,6,7,8]`. Ainsi toutes les familles apparaissent
sur **chaque paire de tours consécutifs de la même voie**, même à sept étapes.
À huit étapes, choisir uniformément un des deux déplacements restants.
À partir de neuf étapes, inclure les neuf familles.

### Ordre et insertions

Les modules [TypeScript](src/internal/round-schedule.ts) et
[Rust](rust/src/round_schedule.rs) maintiennent ces contraintes :

- aucune famille identique adjacente, même aux frontières de voies, tours et blocs ;
- une diagonale est suivie de `rotate`, `substitute` ou `diffusion` dans sa voie ;
- une diagonale ne termine jamais une voie ;
- une paire adjacente `substitute → rotate` apparaît dans chaque voie/tour.

Onze sous-ensembles publics de sept à neuf familles satisfont les exigences de
couverture. Leurs permutations admissibles sont énumérées lexicographiquement
une fois, avec 80 profils de frontières par sous-ensemble. Le sous-ensemble
complet possède 1 440 ordres. Aucun secret n'est mis en cache. La graine d'ordre
`sched:sequence:{tag}:r{r}:3`, sous `R_v,r`, lie `[scheduleContext, u64le(r),
UTF8(tag), u64le(count_v,r)]`. Un tirage choisit le rang compatible.

Pour dix à treize étapes, ajouter une à quatre occurrences. Énumérer chaque
famille, puis chaque interstice de gauche à droite, retenir les insertions
respectant les contraintes, et tirer uniformément une insertion admissible.
Ne pas répéter une famille déjà ajoutée : chaque famille apparaît au plus deux
fois. La construction est bornée ; aucun calendrier complet n'est retiré.
Les domaines `prep:*` et les labels `variable:{family}:r{r}:{tag}:i{i}` lient
famille, indice, voie et tour : une répétition n'utilise pas le même matériau.

Ces choix ne sont pas uniformes sur l'ensemble des calendriers complets.
Les nombres et ordres peuvent se répéter. Les parcours variables et les index
secrets ne garantissent pas le temps constant ; le temps d'exécution peut
révéler une partie du calendrier. Les 42 à 117 étapes par voie/bloc ne constituent
pas un niveau de sécurité, ni une preuve d'absence d'annulations algébriques.
Les garanties locales des S-box et de la MDS restent inchangées. La diffusion
Feistel est décrite séparément ci-dessous.

L’ancienne KDF `sched:diagonal:placement:3` et son choix de deux tours parmi dix
sont supprimés. Les étapes diagonales préparent seulement les clés de flux et
de mélange, sans masques, S-box ou permutation inutilisés. Leurs dérivations de
distance restent séparées de la dérivation du calendrier. Ces contraintes de
composition ne constituent pas une preuve de sécurité supplémentaire.

L’exécution fait `ceil(log2(P))` passes, au maximum onze. Chaque passe lit les
sources fixes correspondant au déplacement `2^bit` dans les deux directions et
la position initiale, puis sélectionne par masques la direction et l’activation.
Toutes les passes s’exécutent, même quand le bit du décalage est nul. Le déchiffrement
inverse leur ordre et les déplacements. Les adresses ne dépendent ni de `d`
ni de la direction. Deux buffers possédés sont réemployés ; le buffer de travail
et les matériaux dérivés sont effacés, tous deux sur erreur/annulation.
Ce contrat au niveau du code n’est pas une certification du JIT, du compilateur,
du CPU ou de XGEN entier en temps constant.

Le calendrier réserve 8 192 unités par sélection, y compris les insertions
bornées. Les catalogues publics sont initialisés une fois par moteur.
Chaque diagonale conserve `256 + n*(4*ceil(log2(P))+3)` unités, plus la visite
commune. L'admission initiale calcule le minimum garanti de six tours et sept
étapes, avec trois occurrences minimales de chaque déplacement par voie.
Après préparation, l'admission utilise les comptes réels de chaque famille,
avant de traiter les blocs. Les reprises sont facturées à l'exécution ; les
plafonds n'augmentent pas. Un calendrier coûteux peut donc refuser une longueur
acceptée sous un autre nonce. Aucun retirage ni allègement automatique n'est fait.


## S-box algébriques dynamiques

Les modules [TypeScript](src/internal/algebraic-sbox.ts) et
[Rust](rust/src/algebraic_sbox.rs) construisent, pour chaque étape de substitution :

```
S(x) = B(inv(A(x) XOR a)) XOR b
GF(256) : polynôme x^8 + x^4 + x^3 + x + 1 (0x11b), inv(0) = 0
```

La KDF de l’étape dérive 16 octets avec le label `${label}:algebraic:v6` et
`[seedMaterial]` ; le domaine commun lie la suite. Les octets 0–6 contrôlent A,
7–13 contrôlent B, 14 et 15 donnent a et b. Chaque application linéaire binaire
commence à l’identité et compose 56 additions conditionnelles de lignes :
parcourir `row=0..7`, puis `source=0..7`, ignorer `row=source`, lire le bit de
contrôle suivant en ordre little-endian et faire `bit[row] XOR= bit[source]`
si ce bit vaut 1. Chaque opération est inversible ; aucun rejet n’est nécessaire.
Cette génération **n’est pas uniforme sur GL(8,2)** et ses 128 bits de paramètres
ne sont pas comptabilisés comme une force de sécurité supplémentaire.

L’équivalence affine à l’inversion garantit pour chaque S-box : uniformité
différentielle **4**, maximum absolu de Walsh **32**, non-linéarité **112** et
degré algébrique **7**. Les tests calculent exhaustivement DDT, spectres de Walsh,
formes algébriques et tables inverses sur plusieurs matériaux, y compris nuls.
Ces S-box sont toutes dans la même classe affine ; aucune résistance additionnelle
aux attaques algébriques, boomerang ou multi-tours n’en est déduite.

La construction remplace les permutations candidates et les filtres heuristiques
v5 (dont DDT ≤ 16), sans imposer un rejet irréaliste de permutations aléatoires
jusqu’à DDT ≤ 4. Elle réserve 32 768 unités par préparation et un appel KDF.
Les tables inverses et l’application de substitution restent indexées par des
valeurs secrètes : cette modification n’établit pas le temps constant de XGEN.

## Rotation et matrice MDS complète

Les modules [TypeScript](src/internal/rotate-diffusion.ts) et
[Rust](rust/src/rotate_diffusion.rs) remplacent le double mélange 4×4 par :

1. `ROL8(x[i], (rotateMask[i] XOR ksBlock[i]) & 7)` pour chaque octet.
2. Pour chaque tuile de 16 octets, multiplier le vecteur par la matrice publique
   de Cauchy `C[i,j] = inv(i XOR (16+j))`, `0 ≤ i,j < 16`, dans GF(256).

Les ensembles `{0..15}` et `{16..31}` sont disjoints ; tous les mineurs carrés
sont non singuliers. Le nombre de branchement en octets est donc **17** : pour
une différence non nulle Δ, `wt(Δ) + wt(CΔ) ≥ 17`. Les rotations d’octets
préservent l’activité en octets, donc cette borne vaut aussi pour l’étape
complète à paramètres identiques. Ce n’est pas une borne sur les trails de XGEN.
La matrice inverse est calculée à partir de constantes publiques. Le déchiffrement
applique cette inverse puis les rotations inverses. Les parcours d’accès de cette
couche sont fixes ; les multiplications ont huit itérations sans table secrète.

Le double mélange v5 permettait notamment une différence de quatre octets en
entrée et quatre en sortie, et sa couche linéaire isolée était d’ordre quatre.
Ces contre-exemples locaux sont des régressions testées ; ils ne constituaient
pas une attaque démontrée sur le chiffrement complet. Le moteur réserve 160 unités
par octet de rotation en plus de la visite commune. Les longueurs internes
non multiples de 16 sont refusées.

La matrice choisie possède aussi la structure exacte `C² = 0x5a · Id` dans
GF(256), vérifiée sur toute sa base. Deux applications de **la matrice seule**
ramènent donc une différence à son support initial, avec multiplication des
octets par `0x5a`. Cela ne contredit pas le nombre de branchement 17 d’une
application et ne décrit pas deux étapes complètes `rotate`, qui comportent
leurs rotations dérivées. La disparition de l’ancienne identité d’ordre quatre
ne prouve donc ni l’absence de simplifications algébriques, ni une sécurité
multi-tours supplémentaire. Le calendrier interdit déjà deux `rotate`
consécutifs ; cette règle seule ne constitue pas non plus une preuve.

La matrice reste linéaire : elle ne crée aucune entropie. Le calendrier impose
au moins une substitution juste avant une rotation par voie/tour. Cela fournit
une composition locale non linéaire puis MDS ; les opérations intermédiaires et
la structure des tours exigent encore une analyse des trails du chiffrement entier.

## Diffusion Feistel/KMAC à huit micro-tours

Les modules [TypeScript](src/internal/feistel-diffusion.ts) et
[Rust](rust/src/feistel_diffusion.rs) remplacent le feedback aller/retour.
Le noyau Rust est partagé par les moteurs natif, WASM et JNI. Il n'existe pas de
variante locale ni de sélection publique du nombre de micro-tours.

Accepter un bloc de `n` octets, multiple de 64, `64 <= n <= 4096` ; rejeter toute
longueur différente. Chaque moitié contient donc au moins 256 bits. Sous la clé
`streamKey` de l'étape, préparer les huit clés contiguës de 32 octets :

```text
K0 || ... || K7 = KDF(256, "diffusion:feistel:8:keys:v7",
                      [ksBlock, u64le(n)], streamKey)
F_i(H) = KDF(n/2, "diffusion:feistel:8:round:v7",
             [u64le(n), u64le(i), H], Ki)

Chiffrer :   pour i = 0..7, (L, R) = (R, L XOR F_i(R))
Déchiffrer : pour i = 7..0, (L, R) = (R XOR F_i(L), L)
Sortie : L || R
```

La KDF commune inclut suite `0x0309`, version, domaine, taille demandée, indicateur
clé publique/secrète et encodage PAE. Le flux `ksBlock` lie déjà contexte de message,
voie, tour externe, occurrence, longueur, indice de bloc et chaînage. La clé d'un
micro-tour est ainsi liée à son occurrence et à son contexte de bloc. Les sorties
peuvent se répéter ; leur séparation repose sur les propriétés attendues de KMAC,
aucune indépendance absolue ne découle de la seule séparation en segments.

Les huit micro-tours sont internes à chaque occurrence de `diffusion`. Le
calendrier conserve six à neuf tours externes et sept à treize étapes par voie/tour.
Le nouveau noyau ne contient ni l'ancienne récurrence, ni ses retenues d'addition.
L'[analyse historique](SECURITY_HARDENING.md) conserve le biais de la suite 0x0308.
La bijectivité Feistel ne démontre pas à elle seule la pseudorandomness de XGEN,
sa résistance quantique ou une marge à six tours.

Un seul buffer possède l'état, deux vues représentent ses moitiés ; huit échanges
restaurent leur ordre physique. Aucun index mémoire de cette boucle ne dépend
d'un secret. Les masques sont effacés après chaque micro-tour, les huit clés à la
sortie, le bloc partiel en cas d'erreur. Rust utilise `Zeroizing` et JavaScript
copie explicitement les entrées `Buffer`. Cela ne certifie pas le temps constant
du JIT, du compilateur, de KMAC ou du chiffrement entier.

Par occurrence et bloc, réserver **9 appels KMAC**, **16n unités de parcours** et
compter **9n + 392 octets d'entrées/sorties KDF**, hors encodage interne PAE et
matériaux communs au pipeline. L'expansion des clés coûte 256 octets, les huit
fonctions produisent au total 4n octets ; un seul masque de n/2 octets est vivant
à la fois. L'espace est O(n). Les plafonds restent inchangés et chaque appel est
facturé avant calcul. JavaScript vérifie annulation et cession à l'hôte entre
étapes ; un noyau synchrone est borné à un bloc de 4096 octets et huit micro-tours.

## Shuffle à parcours fixe

Les modules [TypeScript](src/internal/oblivious-shuffle.ts) et
[Rust](rust/src/oblivious_shuffle.rs) remplacent le Fisher–Yates des **octets du
bloc**. Le mélange des fragments IV/sel décrit plus bas est indépendant.

Pour un bloc de `n > 1` octets :

1. Dériver une clé de 32 octets par `shuffle:network:key:3`, avec les parties
   `[ksBlock, u64le(n)]`. La KDF commune lie également la suite `0x0309`.
2. Sous cette clé, dériver `32*n` octets avec `shuffle:network:priorities:3`
   et la partie `[u64le(n)]`. Chaque position reçoit une priorité de 256 bits,
   lue comme huit mots u32 little-endian comparés lexicographiquement.
3. Compléter à la puissance de deux supérieure `p` avec des priorités maximales.
   Trier par un réseau bitonique : `span=2,4,...,p`, puis
   `distance=span/2,...,1`, puis `i=0,...,p-1`, en comparant les paires
   `(i, i XOR distance)` où le second indice dépasse le premier. Le sens est
   croissant lorsque `(i & span)==0`. Départager les priorités égales par
   l'indice d'origine ; les positions de remplissage finissent après les données.
4. Enregistrer chaque décision d'échange, sans branchement sur sa valeur.
   Appliquer les échanges aux octets aux mêmes adresses publiques. Au
   déchiffrement, reconstruire ces décisions et les appliquer dans l'ordre
   exactement inverse. Aucun accès `bloc[permutation_secrète[i]]` n'est utilisé.

La complexité est `O(p log² p)`, avec `p <= 4096`. Le réseau contient
`p*log2(p)*(log2(p)+1)/4` comparateurs. Il n'y a ni rejet de priorité ni retry.
Sous l'hypothèse de priorités uniformes indépendantes, la permutation est uniforme
conditionnellement à leur distinction ; la probabilité d'une collision est au
plus `n*(n-1)/2^257`, inférieure à `2^-233` à la taille maximale. Le départage
déterministe conserve le fonctionnement en cas de collision. Les points fixes
restent autorisés et ne sont pas une mesure de sécurité.

Le [principe des réseaux de tri](https://ntruprime.cr.yp.to/ntruprime-20170816.pdf)
rend les adresses indépendantes des comparaisons. Rust utilise `subtle` pour
les comparaisons et échanges conditionnels ; JavaScript utilise des opérations
arithmétiques et binaires sans index secret. Les priorités, indices, commandes
d'échange et buffers temporaires sont effacés, y compris sur erreur/annulation.
Les tests vérifient les traces d'accès au niveau du code JavaScript. Cela ne
certifie ni le JIT ni tous les compilateurs/CPU, et **XGEN entier n'est pas
constant-time** : `permute`, S-box, génération du calendrier et placement ont
encore des comportements dépendant de secrets.

Les permutations préparées dans le calendrier sont désormais calculées seulement
pour `permute`. Les comparateurs, échanges et couches MDS entrent dans le budget
d'exécution ; une estimation minimale précède le framing, puis une estimation
exacte des occurrences du calendrier précède le traitement des blocs.
Le calendrier est facturé 8 192 unités par sélection, les permutations selon leur
longueur et les deux placements selon leur taille. Les reprises de génération
restent comptées à l’exécution. Les plafonds KMAC et parcours sont inchangés. Les fragments de
fichier et de stream par défaut restent à **2 Kio** dans JS, Rust, WASM, CLI et
Kotlin. Le nombre de sous-clés reste susceptible d'imposer des fragments plus
petits. Les limites d'exécution peuvent donc refuser un message accepté par la
suite précédente. Aucun dépassement ne réduit les rounds ou la protection.

## Placement IV/sel conservé depuis la suite 0x0302

Le module interne est [dispersed-layout.ts](src/internal/dispersed-layout.ts)
en JavaScript et [layout.rs](rust/src/layout.rs) en Rust. WASM et JNI réutilisent
le module Rust. Ce changement conserve les voies de sous-clés, le masquage,
les S-box, le calendrier, le chaînage, le padding et les authentifications.

Pour chaque valeur masquée de 32 octets (IV, puis sel embarqué) :

1. Dériver séparément `slots:IV:chunk-plan`, `slots:IV:chunk-order` et
   `slots:IV:anchors` par KMAC multivoie avec les clés de placement pré-message.
   Remplacer `IV` par `SALT` pour le sel. Le contexte ordonné est
   `[N, keyCommit, sessionPepper, u64le(longueurSupport), u64le(32)]` ; les
   domaines d’ordre et de positions ajoutent `u64le(nombreFragments)`.
2. Choisir uniformément `k` dans `[8,16]`. Choisir des tailles de 1 à 8 octets
   dont la somme vaut 32, uniformément **conditionnellement à k**. Une table
   publique de 2 244 octets compte les compositions : `W[0,0]=1`,
   `W[n,r]=sum(W[n-s,r-1], s=1..min(8,n))`. À chaque taille, le poids est le
   nombre de compositions restantes. Aucun dernier fragment n’est tronqué.
3. Mélanger les indices originaux par Fisher–Yates. Rejeter l’identité complète,
   avec au plus 32 permutations candidates ; les points fixes individuels sont
   autorisés. Un échec de cette limite termine l’opération.
4. Choisir par l’algorithme de Floyd `k` interstices distincts parmi les
   `longueurSupport+1` positions avant, entre et après les octets du support.
   Trier ces positions, puis y insérer les fragments dans l’ordre mélangé.
   Deux fragments sont séparés par au moins un octet de support. Si le support
   est insuffisant, échouer sans réduire `k`.

Les flux `slots:stream:seed` / `slots:stream:block` consomment des mots de
64 bits little-endian. Chaque tirage borné utilise le rejet sans biais,
limité à 32 mots ; une borne de 1 retourne 0 **sans consommer de mot**.
L’extraction reconstruit le même plan et copie directement chaque fragment
à son offset original. Le sel est extrait avant l’IV, seulement après
validation du gate tag. Le sel fourni à la construction n’est pas embarqué.

Les plans sont limités à 16 entrées, les copies utilisent des plages contiguës,
et chaque étape d’insertion/extraction alloue son résultat une seule fois.
Les nouveaux appels KMAC, tirages, parcours et copies sont comptabilisés ;
les temporaires sont effacés sur succès et erreur. JavaScript vérifie également
l’annulation et cède la main. La taille de l’enveloppe reste identique.
La dispersion n’est pas une preuve de sécurité supplémentaire et ne remplace
pas la protection cryptographique du masque.

## Migration

Les données symétriques de suites `0x0301`, `0x0302`, `0x0303`, `0x0304`, `0x0305`, `0x0306`, `0x0307` et `0x0308`, leurs fichiers XGF3 et leurs records
legacy sont **incompatibles**. Les anciennes enveloppes V2/XGF2 restent
également refusées. Les wrappings de révisions 3 et 4 sont refusés, ainsi que ceux de révision 5
produits avec les suites `0x0303`, `0x0304`, `0x0305`, `0x0306`, `0x0307` et `0x0308` et les formats plus anciens. La KDF commune inclut la nouvelle suite : les engagements
`publicKeyCommit` changent aussi, même pour une clé publique ML-KEM identique.
Les encodages bruts ML-KEM et ML-DSA ainsi que leurs identifiants de suites
restent identiques ; les domaines Quiet et les formats GCSL V3/GCK3 restent
indépendants et inchangés.

Avant de remplacer une installation contenant d’anciennes données :

1. Identifier la suite, les clés, options, AAD et engagements d’origine.
2. Authentifier et déchiffrer/déwrapper avec l’ancienne implémentation.
3. Rechiffrer/réencapsuler avec `7.0.0`, recalculer les engagements destinataire,
   puis vérifier la lecture par le nouveau moteur.
4. Livrer ensemble façade ESM, glue, binaire WASM et manifeste, en actualisant
   les caches PWA et workers. Le chargeur contrôle ABI et suite.

Cette livraison ne fournit aucun outil applicatif de migration ni lecteur
multiversion. Un simple changement du champ de suite d’un ancien fichier ne
le convertit pas. Aucune donnée persistante n’est modifiée par la compilation.

## Vecteurs, archives et contrôles

- La [validation 0x0309](SECURITY_HARDENING.md#validation-de-la-suite-0x0309) conserve les résultats actuels, distincts des campagnes historiques.
- L'[analyse historique de 0x0307](SECURITY_HARDENING.md#analyse-avancée-de-la-suite-0x0307--5-novembre-2026)
  reste une preuve d'exécution de la campagne 6.1.0, pas une validation de 0x0309.
  `test:security:screen` mesure maintenant les frontières réelles des tours variables.
  Les tests d'authentification JS/WASM restent inclus dans `test:wasm`.
- [Neuf vecteurs symétriques 0x0309](__test__/fixtures/symmetric-suite-0309.json)
  et [Plans JS/Rust](__test__/fixtures/layout-suite-0309.json) figent les
  transcriptions et la reconstruction ; les plans couvrent tous les `k` de 8 à 16.
- [Vecteurs de transformations et 90 racines de tour](__test__/fixtures/transforms-suite-0309.json)
  figent les étapes complètes dans JS et Rust. Les tests ajoutent un oracle
  matriciel indépendant, les différences non nulles, les collisions de priorités,
  les longueurs non puissances de deux du réseau et l'effacement sur erreur.
- Le [test du calendrier](__test__/round-schedule.test.js) compare chaque rang
  des profils des onze sous-ensembles à une énumération indépendante des permutations. Les tests
  du moteur vérifient les nombres de 6 à 9 tours, la couverture sur deux tours, toutes les largeurs,
  les frontières et les effacements des racines sur succès/échec.
- Les tests JS contrôlés couvrent 32 Kio / une clé de 32 octets, 8 Kio / trois
  clés de 64 octets et 2 Kio / neuf clés de 64 octets. Rust/WASM utilisent aussi
  des cas plus petits à aléa frais. Les capacités dépendent du calendrier tiré ;
  les anciens profils 64/16/4 Kio ne sont plus garantis.
- Les [tests de diffusion](__test__/diffusion-shuffle.test.js) observent 32
  différences d'un bit du clair après chacun des tours dérivés et 48 différences
  d'un bit du maître ou de chaque sous-clé, à aléa/AAD constants. Le périmètre
  mesuré est un bloc du pipeline, avant insertion IV/sel et hors tags. Les
  permutations pures conservent la distance de Hamming entre deux exécutions.
  `test-properties` contrôle aussi authentification, AAD et entrées invalides ;
  `test-correlation` mesure séparément la diversité à aléa frais, sans filtrage
  des positions constantes. Ces diagnostics ne prouvent ni la sécurité à six à neuf
  tours, ni la propriété N-of-N, ni l'indépendance des clés réelles.
- Les [tests mathématiques](__test__/algebraic-components.test.js) vérifient
  aussi les 65 536 produits du corps fini contre une division polynomiale, les
  propriétés locales des S-box et les régressions MDS et les oracles Feistel. Régénérer seulement
  les vecteurs v7 avec `node __test__/generate-v7-vectors.mjs` après compilation ;
  les oracles indépendants restent les contrôles de correction.
- [Vecteurs 0x0301](__test__/fixtures/symmetric-v3.json),
  [0x0302](__test__/fixtures/symmetric-suite-0302.json),
  [V2](__test__/fixtures/symmetric-v2.json),
  [wrapping/fichier avant 0x0302](__test__/fixtures/before-suite-0302.json),
  [0x0303](__test__/fixtures/symmetric-suite-0303.json),
  [transformations 0x0303](__test__/fixtures/transforms-suite-0303.json),
  [placement 0x0303](__test__/fixtures/layout-suite-0303.json),
  [wrapping/fichier avant 0x0303](__test__/fixtures/before-suite-0303.json),
  [wrapping/fichier avant 0x0304](__test__/fixtures/before-suite-0304.json),
  [0x0304](__test__/fixtures/symmetric-suite-0304.json),
  [transformations 0x0304](__test__/fixtures/transforms-suite-0304.json),
  [placement 0x0304](__test__/fixtures/layout-suite-0304.json),
  [wrapping/fichier avant 0x0305](__test__/fixtures/before-suite-0305.json),
  [0x0305](__test__/fixtures/symmetric-suite-0305.json),
  [transformations 0x0305](__test__/fixtures/transforms-suite-0305.json),
  [placement 0x0305](__test__/fixtures/layout-suite-0305.json),
  [wrapping/fichier avant 0x0306](__test__/fixtures/before-suite-0306.json),
  [0x0306](__test__/fixtures/symmetric-suite-0306.json),
  [transformations 0x0306](__test__/fixtures/transforms-suite-0306.json),
  [placement 0x0306](__test__/fixtures/layout-suite-0306.json),
  [suite 0x0307](__test__/fixtures/symmetric-suite-0307.json),
  [wrapping/fichier avant 0x0307](__test__/fixtures/before-suite-0307.json),
  [suite 0x0308](__test__/fixtures/symmetric-suite-0308.json),
  [wrapping/fichier avant 0x0308](__test__/fixtures/before-suite-0308.json),
  [wrapping/fichier avant 0x0309](__test__/fixtures/before-suite-0309.json),
  [avant V3](__test__/fixtures/before-v3.json) et
  [previous-xgen](rust/tests/vectors/previous-xgen.json) restent historiques.
- Le whitepaper, la présentation vidéo et les rapports de validation historiques
  décrivent leurs sources d’origine ; ils ne certifient pas la suite `0x0309`.
  La [validation Android 3.0.0](rust/android/VALIDATION.md) ne vaut pas validation
  de l’AAR 7.0.0 : reconstruire et vérifier celui-ci avant sa publication.
- `npm run check:versions` distingue la livraison majeure 7 du protocole et de
  l’ABI 3. Il contrôle npm, Cargo et Android ; les lockfiles sont produits par
  leurs gestionnaires. Les types ESM/CommonJS et la façade WASM doivent annoncer
  la suite courante. `check:package` vérifie aussi les empreintes du build WASM.
- Les versions des dépendances, SDK, standards FIPS et suites ML-KEM ne sont
  jamais remplacées par le numéro de livraison du package.

La modification et la compilation locales ne publient aucun package ni artefact.
