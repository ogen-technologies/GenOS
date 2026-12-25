# Publications, widgets et services externes

Gen OS distingue les données privées d'une application, ses publications locales choisies par l'utilisateur, le plan visuel des widgets et une éventuelle requête externe. Une publication dite « publique » est consultable par les widgets du propriétaire : elle n'est ni publique sur Internet, ni librement lisible par une autre application. GDS/1 et GWP/3 sont des contrats versionnés propres à ce projet.

## GDS/1 : publication locale typée

Le catalogue actuel contient sept champs stables : temps de session, nombre d'accès autorisés, nombre de décisions du moniteur, aperçu d'une note, nombre de notes, état d'Atlas et état de Capture. Les trois observations système sont visibles par défaut. Chaque champ d'application demande un consentement distinct dans **Paramètres → Données pour les widgets**. La source affichée vient du schéma de confiance, pas du texte envoyé par l'application.

Notes publie les champs autorisés après une écriture valide ou après l'activation explicite de leur partage. Atlas et Capture peuvent publier leur état après exécution. Le catalogue associe chaque identifiant à son propriétaire et à son type. Ce catalogue concerne les démonstrations intégrées. Les applications installables déclarent leurs champs dans leur manifeste signé et utilisent GDS/2, décrit ci-dessous.

Une application EL0 peut appeler `WIDGET_PUBLISH` (syscall 7), avec adresse et longueur en `x0` et `x1`. Le noyau valide les pages, copie au plus 128 octets, puis transmet le contenu à `Shell::publish_widget`. Le décodeur accepte au plus 92 octets. Le sujet vient du contexte de tâche ; un argument d'identité supplémentaire n'est pas utilisé.

| Position | Contenu |
| --- | --- |
| 0..4 | Magic ASCII `GDS1` |
| 4..6 | Identifiant de champ, entier u16 little endian |
| 6 | Type : 0 texte UTF-8, 1 entier i64 little endian, 2 booléen |
| 7 | Réservé ; doit être zéro |
| 8..12 | Durée de validité en secondes, u32 little endian, de 1 à 3 600 |
| 12..fin | Valeur : texte de 80 octets maximum, nombre de huit octets ou booléen d'un octet 0/1 |

La valeur doit correspondre au type déclaré par le catalogue. Les champs actuels sont des textes et des nombres ; le décodeur prévoit aussi les booléens pour de futurs schémas. Versions, champs inconnus, types incompatibles, tailles invalides, caractères de contrôle et marqueurs bidi de surcharge sont refusés. Le texte n'est jamais interprété comme HTML, script, chemin de fichier ou instruction.

Le broker vérifie propriétaire et consentement avant publication. L'adaptateur `crates/shell/src/publications.rs` observe le même temps monotone que le moniteur de permissions. Un recul lors d'une publication ou d'une activation de partage ferme le moniteur jusqu'au redémarrage ; une lecture seule rejette un temps inférieur à la dernière observation sans modifier l'état. Les vues n'obtiennent jamais le broker brut : seuls `widget_shared`, `publication_revision` et `widget_value` leur sont exposés.

À la lecture, l'adaptateur revérifie consentement, verrouillage et échéance. L'instant exact d'expiration est refusé ; une lecture antérieure à la publication est rejetée. Activer un champ de Notes ne republie que ce champ : aucune autre échéance n'est prolongée. Révoquer un champ retire sa valeur consultable, même après une anomalie d'horloge. L'arrêt global révoque toutes les publications d'applications. Le stockage est borné et en RAM, sans prétention d'effacement physique de tous les anciens octets.

Ces consentements sont distincts des permissions d'accès à un périphérique ou de partage d'une note à un autre destinataire. Publier un champ ne confère aucun droit réseau, aucun droit de lecture des fichiers d'une autre application et aucun droit d'administration. Les observations système sont produites par le superviseur ; une application ne peut pas publier sous leur identité.

## GWP/3 : plan de widgets

`Plan { version: 3, items }` décrit jusqu’à douze identités de cartes sur quatre colonnes, dans 96 cases de géométrie au maximum. Un `Widget` contient le champ lié, la présentation, l’accent, la cellule, la largeur (1, 2 ou 4), la hauteur (1 ou 2) la pile (0 pour une carte indépendante, sinon le plus petit slot membre + 1), et ses tags locaux. Tous les membres d’une pile partagent cellule et dimensions ; une pile occupe une seule empreinte. Il n’y a ni code, ni URL, ni expression exécutable dans le plan.

