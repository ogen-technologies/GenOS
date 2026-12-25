# Utiliser et tester OGEN OS dans QEMU

Commencer par le [guide d’installation](installation.md). Les commandes suivantes
se lancent à la racine du dépôt, après chargement de l’environnement avec
`source scripts/env.sh`. Le parcours de démonstration et la console
d’administration concernent la carte ARM64 virtuelle.

## Interface mobile

Sur l’accueil, glisser vers la gauche ouvre Applications et vers la droite
ouvre Supervision. Un geste vers le haut depuis la zone inférieure développe
Communication. Glisser depuis le haut ouvre les contrôles rapides.
Le geste inverse les replie. Un appui long donne accès à l’édition.

Le [bureau PC](pc-desktop.md) utilise des fenêtres. Le logo OGEN ouvre
Supervision et les contrôles, tandis que le bouton des applications se
trouve dans le dock.

Un appui sur la loupe ouvre la recherche ; une fermeture ou une réouverture reprend l’animation depuis sa position courante. Le clavier et le pointeur réveillent le noyau par interruption, afin que les clics qui suivent des mouvements rapides soient traités sans attendre le prochain rafraîchissement.

Le clavier AZERTY apparaît depuis le bas. Maintenir une lettre propose ses accents ; glisser sur la barre d'espace déplace le curseur. Il comporte majuscules et verrouillage, chiffres, symboles, effacement continu et actions de curseur. La flèche descendante le replie ; toucher le champ le réaffiche. La recherche reste locale et les frappes ne sont pas journalisées.

## Profils ARM64

`make run GIC=3` utilise le contrôleur GICv3. Choisir une définition se fait au lancement ; le profil par défaut est modifiable dans `config/displays.toml`.

```sh
make displays
make run SCREEN=phone-fhd          # 1080 × 2400
make run SCREEN=phone-qhd GIC=3 GRAPHICS=auto # 1440 × 3200
make run SCREEN=1200x2600          # dimensions personnalisées
make display-info SCREEN=phone-qhd
```

Le clavier et la capsule Communication suivent leurs ancrages inférieurs ; la recherche se place selon le contexte et les listes utilisent la hauteur disponible. `LAYOUT=classic` conserve la composition historique 480 × 800. Le rendu GPU natif est sélectionné automatiquement après validation EGL/VirGL ; `GRAPHICS=virgl` le rend obligatoire et `GRAPHICS=ramfb` force le repli logiciel. Les formes restent nettes à la définition physique et les textes utilisent des atlas de densité adaptée. Voir les [profils, budgets et limites](display.md). Ces commandes ne démarrent ni ne modifient la tablette USB.

| Touche dans la fenêtre | Action |
| --- | --- |
| F12 court | Bouton latéral : verrouiller et éteindre l’affichage ; second appui pour réveiller l’écran verrouillé |
| F12 maintenu | Menu système : veille, arrêt ou redémarrage avec confirmation |
| H / C / J | Accueil / Accès / Activité, lorsqu'aucun panneau n'est ouvert |
| Entrée / Échap | Détails depuis Accès, premier résultat dans Recherche / fermer le panneau |
| Espace | Ouvrir/fermer la session de développement, sans code secret |
| Flèches | Choisir une ressource |
| Tab | Choisir une application de démonstration |
| R | Exécuter l'application sélectionnée en EL0, avec ses droits actuels |
| 1 | Autoriser une opération, pendant au plus 60 secondes |
| 2 | Autoriser au premier plan pendant 60 secondes |
| 3 | Autoriser dans tout état de premier plan pendant 60 secondes |
| D | Révoquer la règle sélectionnée |
| X | Activer/désactiver la coupure globale de cette ressource |
| T | Tester l'accès ; un pilote absent est signalé |
| P | Révoquer tous les droits, activer toutes les coupures, fermer la session et vider les notes |

Les raccourcis administrateur (Espace, flèches, Tab, R, 1/2/3, D, X, T, P) fonctionnent uniquement dans Accès et son panneau de permission. Les autres panneaux capturent le clavier ; la recherche traite les lettres comme du texte. Pendant la fermeture d'un panneau, les frappes ne traversent pas vers la vue masquée.

