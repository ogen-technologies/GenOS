# Consignes de développement OGEN

Ces règles s'appliquent à tout le dépôt, y compris aux nouvelles applications,
aux composants graphiques et aux futurs portages. Lire les documents liés au
sous-système modifié avant de proposer une autre architecture.

## Contrats à préserver

- [Contrats d'efficacité et procédure de validation](docs/performance-contracts.md).
- [Architecture système](docs/architecture.md), [UI](docs/ui.md),
  [rendu CPU](docs/cpu-graphics.md), [GPU](docs/display.md),
  [profils graphiques](docs/graphics-profiles.md), [HAL/BSP](docs/platforms.md).
- [Sécurité](docs/security.md) et [Gen-Cypher](docs/gen-cypher.md).
- [Qualification et récupération des périphériques](docs/device-safety.md).

## Frontières et chemins critiques

1. `crates/` contient les contrats et services réutilisables. Les adresses,
   registres, séquences de démarrage et particularités d'un appareil appartiennent
   à `devices/<identifiant>/`. L'ISA et ses routines natives appartiennent à
   `kernel/src/arch/`. Aucun contournement matériel dans une vue ou un composant.
2. L'UI reçoit des projections et émet des effets typés. Ne pas ajouter d'I/O,
   crypto, attente, polling ou appel de service bloquant dans dessin, geste,
   animation, interruption ou section critique. Le stockage et les services
   s'exécutent hors de la cadence graphique, avec files et échéances bornées.
3. Le rendu et les mises à jour répétitives des gestes n'allouent pas. Les scènes
   applicatives possédées peuvent être allouées à leur entrée/mise à jour et
   libérées à leur sortie, dans leurs capacités existantes ; ne pas les recréer
   à chaque frame. Préallouer le scratch, emprunter des tranches validées et
   réutiliser les plans/lignes. Toute nouvelle capacité doit être comptabilisée.
4. Réutiliser `Canvas`, les matériaux et icônes communs, `WindowBase`, le
   compositeur et les contrats `gen_graphics::cpu`/`gen_hal::scale`. Ne pas
   réimplémenter un filtre, une géométrie tactile, un chronomètre d'animation,
   une ombre ou un cache dans chaque vue. Faire évoluer la primitive commune.
5. Clipper avant de parcourir les pixels. Séparer les intérieurs uniformes des
   bords ; conserver les chemins par lignes, l'échantillonnage 1:1, les plans
   validés et les caches retenus. Pas de flou par icône ou par frame si le fond
   n'a pas changé, pas de nouveau tampon plein écran pour un effet local.
6. Chaque cache a un propriétaire, une capacité, une clé complète et un repli
   sûr. Distinguer géométrie publique et pixels privés. Une clé doit couvrir les
   révisions de contenu, géométrie, profil et sécurité dont le résultat dépend.
   Invalider/effacer les surfaces privées lors du verrouillage ou d'une révocation.
   Une optimisation ne peut pas supprimer ces effacements ni leur ordre.
7. Préserver les régions de dommages et les échéances au repos. Ne pas forcer
   un redraw intégral, une reconstruction GPU ou un réveil continu pour masquer
   un problème de synchronisation. Le verrouillage peut imposer un rendu complet.
8. Préserver le repli portable et les arrondis exacts. L'UI n'introduit pas
   d'`unsafe`. Le SIMD ARM64 reste borné, avec état vectoriel effacé, CPACR/DAIF
   rétablis et accès EL0 interdit selon le contrat actuel. Ne pas désactiver les
   contrôles de débordement globaux ou les validations de tranches pour gagner
   du temps ; justifier localement toute arithmétique explicitement modulaire.
9. Maximum, Équilibré et Low restent des choix explicites. Ne pas présenter une
   baisse de résolution, de qualité, d'accessibilité ou d'animation comme une
   optimisation algorithmique. Les durées de sécurité et paramètres crypto ne
   dépendent jamais du profil graphique.

## Navigation et main préférée

- Le bouton Retour d’une vue se place en haut à droite en mode droitier et en
  haut à gauche en mode gaucher. Utiliser `layout::navigation::back` et la même
  géométrie pour le dessin et les appuis ; réserver le titre avec `title`.
  Les actions secondaires restent vers l’intérieur avec `companion`.
- Une application déclare son retour par `View::back_navigation(true)` et traite
  `AppEvent::Back`. L’hôte place la commande, y compris dans Communication ;
  ne pas dessiner une seconde flèche à une position fixe dans le contenu.
- Le glyphe Retour, les textes et le pavé numérique conservent leur sens ; la
  main préférée déplace les ancrages et les gestes, sans retourner les glyphes.

## Déroulement d'une modification

- Pour un périphérique physique, qualifier l'alimentation et le secours avant
  les essais, puis la recharge native et le retour indépendant avant toute
  installation permanente ou conversion de données. Utiliser les admissions
  Device Lab ; un affichage réussi ou une compilation ne les remplacent pas.
  Préserver les restaurations déjà nécessaires et ne pas contourner une admission
  manquante par une invocation directe de Fastboot ou d'un script de carte.
- Examiner l'état Git avant toute édition ; préserver le travail déjà présent.
  Identifier le propriétaire du changement et les tests existants, puis agir
  dans cette couche plutôt qu'ajouter une voie parallèle.
- Pour une optimisation, conserver la référence compilée avant modification.
  Comparer à charge, profil, résolution et options identiques, avec pixels et
  compteurs de travail. Tester cache froid, cache chaud, changements de source,
  interruption de transition et verrouillage selon le chemin touché.
- Pour un changement du cœur/rendu, exécuter `source scripts/env.sh` puis
  `make verify-core`, rustfmt et Clippy sur les packages concernés. La matrice
  de [validation](docs/performance-contracts.md#validation-selon-le-changement)
  précise quand ajouter QEMU, ARM64 et mesures matérielles. `make verify`
  inclut les contrôles d'architecture et tous les tests hôte.
- Si un contrôle échoue, corriger la cause. Ne pas supprimer une assertion,
  ignorer un test ou relever une limite simplement pour passer. Une évolution
  légitime de contrat doit expliquer son coût, sa borne, sa sécurité, ses
  alternatives et ses mesures dans la même modification, avec tests adaptés.
  Cela relève de la revue technique, pas d'une demande d'autorisation systématique.
- Rapporter ce qui a réellement été testé. Le temps CPU hôte, les soumissions
  GPU et les FPS présentés sur matériel sont des mesures différentes. Conserver
  les cas défavorables et la latence haute ; ne pas additionner des gains qui
  se recouvrent. Un test réussi ne prouve pas l'absence de toute régression.
- Garder les compilations dans les caches existants, les rapports dans
  `artifacts/` et les preuves matérielles dans `state/devices/<identifiant>/`.
  Éviter les PPM et duplications massives de `target/`. Aucun test générique
  d'efficacité ne doit flasher un appareil ou utiliser un coffre personnel.
