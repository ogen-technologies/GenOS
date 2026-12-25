# Première installation, identité et sessions

Le parcours est natif Rust et partagé par les rendus CPU et GPU. Il utilise les matériaux Gen-UIX existants. Aucun service Android, navigateur ou serveur d’identité n’intervient dans le démarrage.

## Lancement et stockage

Suivre les [prérequis](installation.md#prerequis) puis utiliser `./ogen-qemu pc` pour le bureau ou `./ogen-qemu mobile` pour le téléphone. Le bureau utilise son propre disque `state/devices/qemu-x86-64-uefi/suite-0309/system.img`. Les options de disque et de session temporaire décrites ci-dessous concernent la carte ARM64 virtuelle.

Le déploiement QEMU ARM64 interactif crée, une seule fois, `state/devices/qemu-virt/suite-0309/system.img`, une image sparse de 64 Mio en mode `0600`. Sa taille logique ne correspond pas à sa place occupée. L’image est indépendante de la définition d’écran et réutilisée aux lancements suivants. Le lancement ne tronque jamais une image existante. `GEN_OS_DISK` permet de sélectionner une autre image explicitement. Les images antérieures restent à leur emplacement ; sélectionner un coffre d’une autre génération affiche **Installation incompatible**, sans écriture ni tentative de déchiffrement.

Pour la console de développement sans disque :

```sh
GEN_OS_TEMPORARY=1 make run
```

La commande `python3 scripts/device.py deploy --device qemu-virt --temporary` offre le même mode. Cette session de développement n’a ni coffre persistant ni garantie de conservation des données au verrouillage. Elle est distincte de la session **sans compte d’un appareil configuré**.

Le premier lancement affiche le chargement avant les opérations de stockage. Une erreur d’entropie, un disque inconnu ou corrompu ferme l’accès ; aucune erreur ne déclenche un formatage de secours. Le formatage exige un volume système dédié dont **tous les secteurs** ont été vérifiés vierges. Le BSP doit déclarer explicitement qu’il possède ce volume. Cette autorisation ne s’étend pas aux périphériques USB physiques.

## Parcours

1. Accueil et accessibilité : animations réduites, contraste renforcé.
2. Français ou anglais ; catalogue extensible pour le système et les applications intégrées.
3. AZERTY ou QWERTY, essai dans un vrai champ, appliqué au clavier tactile et aux positions des touches physiques.
4. Fuseau IANA, recherche de ville, format 12/24 heures. Les changements d’heure sont calculés localement.
5. Schéma de six à neuf points distincts sur une grille 3 × 3.
6. Confirmation, création du coffre, présentation de la clé de récupération locale, vérification de ses six derniers caractères.
7. Continuer sans compte ; connexion et création OGEN Cloud indiquées indisponibles avant toute saisie tant que le fournisseur n’existe pas.
8. Validation durable avant l’ouverture du bureau et l’exécution des applications.

Une erreur de confirmation laisse l’utilisateur sur l’étape de confirmation avec une saisie vide. Le premier secret reste uniquement dans son buffer protégé pour permettre une nouvelle tentative ; retour arrière, changement de parcours et verrouillage l’effacent.

F12 simule le bouton latéral dans QEMU. Le verrouillage pendant la configuration efface les secrets visibles. Après réauthentification, une installation déjà provisionnée reprend à la présentation de sa clé de récupération. Tant que la configuration n’est pas finalisée, la politique applicative reste verrouillée, même si le coffre a été ouvert par le superviseur. La console de développement ne peut pas contourner cet état.

Les paramètres proposent les réglages régionaux, le changement de méthode/secret et le compte. L’écran verrouillé offre une récupération par la clé locale pour les coffres de la génération active, y compris ceux provisionnés avec une phrase secrète par l’outil de développement. La récupération remplace l’enveloppe du secret sans recréer les données chiffrées.

Les retours conservent le contexte du parcours : annuler les réglages régionaux restaure les valeurs initiales, revenir à une saisie réactive son clavier, et quitter une connexion annule son challenge. Fermer un champ efface les interactions du clavier, mais conserve la disposition système choisie, y compris au verrouillage. Terminer une session sans compte ou déconnecter un compte demande une confirmation explicite, avec les conséquences sur les données. Le bouton de continuation de la page du compte ne déconnecte jamais implicitement l’utilisateur.

Les étapes glissent sur 280 ms avec un retour réversible depuis la position affichée. L’en-tête et la progression restent ancrés ; les zones tactiles des pages suivent leurs éléments visibles. Une activation exige un appui puis un relâchement sur le même contrôle et ne traverse pas un changement de page. Le bouton de continuation comprend son libellé et son cercle ; il indique clairement si la saisie est suffisante. Les animations réduites suppriment ces déplacements.

Le clavier et le pied de page partagent une géométrie interpolée à l’ouverture et à la fermeture. Les champs de récupération utilisent un clavier hexadécimal, les codes Cloud un pavé numérique, et les champs sensibles n’affichent aucun aperçu de caractère. Les transitions ne copient que les choix publics ; aucune valeur secrète de la page sortante ne reste dans leur modèle. La clé de récupération apparaît en douze groupes de six caractères. Le passage au bureau se fait par un fondu après confirmation du commit durable.

La liste des fuseaux suit le doigt, continue avec inertie et ne sélectionne pas une ligne après un défilement. Sa recherche accepte les noms de ville avec des espaces ; un aperçu de l’heure accompagne le choix. Les messages de validation ont une zone réservée, y compris avec le clavier ouvert.

## Répartition des responsabilités

| Couche | Responsabilité |
| --- | --- |
| `gen-system` | Types de configuration versionnés, langues, dispositions, fuseaux, secrets bornés, schéma, identité, contrat du fournisseur Cloud |
| `gen-crypto` | Adaptation Gen-Cypher, dérivation du secret, enveloppes du coffre, chiffrement authentifié des espaces de données |
| `gen-storage` | Volume dédié, vérification, transactions et reprise après coupure ; répertoires bornés alloués hors pile |
| `gen-runtime` | Autorité sur installation, compte actif, droits aux fonctionnalités, stockage temporaire/persistant et transactions de configuration |
| `kernel::service` | Acteur de service : entropie, disque du BSP, opérations coûteuses, annulation par époque de sécurité, projection vers l’UI |
| `gen-ui` | Présentation, saisie et intentions typées ; aucune décision d’authentification locale |
| `gen-app-contract` / SDK | Contexte borné de 64 octets : langue, clavier, fuseau/décalage, format horaire et disponibilité des fonctionnalités ; aucun jeton ni secret |
| BSP / HAL | RTC, événements physiques, entropie, volume dédié et future identité matérielle |

La configuration régionale et l’état d’installation sont distincts des préférences du bureau et des données d’applications. Les options d’accessibilité du bureau sont enregistrées dans la même transaction que leur copie système canonique. Les changements de compte invalident les instances d’applications précédentes. Les réponses périmées d’une opération annulée ne peuvent pas rouvrir une session.

Les secrets passent dans des buffers dédiés non clonables, effacés à la consommation, à l’annulation et à la destruction. Ils ne transitent pas dans les événements texte des applications, les journaux ni les projections UI copiables. Les statuts et noms d’étapes peuvent être journalisés ; leur contenu ne l’est pas.

La présentation de configuration sépare son modèle et ses projections (`state/setup.rs`), la navigation (`setup/navigation.rs`), la saisie (`setup/input.rs`), les descriptions publiques de pages (`setup/presentation.rs`) et l’index des fuseaux (`setup/regions.rs`). `views/setup.rs` compose les couches ; `views/setup/pages.rs` dessine les corps de pages. Le moteur générique de navigation est commun avec les vues applicatives, sans texture supplémentaire pour les secrets. Les pages du compte et les erreurs sont des types explicites. L’index des fuseaux est borné et recalculé uniquement à l’entrée ou après une modification de recherche, jamais pendant le rendu. Une configuration immobile ne déclenche pas les animations du bureau masqué ; les indicateurs d’attente sont cadencés à 10 Hz, les interactions et transitions conservant leur cadence normale.

## Compte et données

| Événement | Sans compte | Avec compte vérifié |
| --- | --- | --- |
| Données privées d’app | Chiffrées en RAM, aucune écriture applicative persistante | Chiffrées sur disque dans l’espace `AccountId × AppId × slot` |
| Verrouillage | Clés détruites ; ciphertext temporaire conservé en RAM | Clés détruites ; données chiffrées conservées |
| Déverrouillage | Même session temporaire restaurée | Même liaison de compte restaurée, même sans réseau |
| Fin de session / redémarrage | Données temporaires abandonnées | Données persistantes conservées |
| Déconnexion du compte | — | Liaison retirée durablement, apps arrêtées, données du compte conservées |
| Autre compte | Aucun accès aux données d’un compte | Aucun accès aux données du compte précédent |

Seul le retour de la **même identité vérifiée** permet de retrouver ses données après déconnexion. Une simple adresse saisie, une préférence du bureau ou un booléen fourni par une application ne suffit pas. Les identifiants de stockage et les clés sont choisis par le runtime, jamais par l’appelant EL0.

Les paramètres OS et les consentements restent chiffrés et persistants sans compte. Les contenus des widgets sont des publications temporaires ; leur disposition fait partie des préférences OS. Contacts demande un compte pour enregistrer un contact. Les brouillons, notes, messages et numéros saisis des apps intégrées restent temporaires sans compte. Le stockage des futures applications installées suit la même règle du runtime.

La génération Gen-Cypher 7 utilise la suite `0x0309` et l’en-tête `OGKV v3`. Conformément au choix d’une nouvelle installation, les coffres v1/v2 et les suites différentes sont refusés avant authentification. Les anciennes images sont conservées ; aucun import, rattachement automatique, déchiffrement de secours ou formatage n’est effectué.

Un coffre sans configuration authentifiée, une installation terminée conservant une récupération provisoire, ou une liaison de compte sans son catalogue associé sont refusés comme incohérents. Ces cas ne sont pas interprétés comme un ancien coffre ou une session sans compte. Le changement de secret et la récupération de la génération active mettent à jour configuration et en-tête dans une même transaction.

## OGEN Cloud : interface prête, fournisseur indisponible

La création d’une adresse `nom@ogen-technologies.com` est **directe, sans OTP d’inscription**. La connexion à un compte existant utilise une demande de code par e-mail, un challenge borné et une expiration basée sur l’horloge monotone. Une tentative correctement formée consomme le challenge ; une erreur locale de format permet de corriger le code. Les buffers de code sont effacés dans les deux cas. Un recul de l’horloge invalide le challenge. Les nouvelles tentatives de création conservent leur clé d’idempotence uniquement pour la même adresse et le même appareil, jusqu’au succès ou à l’annulation.

Le fournisseur intégré est `UnavailableGateway`. Aucun compte n’est réellement créé, aucun message n’est envoyé et aucune connexion n’est simulée. L’accès sans compte fonctionne immédiatement. Le serveur Cloud reste à développer ; les tests d’identité emploient un fournisseur fictif réservé aux tests.

La règle d’une création par téléphone doit être garantie par une identité matérielle attestée et une unicité atomique côté serveur. Elle concerne la **création**, pas la connexion à un compte existant. `DeviceIdentity` fournit le point d’intégration BSP ; sa classification locale ne constitue pas une preuve suffisante pour le serveur. Le futur fournisseur doit vérifier l’attestation et lier la requête à l’appareil. Un identifiant QEMU, un nom commercial ou un fichier réinstallable n’offre pas cette garantie ; la création est refusée sans support matériel approprié lorsque le fournisseur est disponible.

## Chiffrement et limites

Gen-Cypher reste le moteur de chiffrement. Le secret canonique est lié au sel, à la méthode et à sa longueur ; son empreinte passe dans Argon2id, 32 Mio, trois passes, parallélisme 1. Les représentations du schéma, du PIN et de la phrase restent identiques, ainsi que le chiffrement des données. Les buffers de travail Argon2 sont effacés. L’identifiant de méthode 2 est définitivement retiré : son décodage échoue avant toute dérivation, sans réaffectation ni conversion automatique d’un ancien volume.

La racine aléatoire du coffre possède des enveloppes distinctes pour le secret et la récupération. Les clés des espaces privés sont dérivées avec HKDF-SHA3-512 ; XGEN3 authentifie le profil, l’espace, l’objet et sa révision. La clé de récupération n’est conservée dans un objet chiffré que pendant l’installation inachevée. La finalisation supprime cet objet dans la transaction qui marque l’installation terminée.

Un petit enregistrement public de présentation contient langue, clavier, fuseau et accessibilité pour afficher le verrouillage avant déchiffrement. Ces indices ne sont pas une autorité : la copie chiffrée reprend la main après authentification. Le type de secret figure dans l’en-tête du coffre et est lié cryptographiquement à son enveloppe. Aucune identité de compte ni donnée applicative n’est incluse dans ces indices.

Les erreurs d’authentification déclenchent un délai croissant, persisté pour ne pas être remis à zéro par un redémarrage normal. Le verrouillage affiche le délai restant transmis par le superviseur ; éteindre puis rallumer l’écran ne permet pas de le contourner. QEMU ne possède ni enclave sécurisée, ni compteur anti-retour de confiance : restaurer une ancienne image du disque reste hors de cette protection. Les limites du coffre logiciel, du démarrage non vérifié et de la suppression logique restent celles décrites dans [Gen-Cypher](gen-cypher.md).

## Données IANA et validation

`timezones.bin` contient les règles IANA **2026e**, 485 zones, pour la plage de la RTC actuelle (1970 à début 2106). Sa génération est explicite : `python3 scripts/generate-timezones.py` lit les TZif locaux et les règles futures de `ZoneInfo`. Les données IANA sont dans le domaine public. Le build n’utilise pas la base de fuseaux de l’hôte et ne télécharge rien ; changer la version demande de régénérer et revoir cet artefact.

`messages.txt` est la source des catalogues typés, générés par `python3 scripts/generate-messages.py`. La traduction s’applique aux libellés de l’OS et des apps, jamais aux textes des utilisateurs. Les catalogues système/application sont séparés pour préserver le budget des images EL0.

Les tests couvrent les coupures lors de la finalisation, la reprise d’installation, le refus sans écriture des anciennes générations et des volumes occupés, les délais après redémarrage, la rotation/récupération des secrets, les espaces de compte, les données temporaires, les claviers physique et tactile, les gestes du schéma et les transitions UI. `python3 scripts/smoke_first_run.py` vérifie dans QEMU le provisionnement v7, une interruption avant finalisation, la reprise et la confirmation de récupération, l’accès sans compte puis le redémarrage/déverrouillage. Ce test refuse un disque utilisateur, utilise un schéma synthétique et ne conserve ni capture ni journal de clé de récupération.

Pour examiner le rendu natif avec une clé synthétique :

```sh
cargo run --release --locked --offline -p gen-simulator -- --setup-demo --output artifacts/setup-preview/frame.ppm
python3 scripts/export_ui_preview.py artifacts/setup-preview
```

Les séquences exportées couvrent le changement de page, le retrait du clavier et l’arrivée sur le bureau. Les tests `first_run_layout` vérifient les budgets GPU et la géométrie avec les formats d’écran adaptatifs ; `first_run_motion` vérifie l’inversion de transition, l’absence de secret sur la page sortante, l’annulation tactile et le fournisseur Cloud indisponible. Les tests de schéma vérifient l’inscription, la confirmation et l’authentification depuis les gestes réels.

`python3 scripts/smoke_first_run.py` utilise le schéma pour la création, l’interruption, la reprise de récupération et l’authentification après redémarrage. Le fonctionnement sur matériel physique reste à valider.

## Schéma et compatibilité

`gen-system::credential::Pattern` possède le geste, indépendamment de l’écran et
de sa densité. Il insère les points intermédiaires, détecte les traversées sur
des rapports tactiles espacés, interdit les répétitions et refuse les gestes de
moins de six points. Un relâchement valide avance vers la confirmation ou soumet
le déverrouillage ; une annulation efface le geste sans soumettre de préfixe.
Le tracé n’est visible que pendant le contact et disparaît avant la transition.

Le schéma a son identifiant propre dans l’en-tête et l’AAD du coffre. Les anciens
PIN restent disponibles uniquement pour ouvrir ou changer un coffre existant.
Passer au schéma nécessite une authentification puis deux tracés identiques ;
aucune conversion automatique ou réinitialisation des données n’est effectuée.
Gen-Cypher v7, Argon2id 32 Mio / trois passes, la clé de récupération et les délais
d’essai persistants sont conservés. Un schéma possède moins d’entropie qu’une
longue phrase secrète : le chiffrement ne supprime pas cette limite et les délais
du superviseur ne protègent pas une copie attaquée hors ligne. Le scellement à une
clé matérielle non exportable reste une capacité à porter par périphérique.

## Composition orbitale et coût de rendu

L’installation utilise le verre neutre du design system, avec des anneaux et repères lumineux comme éléments d’identité. La progression est regroupée en **Personnaliser**, **Protéger**, **Votre espace**. Accueil, verrouillage, récupération et attente partagent ce vocabulaire ; les couleurs portent l’état, pas de grandes surfaces opaques.

`views/setup/visuals.rs` compose les emblèmes, la présentation du schéma et la progression. `state/setup/pattern.rs` capture le geste et `gen-system::credential::Pattern` valide sa représentation canonique. La table entière des arcs appartient au composant partagé `components/orbit_points.rs`. `state/setup/feedback.rs` ne retient que des temps de présentation, sans valeur, position de touche ou historique de secret.

Les cercles complets utilisent une primitive de contour native ; les arcs et graduations utilisent des traits Q8 partagés par CPU et GPU. La géométrie repose sur une table entière existante, sans trigonométrie, allocation par image ni nouvelle texture. L’arrivée dure 280 ms, les réactions au toucher 360 ms ; elles soumettent leur dernière image puis cessent de demander des images. L’attente d’une opération reste explicitement indéterminée, sans faux pourcentage. Les animations réduites coupent les déplacements et réactions temporisées ; le contraste renforcé conserve les repères et silhouettes.