`Board::apply` valide la version, la géométrie, le propriétaire canonique des piles, leurs membres, les chevauchements et la compatibilité présentation/type avant de remplacer le plan. Une erreur conserve intégralement la disposition. Le groupement, le déplacement, le redimensionnement, l’extraction et le retrait utilisent ce même contrat. Un plan GWP/1 est validé dans sa grille historique à deux colonnes avant migration : une carte 1 × 1 devient 2 × 2, une double devient 4 × 2, sans perte de champ ou de style. OGDP/11 persiste la géométrie, les tags, l’apparence et la concentration optique. OGDP/1–10 reste lisible ; les documents antérieurs à OGDP/9 reçoivent des tags vides et les nouvelles préférences visuelles prennent les valeurs originales. GWP/2 conserve sa géométrie sans tags et migre vers GWP/3. Une soumission historique identique ne modifie pas la révision. Un ancien noyau limité à OGDP/8 refuse le nouveau format.

Chaque widget possède au plus quatre tags, un mot alphanumérique avec tiret ou soulignement facultatif. Un mot occupe au plus 24 octets UTF-8 ; le jeu complet tient dans 32 octets, terminaisons incluses. Le type `Tags` possède ses octets et valide chaque mutation de façon atomique : pas de doublon de casse/accent, caractère de contrôle, chemin ou texte exécutable. Le décodeur exige la forme canonique et refuse troncatures, doublons et remplissages ambigus. Ces limites gardent les préférences dans leurs 4 Kio existants, y compris avec douze widgets et le catalogue maximal. Les tags restent attachés à leur widget lors des regroupements et redimensionnements. Leur dernière utilisation supprimée les retire aussi des suggestions ; aucun historique parallèle ne conserve les mots.

La recherche de Supervision combine les tags par **ET**, avec correspondance exacte des mots terminés et préfixe pour le dernier mot en cours de saisie. Casse et accents français sont normalisés pour la correspondance ; l’écriture choisie reste affichée. Les quatre suggestions locales réutilisent les tags du tableau, respectent le mot au curseur et les autres filtres, et éliminent les doublons. Les résultats montrent les véritables cartes et leurs projections autorisées. Les noms de sources ne deviennent pas implicitement des tags. Ce filtre n’émet aucune requête G-CLOUD, même en présence d’un compte. Les tags sont des préférences chiffrées par la persistance existante, pas des publications GDS ni des autorisations. Les diagnostics `Debug` ne montrent que leur nombre.

Un plan peut demander un champ privé, mais le widget affiche alors « Donnée privée » : créer ou regrouper des vues n’accorde aucun consentement. Une pile ne retient que des références et des dimensions ; les valeurs sont toujours projetées par le broker avec les mêmes échéances et contrôles de révocation.

Le bureau expose ses préférences en lecture seule. Ses méthodes contrôlent les mutations et leur révision ; un plan refusé ne modifie ni disposition ni révision. `UiState::apply_widget_plan` est l'entrée de composition : elle valide via le bureau et invalide le rendu uniquement après un changement accepté. Il n'est pas nécessaire de modifier les vues pour raccorder un futur fournisseur de plans à cette frontière.

Le futur assistant IA pourra proposer un `Plan` à cette frontière, puis le faire prévisualiser et valider par l'utilisateur. Aucun appel à une IA ni parseur de plan distant n'est présent aujourd'hui. Les transformations, agrégations et graphiques supplémentaires devront être ajoutés comme des opérations bornées et vérifiables. Le fournisseur IA ne doit pas recevoir automatiquement les publications disponibles sur l'appareil.

## Recherche et G-CLOUD

`Query` contient au plus 64 octets UTF-8, permet la suppression d'un caractère complet et rejette les contrôles. La recherche d'applications utilise le catalogue local, avec correspondance insensible à la casse et normalisation des accents courants. Aucune frappe n'est envoyée à un service externe. En mode simple, Entrée ouvre le premier résultat local ; une absence de résultat ne déclenche aucun envoi réseau.

`Session` sépare le texte, le mode (`Simple` ou `Assistant`), l’état de traitement et les réponses de leur rendu. `Request` porte un identifiant monotone, le mode et une copie bornée de la requête. Modifier le texte, changer de mode, fermer la recherche ou verrouiller la session invalide les réponses précédentes ; déplacer le curseur ne les invalide pas. Le compteur n’est pas remis à zéro à la fermeture ou au verrouillage. Les textes des requêtes possédées et des réponses sont effacés à leur destruction.

