# Installation native T40

**Procédure de laboratoire, avec perte possible de toutes les données Android.**
Le profil reste en recherche. Commencer par le [guide d’installation](../../docs/installation.md#appareil-android-physique).
Le nom T40 seul ne permet pas de choisir une image. Chaque installation et mise à jour passe par les
[admissions de sécurité](../../docs/device-safety.md) de son unité et de son image.
Les résultats datés en fin de document sont historiques.

## Deux images et un volume possédé

`installation.json` sélectionne explicitement les variantes suivantes :

| Variante | Volume | Durée |
| --- | --- | --- |
| `enrollment` | Initialisation autorisée du seul préfixe de userdata ; comparaison de la préimage, capacité et GPT vérifiés ; relecture complète | Retour Fastboot après 45 s |
| `standalone` | Montage de l'ancre exacte et du stockage existant ; aucune fonction d'initialisation | Aucun reset chronométré |

L'effacement des anciennes données utilisateur doit être explicitement autorisé
avec `--allow-data-reset`. Le pilote Rust écrit 264 secteurs : 128 Kio de contrôles
`gen-storage`, puis l'ancre de propriété de 4 Kio, dont le premier secteur est écrit
en dernier. Chaque CMD24 attend CMD13/READY ; le cache eMMC doit être désactivé.
Ce n'est ni une écriture Fastboot de userdata, ni une modification de GPT.
Les partitions firmware, calibration et recovery n'ont aucun writer dans ce parcours.

Les tailles Fastboot de boot/recovery restent vérifiées avant l'envoi du boot.
L'annonce Fastboot de userdata est conservée comme observation : elle n'est
jamais utilisée pour délimiter les écritures natives. Leur autorité vient de la
capacité eMMC, des deux GPT, du GUID de partition et de la préimage vérifiés
directement par Rust. Une différence d'annonce ne peut donc élargir le volume.

La version permanente refuse une ancre étrangère ou corrompue et des contrôles
vides ; elle ne formate jamais pour masquer une erreur. Les données du coffre sont
protégées par le runtime commun et gen-cypher v7, avec les paramètres Argon2id
existants. Aucun mot de passe de diagnostic n'est inclus dans l'installation.

Le préfixe est produit et relu par le vrai décodeur Rust `gen-storage`, dans un
fichier de 132 Kio. Aucune image hôte de 22 Go n'est nécessaire. La capture privée
de l'ancien premier secteur est intégrée seulement sous forme d'empreinte dans
l'image d'initialisation. Un changement de préimage fait refuser la conversion.

## Parcours du laboratoire

### 1. Prérequis propres à cette unité

Le point d'entrée reste `python3 tools/device-lab/main.py install --help`.
La sélection de périphérique et les commandes sont typées ; un profil inconnu
n'obtient aucun writer générique. Les chemins de sauvegarde et le profil tactile
proviennent des étapes d'inventaire et de qualification précédentes.

Conserver hors Git le numéro de série sélectionné, le répertoire du snapshot
original vérifié contenant `boot.img`, le binaire LK exact et la calibration
tactile de la carte. Les variables de cet exemple désignent ces valeurs locales.
Un rapport d’inventaire ne remplace aucun de ces fichiers. Avant toute
conversion, vérifier la sauvegarde séparée des données utilisateur et le
secours indépendant. Lire [DEVICE_LAB.md](DEVICE_LAB.md).

La préparation attend aussi `owned-prefix.img` et son descripteur
`ownership.bin` (les 128 premiers octets) dans le répertoire privé
`state/devices/mt6763-tablet/installation/`. Leur production est une étape
d’ingénierie, sous contrôle du responsable du port. La commande `owned-prefix`
de [l’outil volume](../../tools/device-lab/volume-tool/src/main.rs) utilise la
capacité et la géométrie GPT mesurées ainsi qu’un identifiant neuf par unité.
Le [validateur](installation_image.py) exige la géométrie qualifiée et la
relecture Rust. Ne pas réutiliser le descripteur d’un autre appareil.
En l’absence de ces preuves ou d’une correspondance exacte, s’arrêter ici.

Compiler l’outil de vérification hôte depuis la racine du dépôt, hors accès matériel.

```sh
cargo fetch --locked --manifest-path tools/device-lab/volume-tool/Cargo.toml
cargo build --locked --offline --release --manifest-path tools/device-lab/volume-tool/Cargo.toml \
  --target-dir target/device-probe/port-contracts
```

### 2. Préparer les images

La première préparation lit 512 octets de l’ancien volume si la préimage
est absente. Elle requiert l’accès ADB privilégié déjà autorisé sur l’unité
d’origine. Conserver cette capture privée. Relever le chemin du plan renvoyé
par le Lab dans `INSTALLATION_PLAN`.

```sh
python3 tools/device-lab/main.py install --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --step prepare \
  --snapshot "$ORIGINAL_SNAPSHOT" --bootloader-image "$EXACT_LK_IMAGE" \
  --calibration-profile "$TOUCH_PROFILE"
```

### 3. Vérifier les admissions

Pour chacune des deux images produites, renseigner `CANDIDATE_IMAGE` avec
son chemin exact. Le retour réservé de la première installation est le BOOT
d’origine de cette unité.

```sh
python3 tools/device-lab/main.py safety --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --image "$CANDIDATE_IMAGE" --rollback "$ORIGINAL_SNAPSHOT/boot.img"
```

L’image permanente doit satisfaire l’admission `permanent` et celle de
conversion l’admission `write-trial`. Reprendre toute restauration en attente.
Le plan et les contrôles de compilation seuls ne permettent pas de poursuivre.

### 4. Convertir uniquement après accord explicite

**Opération destructive.** `--allow-data-reset` autorise la perte des anciennes
données utilisateur. Réserver cette commande à la première installation qualifiée.
Pour une unité déjà installée, suivre directement la section de mise à jour.

```sh
python3 tools/device-lab/main.py install --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --step enroll --plan "$INSTALLATION_PLAN" \
  --allow-data-reset
```

La préparation construit les deux images, contrôle leurs marqueurs natifs,
firmware tactile, sources, portée d'écriture, ABI EL1/EL2 et chargement LK exact.
Le journal durable est créé avant écriture de boot. Au signal
`UNPLUG_USB_NOW`, débrancher l'USB ; rebrancher à l'arrivée automatique de Fastboot.
Observer la première configuration pendant l'essai, sans commencer la création
du secret de coffre pendant cette fenêtre limitée.

### 5. Confirmer les observations successives

Conserver le chemin du journal renvoyé par le Lab dans `INSTALLATION_JOURNAL`.
En cas de doute, consulter son état avant toute autre action.

```sh
python3 tools/device-lab/main.py install --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --step status --journal "$INSTALLATION_JOURNAL"
```

Ne valider cette étape qu’après observation réelle de l’écran de première configuration et du retour attendu.

```sh
python3 tools/device-lab/main.py install --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --step commit --journal "$INSTALLATION_JOURNAL" \
  --observed-first-run
```

Au signal USB, débrancher pour le démarrage normal permanent. Après observation
d'une interface fonctionnelle au-delà d'une minute :

```sh
python3 tools/device-lab/main.py install --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --step confirm --journal "$INSTALLATION_JOURNAL" \
  --observed-running
```

Ces observations ne sont pas inventées à partir d'un acquittement Fastboot.
Le compte cloud peut rester absent ; la première configuration et le coffre
utilisent le parcours local déjà commun à l'OS.

## Interruption et récupération

Pour mettre à jour une installation OGEN déjà initialisée, utiliser l’étape
**update**, avec son journal existant et une image permanente fraîchement vérifiée :

```sh
python3 tools/device-lab/main.py qualify-local --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --journal "$INSTALLATION_JOURNAL" --plan "$UPDATE_PLAN"
python3 tools/device-lab/main.py safety --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --image "$PERMANENT_IMAGE" --rollback "$PREVIOUS_OGEN_IMAGE"
```

Le reçu local vérifie la compatibilité et la reprise hôte ; il ne vaut pas
admission matérielle. `safety` liste les preuves encore manquantes. L'étape
suivante n'est exécutée que lorsque l'admission permanente est satisfaite :

```sh
python3 tools/device-lab/main.py install --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --step update --journal "$INSTALLATION_JOURNAL" \
  --image "$PERMANENT_IMAGE" --checks "$IMAGE_CHECKS" --observed-running
```

Le volume possédé, son GUID et son identifiant doivent correspondre à ceux de
l’image OGEN précédente. Cette étape écrit uniquement boot et conserve le profil
chiffré ; elle ne rejoue jamais l’initialisation du volume. L’image OGEN précédente
et l’intention d’écriture sont journalisées avant le flash. Observer la nouvelle
UI avant l’étape `confirm --observed-running`.

Le contrôle `host-owned-update-recovery` injecte une interruption à l'écriture,
au redémarrage et à l'attente de départ. Il vérifie le journal relu après chaque
panne, le refus de réessayer le candidat et la restauration du seul retour
réservé. Il couvre aussi une réponse de restauration perdue et le refus d'un
retour modifié, avec transport et stockage synthétiques ; il ne prétend pas
simuler la coupure électrique réelle de la tablette.

En cas d’échec d’une mise à jour, `--step rollback-update` restaure uniquement
l’image **OGEN** précédente enregistrée, depuis le Fastboot physique. Ce parcours
ne redémarre pas l’ancien OS constructeur sur userdata OGEN. Une version qui
précède le support du schéma ne peut pas ouvrir un coffre converti au nouveau
schéma ; les données restent préservées et nécessitent une version compatible.

`--step status` relit le journal de l'unité. `--step resume-return` réconcilie un
retour d'initialisation interrompu avec le Fastboot réellement connecté, sans
nouvelle écriture. Les anciens outils de diagnostic/restauration sont bloqués
pour cette unité dès l'engagement de sa conversion : l'ancien OS ne doit pas
être redémarré sur un volume désormais possédé par OGEN.

`--step rollback-boot` nécessite le Fastboot physique et réécrit uniquement le
boot original dont l'empreinte est vérifiée. Il laisse la tablette en Fastboot.
Si la conversion a commencé, le retour à l'ancien système nécessite ensuite une
réinitialisation des données depuis le recovery original. La conservation des
anciennes données n'est pas promise. Ni `fastboot -w`, ni une commande arbitraire
de formatage/partition ne sont exposés par cet installateur.

Le menu physique déjà vérifié s'ouvre tablette débranchée avec Marche/Arrêt +
Volume haut ; Volume haut sélectionne Fastboot et Volume bas valide. Recovery
reste l'original sauvegardé. Une perte de transport ne provoque pas de nouveau
flash automatique ni de faux état « installation réussie ».

### Accès au chargeur depuis « No Command »

« No Command » est l'écran du recovery conservé, pas un écran OGEN. Maintenir
Marche/Arrêt, donner un appui bref sur Volume haut, puis relâcher les deux
boutons pour afficher son menu. La sauvegarde exacte du recovery contient
**Reboot to bootloader** : sélectionner cette ligne avec les touches de volume
et valider par un appui bref sur Marche/Arrêt. Ce parcours évite le menu initial
à trois modes. Ne pas sélectionner Wipe data/Factory reset sur le volume OGEN.

Garder le câble branché pour observer le retour. Le succès exige la présence
Fastboot de l'unité explicitement sélectionnée sur le PC ; l'existence de
l'option dans la sauvegarde ne prouve pas que ce retour a eu lieu. Le recovery
peut exposer ADB `unauthorized`, ce qui ne permet pas de lui envoyer un reboot.
Une apparition USB `MT65xx Preloader` (`0e8d:2000`) de quelques secondes est
un autre état : elle ne vaut ni accès Fastboot, ni preuve de panne du câble,
ni autorisation d'utiliser un outil de flash préchargeur.

## Historique de qualification sur une unité

Au 13 novembre 2026, l'image permanente écrite est
`release-qualification-20261113-19` (`adeed017…abe8d`). Elle corrige la continuité
du menu public d'alimentation, des contrôles de ressources inutilisées et des
notifications, ainsi que l'annulation des commandes administratives rapides.
L'effacement privé au verrouillage reste obligatoire. Le même exécutable a réussi l'essai prolongé de dix minutes
et le secours autonome avant les services. Les 19 exigences d'admission sont
satisfaites ; le BOOT est écrit et acquitté, volume chiffré conservé. Le journal
attend l'observation du démarrage et des interactions avant confirmation.
GPU17 (`1e860b2a…2bb83`) est le retour compatible conservé ; ses passages au noir
observés pendant les transitions restent consignés dans [GPU.md](GPU.md).
Les étapes historiques suivantes ne remplacent pas les preuves propres à `19`.

Le 12 novembre 2026, le candidat GPU `release-qualification-20261112-09` a réussi
l'admission permanente sur l'exemplaire suivi : recharge native, dix minutes de
fonctionnement, fermeture durable et secours autonome avant les services.
Son BOOT a été installé sans réinitialiser le volume chiffré. L'utilisateur a
confirmé OGEN visible et le tactile réactif, puis signalé des défauts graphiques
pendant les gestes et changements de vue. **L'installation est présente ; la
stabilité interactive n'est pas acquise.** Voir le correctif et les preuves dans
[GPU.md](GPU.md). Les images suivantes doivent conserver leurs contrôles et
admissions propres ; les restaurations réservées restent accessibles.

Après une mise à jour déjà écrite, acquittée et observée, le Lab peut lire son
BOOT dans le Recovery d'origine sans le réécrire auparavant. Le reçu compare
les octets exacts et exige le journal de cette écriture, son observation UI et
l'absence de transaction ultérieure ou de politique USB en attente. Une simple
observation d'écran ne remplace donc pas une relecture. Cette voie qualifie
le retour existant, pas la stabilité du candidat suivant, et ne ferme aucune
restauration de diagnostic encore nécessaire.

Les mesures en lecture seule journalisées ensuite sous la phase courante ne
redatent pas la première confirmation UI de l'écriture. Une transaction BOOT
ultérieure reste invalidante. La révision hôte précédant cette correction est
rejouée explicitement pour la seule preuve physique brute : même observateur,
même firmware et même image de retour, sans modifier date, résultat ni digest.
La mesure de réserve et les preuves natives de chaque candidat restent propres.

Le démarrage depuis `boot`, le retour automatique Fastboot, l'écran, le tactile
calibré, l'aléa matériel et le stockage chiffré de qualification ont été observés
sur cet exemplaire. Le profil général reste `research` : ces preuves ne valident
pas encore les radios, l'audio, les caméras et les mises à jour OTA.

L'installation est distincte des diagnostics de 45 secondes. Son adaptation est
dans ce dossier ; le contrat de volume portable est dans
[`../volume-contract`](../volume-contract). Le noyau et les applications utilisent
toujours `gen_hal::Platform` et leur stockage/runtime commun. QEMU conserve sa
composition propre.
