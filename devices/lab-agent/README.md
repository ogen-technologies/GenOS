# Agent natif Device Lab

Bibliothèque Rust `no_std`, sans allocation ni MMIO, distincte du noyau de production. Elle contient les protocoles réutilisables de calibration, de suivi d'un pointeur et de vérification GPT. Un BSP fournit des échantillons ou un lecteur borné et possède seul son bus ; l'agent ne choisit jamais un contrôleur ou une tension.

Le parcours tactile exige cinq appuis stables et séparés par un relâchement. Trois points déterminent une transformation affine ; les deux autres doivent rester à moins de 32 pixels de leur cible. Une erreur recommence le parcours. Les contacts multiples, les sorties de domaine et les pertes de trames annulent le geste au lieu de créer un clic. Les mouvements stationnaires ne produisent aucun nouvel événement.

Le profil binaire de 32 octets contient uniquement version, géométrie et cinq points bruts. Le lecteur natif refait tous les contrôles, y compris les deux validations. L'hôte vérifie indépendamment les mesures et lie le profil au DTB, au microcode, à l'unité sélectionnée et à la session. Cette liaison descriptive ne constitue pas une attestation matérielle et n'accorde aucun accès applicatif.

Le rendu appartient à l'adaptateur d'affichage, pas au modèle mathématique. La T40 utilise le Canvas/font commun dans une composition de développement et n'injecte les événements HAL qu'après validation. Le noyau de production QEMU n'embarque pas cet agent par défaut.

Le protocole de stockage lit le MBR, les deux en-têtes et les tableaux GPT avec une fonction fournie par le BSP. Les CRC, intervalles, doublons et limites sont vérifiés avant succès. Jusqu’à 128 entrées de 128, 256 ou 512 octets sont prises en charge sans allocation. Le contrôle s’arrête au premier échec et émet des événements typés ; il n’a aucune API d’écriture. Le GUID disque est exigé par défaut. Un BSP peut choisir explicitement l’observation d’un GUID nul pour un diagnostic de firmware ancien ; les identifiants des partitions restent obligatoires et distincts. Cette politique ne crée aucune identité de volume ni droit d’installation.

`storage_fixture` contrôle séparément un plan immuable de 104 octets : géométrie, nonce de données jetables, préimages, GUID/index de partition et CRC. Les préimages sont comparées octet par octet. Ce modèle ne choisit aucun nom de partition et n'effectue pas d'I/O ; le BSP doit encore établir la propriété de son étendue avant d'autoriser ses deux secteurs d'essai. Une preuve de persistance après reset ne devient pas une preuve de résistance aux coupures d'alimentation.

`storage_volume` définit un plan distinct de 132 octets pour un volume jetable de 1 Mio entouré de deux gardes de 4 Kio. Il lie le hash SHA3-256 du volume initial, le nonce, la partition exacte et un plafond de 512 écritures. Il reste sans allocation ni I/O. La qualification cryptographique, séparée dans `devices/lab-volume`, utilise les véritables `gen-storage` et `gen-crypto`, gen-cypher v7 et le KDF Argon2id de 32 Mio inchangé. Le noyau QEMU de production n'active pas ces qualifications.

```sh
cargo test --offline --manifest-path devices/lab-agent/Cargo.toml --target-dir target/device-probe/port-contracts
```

Le module `scene` décrit une campagne publique de 72 échantillons : trois profils, huit vues et trois instants par transition, avec trois points de révocation en cours de travail. Il contient uniquement des indices et des temps logiques bornés. Le BSP choisit ses pilotes et utilise le moteur de scènes de l'OS. Il ne peut acquitter un échantillon qu'après acceptation réelle par le chemin d'affichage. Les délais, réservations et preuves électriques restent propres au périphérique ; une soumission GPU ne devient jamais une mesure de FPS ni une autorisation d'installation.

`pixels` compare jusqu'à 512 échantillons RGB publics, sans allocation. Il renvoie
le nombre d'écarts, leur amplitude maximale et le premier indice différent ;
la tolérance est explicite. Le BSP possède seul la capture après les barrières
GPU et l'acceptation du tampon exact. Un test négatif conserve les images
manquantes, périmées ou réordonnées même si le nombre de présentations est juste.
Cette comparaison ne vérifie ni tous les pixels ni la stabilité physique de la
dalle. Elle n'autorise aucune lecture des surfaces d'une session personnelle.
# Épisode du système complet

`runtime::Episode` fournit une séquence temporelle bornée, sans MMIO ni
allocation : veille, réveil et demande de redémarrage. L'exécuteur optionnel
`runtime-lab` du noyau emprunte les commandes système ordinaires et leur
fermeture des services. Un temps inversé, une phase manquée ou un dépassement
échoue ; aucun nombre de frames ne peut faire avancer artificiellement le
scénario. Le BSP conserve les mesures, le transport et la récupération.
Cette instrumentation est absente des images ordinaires et n'accorde ni accès
au volume personnel ni admission permanente.