`Response` représente soit trois suggestions typées (application par `AppId` ou service par identifiant opaque), soit une réponse textuelle de 512 octets maximum. Les réponses se présentent dans l’espace libre au-dessus du champ, sans imposer une nouvelle route. Une réponse ne déplace pas le focus et n’exécute aucune action ; une cible applicative est revalidée dans le registre au toucher. Le futur adaptateur de services devra autoriser séparément leur exécution. Aucun code, URL exécutable ou format de rendu distant n’est accepté par ce contrat.

`ServiceSearchProvider` reçoit une `Request` seulement par soumission explicite. `search::submit` vérifie successivement : profil cloud autorisé, compte connecté, consentement pour cette requête. En mode local ou sans connexion, le fournisseur n'est même pas appelé. Aucun contenu de widget, note privée, historique ou autre contexte n'est joint implicitement. `UiState::complete_search` n’accepte que la réponse à la demande encore active ; le centre de contrôle peut la recouvrir sans être fermé par son arrivée. Le mode assistant et ses réponses sont préparés dans le contrat et le rendu, mais aucun sélecteur IA ni service IA connecté n’est exposé actuellement.

`Account` sépare le profil `LocalOnly` / `CloudOptional` de l'état de connexion.
Revenir au mode local retire la session en ligne. L'inscription et la connexion
OGEN sont désormais possédées par le service Cloud : clé de profil scellée,
challenge ML-DSA lié à l'origine, TLS authentifié et adoption du compte après
réponse courante. Le protocole et les conditions du serveur sont décrits dans
[OGEN Cloud](../server/cloud/README.md). Le fournisseur de recherche embarqué
reste `UnavailableProvider` ; une connexion de compte n'exporte donc aucune
frappe ni donnée de widget vers une recherche distante.

L'adaptateur réseau exige CA, nom HTTPS, adresse et port explicitement configurés,
une horloge qualifiée, un coffre local ouvert et la politique réseau courante.
Le jeton opaque reste dans le service et expire sans polling au repos ; ni l'UI
ni une application ne le reçoivent. Les mutations du portefeuille passent par
les [projections de métadonnées](key-portfolio-ui.md) ; les enveloppes restent
hors rendu. Les consentements de publication locale sont indépendants de toute
autorisation d'export cloud.

## Vérifications

Les tests hôte couvrent consentement par champ, usurpation d'un propriétaire, révocation, expiration, verrouillage, bornes du format, plans invalides appliqués de façon atomique, limites de favoris et requêtes externes bloquées avant appel du fournisseur. Les tests de rendu vérifient qu'un texte sans espaces ou un entier extrême reste dans sa carte.

Sept tests supplémentaires s'exécutent réellement en EL0 : publication initialement refusée, identité imposée par le noyau, publication autorisée, révocation, verrouillage, pointeur noyau refusé et enveloppe invalide. Les essais QEMU relient ensuite un vrai lancement de Notes à un widget par activation graphique explicite du champ, sur GICv2 et GICv3.

## GDS/2 : champs d’applications installées

Une déclaration signée comprend clé stable, libellé, type et TTL de 1 à 86 400 secondes. Le noyau déduit le propriétaire de l’instance EL0 ; l’application ne fournit aucun AppId dans son message. Le syscall 12 reçoit au plus 88 octets : `GDS` suivi de l’octet version 2, index de champ u8, type u8 (texte 0, entier 1, booléen 2), longueur u16 little endian, puis la valeur (texte UTF-8 de 80 octets, entier i64 ou booléen 0/1).

Le broker exige à la fois le droit DataShare et le consentement individuel du champ. Il lie la valeur à l’empreinte de la version installée. La lecture revérifie ces conditions, le verrouillage et le TTL. Une mise à jour, une instance périmée, un type incorrect ou un champ supprimé ne peut pas réutiliser une ancienne publication. Les 128 emplacements sont bornés, locaux et volatils. Les consentements natifs sont chiffrés ; les publications ne constituent pas une base librement requêtable par les autres applications.

Le SDK fournit `publish_text`, `publish_integer` et `publish_boolean`. Le compteur autonome publie son nombre uniquement lorsque les deux consentements sont ouverts. Les écrans Paramètres et le sélecteur de widgets énumèrent les champs du registre, sans modifier les vues pour chaque nouvelle application. Placer une carte ne change jamais une permission.

Le [codec d’apparence OGDP/11](appearance.md#persistance) compacte la grille des
contrôles et maintient le plafond de 4 096 octets, avec une preuve supérieure de
4 077 octets. Il ne modifie ni GDS, ni les droits, ni les formats cryptographiques.
