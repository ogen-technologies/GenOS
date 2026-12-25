# Sécurité de la distribution Android v3

## Garanties de frontière

- aucun pointeur natif n'est exposé à Kotlin ou Java ;
- sessions XGEN : handles aléatoires positifs, capacité globale bornée à 128 sessions ;
- extension PQ : tokens sans réutilisation, usages natifs contrôlés, 256 handles / 16 Kio de matériau ;
- sessions partageables en lecture et destruction idempotente sans use-after-free ;
- tailles maître, sous-clés, pepper, AAD et messages vérifiées avant allocation/copie JNI ;
- panics Rust capturées avec le profil `android-release` et transformées en `INTERNAL` ;
- erreurs externes assainies : ni secret, ni chemin, ni détail cryptographique, y compris via `cause` ;
- buffers temporaires de clés et plaintext natifs effacés avec `zeroize` ;
- sortie fichier transactionnelle et non publiée avant authentification terminale ;
- aucun composant Android, permission réseau, receiver, provider ou service ajouté par l'AAR ;
- ELF vérifiés pour RELRO, BIND_NOW, pile non exécutable, absence de text relocations et pages 16 Kio.

## Gestion des clés

Une clé Android Keystore est non exportable ; elle ne peut donc pas être directement la clé maître
d'un wire format qui exige les octets exacts du secret pour rester compatible avec JavaScript.
`GenCypherV3KeyStore` emploie cette clé non exportable comme KEK AES-256-GCM pour protéger le secret
Gen Cypher persistant. À l'ouverture, la clé maître existe brièvement dans un `ByteArray`, puis dans
la session Rust. Le buffer JVM est effacé par défaut.

Ne jamais :

- placer une clé claire dans `String`, logs, crash reports, AsyncStorage ou SharedPreferences ;
- embarquer une clé ou un pepper dans l'APK/AAR ;
- transmettre un secret en argument de ligne de commande ;
- conserver une session au-delà du lifecycle qui la possède ;
- réutiliser un alias Keystore destiné à un autre protocole.

StrongBox résiste mieux à une compromission du système principal lorsqu'il est disponible, mais
n'empêche pas un attaquant contrôlant le processus applicatif de lire le plaintext ou d'invoquer une
session déjà ouverte.

## Disponibilité et entrées hostiles

Le message en mémoire est limité à 16 Mio et l'AAD à 64 Kio par le cœur. Le déchiffrement fichier
oblige l'appelant à fournir `maxOutputBytes`. L'adaptateur React Native doit en plus limiter la taille
Base64 **avant** décodage et utiliser des tokens de fichiers résolus dans un répertoire autorisé.

Le registre borné évite une fuite illimitée si un client oublie `close`, mais atteindre la limite
rend les nouvelles ouvertures indisponibles. Le propriétaire du lifecycle reste responsable de
fermer les sessions dans `finally`, `use`, `onCleared` ou `TurboModule.invalidate`.

## Limites

La compatibilité octet à octet, la sûreté mémoire de Rust et le durcissement JNI ne constituent pas
une preuve de sécurité cryptographique du schéma propriétaire. Ils réduisent les erreurs
d'implémentation et la surface Android. Une analyse cryptographique indépendante demeure nécessaire
avant de protéger des secrets à fort impact.

La remise à zéro est best effort : ART, JNI, l'allocateur, le noyau ou une sauvegarde mémoire peuvent
avoir créé des copies hors du contrôle de la bibliothèque. Un appareil rooté, un debugger autorisé,
une instrumentation du processus ou du code applicatif compromis sortent du modèle de protection.

## Extension PQ 2

Voir [PQ_API.md](PQ_API.md) pour le contrat complet. Les clés privées ML-KEM-768 / ML-DSA-65,
secrets partagés et sorties de KDF restent en Rust. Les seeds persistants ne quittent Rust que
chiffrés/authentifiés en GCSL v3. Le scellement lie le type, la version, le nonce et l'AAD ; il ne
fournit pas d'anti-rollback. Le mécanisme de récupération et sa racine relèvent de Quiet.

Les espaces de tokens des sessions XGEN et des matériaux PQ sont disjoints. Les clés de signature,
de décapsulation, de chiffrement et de scellement ne peuvent pas être utilisées comme entrées KDF.
Une sortie KDF doit être séparée par domaine applicatif et usage dans ses paramètres publics.

Les imports ECDH/KDF consomment et effacent les tableaux entrants, sans exporter de secret en sens
inverse. Les compositions et le sel HKDF opaque évitent d'extraire des secrets pour les concaténer.
Les clés MAC/SAS sont terminales ; seules leurs sorties publiques prévues sont exposées. L'empreinte
Quiet de matériau est un digest public à domaine fixe, pas une sortie de KDF utilisable comme clé.
Une restriction d'usage copie un secret KDF vers un type autorisé et consomme le budget du registre ;
elle ne réalise pas une séparation cryptographique. Voir [QUIET_INTEGRATION.md](QUIET_INTEGRATION.md).

Les KAT FIPS finals et l'interopérabilité avec BC 1.85.2 vérifient les comportements implémentés.
Ils ne constituent pas une validation CMVP ou un audit indépendant du moteur. Les dépendances
RustCrypto ML-KEM/ML-DSA déclarent l'absence d'audit indépendant de leur implémentation.