La commande série `ui power` simule le même bouton que F12. Au réveil, glisser vers le haut, toucher le cadenas ou appuyer sur Entrée ouvre le déverrouillage. Avec un disque configuré, le déverrouillage du coffre reste obligatoire. En mode temporaire, « Session temporaire » ouvre explicitement une session de développement sans authentification. Le contrôle **Verrouillage** du centre de contrôle affiche directement l’écran verrouillé. QEMU simule un écran noir ; l’arrêt physique de la dalle et la veille du SoC nécessitent les pilotes de la cible.

La souris QEMU est reçue comme un pointeur absolu via virtio-input ; les coordonnées suivent la même mise à l'échelle que l'image. Un clic doit commencer et finir sur le même contrôle, sans glissement. Les permissions clavier expirent après 60 secondes ; l'interface propose 1 minute, 10 minutes ou 1 heure pour le prochain choix de règle, et la console permet une durée précise de 1 à 86 400 secondes. Les préférences permettent de désactiver les animations ou la transparence.

## Exemple dans la console de démonstration sans disque

Lancer `GEN_OS_TEMPORARY=1 make run`, puis saisir ces commandes dans le terminal série.

```text
unlock
app notes
select files-write
allow always 120
run
select files-read
allow always 120
read
select share
allow once 60
share-grant atlas text 60
share-send atlas
app atlas
select files-read
allow once 60
inbox
audit
panic
```

`help` affiche toutes les commandes. `status` distingue la règle configurée de son effet actuel. `always` signifie « autorisé même en arrière-plan » : la durée, le verrouillage et les coupures continuent de s'appliquer. `try` consomme une autorisation à usage unique même si le pilote est indisponible : il teste l'opération autorisée. `panic` est l'arrêt global des accès, pas une exception CPU.

Sans disque attaché, les réglages disparaissent au redémarrage. Avec un profil chiffré, les règles durables, le registre, les consentements des champs natifs, les favoris et les dispositions des widgets sont conservés. Les notes de démonstration, les publications et le journal restent en RAM. Une boîte de réception contient au plus un message de 128 octets et refuse un nouveau message tant que le précédent n'est pas lu. Les libellés des données partagées sont attribués par le service : une note est toujours du texte.

## Vérification et aperçu

Les [consignes de développement](../AGENTS.md) et les
[contrats d'efficacité](performance-contracts.md) encadrent les changements
du cœur et des vues. `make verify-core` contrôle les dépendances entre couches,
les allocations pendant le rendu, les budgets et les tests graphiques ciblés.
Ces garde-fous sont également inclus dans `make verify`.

```sh
source scripts/env.sh
make verify
make demo
```

`make verify` exécute les tests Rust, les tests hors ligne de l'inventaire matériel, rustfmt, Clippy avec avertissements interdits, le contrôle ELF, puis une matrice QEMU ARM64 GICv2/GICv3. Elle exerce les swipes diagonaux et les départs hésitants, les favoris du header, la composition du lanceur, la recherche directe, la saisie tactile et physique, les accents, le curseur, la disposition des widgets, la publication de données, les droits à usage unique et la coupure globale. Chaque variante exerce aussi 34 contrôles EL0 : attaques mémoire, pointeurs invalides, usurpation d'identité, mémoire privée, interruption d'une boucle infinie avant et après le démarrage de l'ordonnanceur, permissions et partage. Trois autres images provoquent des fautes mémoire du noyau et vérifient leurs syndromes ARM. Un démarrage supplémentaire vérifie l'affichage 800 × 1280, les swipes capturés jusqu'aux marges et le rejet des clics dans ces marges. Les images de test ont des répertoires de compilation séparés du binaire normal. `make test-tools` fonctionne sans tablette et vérifie aussi les profils d’affichage et la cohérence des images publiées. `make smoke-displays` ajoute une matrice de huit définitions, dont Full HD+, QHD+, 4K portrait et deux formats personnalisés ; elle vérifie le framebuffer, les budgets mémoire, le clavier, les gestes et les permissions.

Les journaux et captures sont dans `artifacts/`, notamment `qemu-ui-gic3-home.png`, `qemu-ui-gic3-permission.png`, `qemu-800x1280.png` et `gic3-el0-selftest.log`. `make demo` utilise les mêmes bibliothèques Rust sur l'hôte et exporte les vues et les étapes de personnalisation du centre de contrôle en PNG dans `artifacts/ui-preview/`. Si Pillow est installé, il exporte aussi `permission-motion.gif`, `search-motion.gif` et `control-center-motion.gif`, à partir des véritables images des transitions. Cette commande ne démarre pas le noyau et ne sait pas exécuter EL0. Les compilations Cargo ordinaires ne nécessitent pas Pillow.

Les vues du clavier sont `ui-18-keyboard.png` à `ui-23-keyboard-hidden.png`, avec `keyboard-motion.gif` pour son apparition. `cargo run --release --locked --offline -p gen-simulator -- --keyboard-demo --output artifacts/ui-preview/frame.ppm` génère seulement leurs sources PPM. Les captures d'intégration sont `artifacts/keyboard-gic*-*.png`.

```sh
python3 scripts/ppm_to_png.py artifacts/frame.ppm artifacts/frame.png
```

Les exports suppriment leurs PPM intermédiaires après conversion réussie en PNG/GIF. Sans Pillow, les images d’animation sont conservées en PNG compressé. `python3 scripts/export_ui_preview.py artifacts/ui-preview --keep-frames` conserve explicitement les sources pour débogage. Les captures QEMU ne gardent que les PNG. Les builds de développement et de test désactivent le cache incrémental ; `make clean` supprime les compilations régénérables de `target/`, sans toucher aux sources ni aux outils de `.tools/`.

Pour vérifier seulement le défilement des widgets, sans générer toutes les animations :

```sh
cargo run --release --locked --offline -p gen-simulator -- --widgets-demo --output artifacts/widgets-scroll/frame.ppm
python3 scripts/export_ui_preview.py artifacts/widgets-scroll
```

## Structure

```text
kernel/src/arch/   Entrées ARM64 et x86-64, MMU, exceptions, timer et primitives MMIO
kernel/src/drivers/ Pilotes réutilisables, paramétrés par la plateforme
kernel/src/platform/ Sélection compilée du BSP, alias génériques
devices/           Profils, compositions, preuves et références par appareil
devices/support/  Bibliothèque hôte : construction, déploiement, inspection et sauvegardes
scripts/device.py Point d'entrée compatible vers devices/support/
crates/hal/        Contrats matériels, événements neutres, surfaces et plan mémoire
crates/abi/        ABI de syscalls et validation ELF/utilisateur sans unsafe
user/demo/        Démonstrations EL0 intégrées
user/builtin/     Frontends EL0 des apps du dock, Notes et Atlas
crates/builtin-apps/ Logique des apps intégrées, services privés et scènes bornées
user/counter/     Application installable distincte, données privées et publication typée
crates/app-contract, app-sdk, apps/ Contrats, SDK et registre applicatif
crates/crypto, package, storage, runtime/ Coffre, paquets et persistance
crates/network, store/ HTTPS borné et catalogue
server/cloud, store/ Services optionnels Gen-Node et Gen-Cypher WASM
vendor/gen-cypher/ Source fournie et port Rust no_std
crates/desktop/    Catalogue, favoris, données de widgets, plans, recherche et compte
crates/policy/     Moniteur de permissions no_std, sans unsafe, rendu sans allocation par image
crates/shell/      Administration, parseur borné, notes et messages en RAM
crates/ui/         État UI, thèmes, composants, vues et compositeur sans unsafe, rendu sans allocation par image
crates/simulator/  Exécutable hôte pour manipuler et exporter la même UI
scripts/          Lancement, tests QEMU, contrôle ELF, inventaire de tablette
docs/             Architecture, limites de sécurité et portage matériel
```

Voir [l'architecture de l'interface](ui.md), [les contrats de données et de cloud](data-contracts.md), [l'architecture système](architecture.md), [le modèle de sécurité](security.md) et [le portage tablette](tablet-port.md).
