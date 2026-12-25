# Diagnostic natif ARM64

Ce petit exécutable Rust teste le transfert du firmware vers OGEN. Il ne contient ni Linux, ni Android, ni stockage, ni interface de configuration. Le succès de son transfert USB n'est jamais considéré comme un démarrage natif confirmé.

## Frontières

- `crates/boot` : décodage FDT borné, sans allocation ni `unsafe`, vérification des régions mémoire.
- `devices/boot-probe` : en-tête ARM64, entrée EL1/EL2, pile, exceptions et séquence de diagnostic ; fenêtre de chargement de `0x40080000` à `0x40200000`.
- `devices/mt6763-tablet/handoff.rs` : contrat MediaTek de framebuffer, recoupé avec la réservation FDT. Les anciennes propriétés annexes du firmware ne peuvent pas remplacer le tag complet.
- `devices/<carte>/probe.rs` : console, repères visuels et redémarrage propres à la carte. Les trois surfaces du scanout T40 sont traitées, car une couche opaque du chargeur peut recouvrir la première.
- `devices/<carte>/probe.json` : identité du chargeur, originaux admis, bornes et mode de démarrage firmware. Ces paramètres restent hors de l'OS commun.
- `devices/support/` : emballage et opérations USB sur l'ordinateur, distincts du déploiement d'une version de l'OS.

Le diagnostic n'active pas la MMU, l'isolation des applications, les radios ou le stockage. Il ne constitue donc pas un environnement pour des données confidentielles. L'anneau avec croix blanche et barre animée sert uniquement de preuve visuelle recherchée. Le redémarrage PSCI est demandé après 45 secondes ; un firmware qui ne réalise pas ce retour peut nécessiter le bouton physique.

Le mode `trace-only` désactive les accès à l'écran et à l'UART physique. Il inscrit ses jalons dans la console RAM non ECC réservée par le firmware, puis demande un redémarrage. Sur la T40, le journal conserve au plus 16 lignes de moins de 128 octets chacune ; un délai de 12 secondes laisse le temps de retirer l'USB pour éviter un retour en mode charge. QEMU conserve son retour immédiat. Les dimensions et l'emplacement sont recoupés avec le DTB et les paramètres du noyau installé avant transfert. Un ancien en-tête valide permet un repère précoce ; les jalons sont aussi conservés dans le petit BSS du diagnostic, pour être publiés après validation de la réservation si l'ancien en-tête a disparu. La signature est publiée en dernier pour qu'une interruption n'expose pas un en-tête partiel au lecteur suivant. Aucune partition ne sert à ces traces.

Le protocole du petit journal est encodé en Rust dans `gen_boot::trace`, sans code de noyau tiers lié. L'outil hôte ne relève que les lignes `OGEN_BOOT_V1`, en conservant leur état avant/après : le tag de format seul n'est ni une preuve de fraîcheur ni une attestation matérielle. `stage=00000040` signifie que le code Rust a validé le DTB et atteint sa demande de redémarrage ; `000000e1` contient le syndrome CPU et l'adresse de l'exception. L'absence de trace ne prouve pas l'absence d'exécution : un reset firmware peut perdre cette RAM.

Sur la T40, `00000012` conserve le SCTLR du niveau d'entrée avant transition et la fréquence lue du timer ; `00000013` conserve le SCTLR EL1. `00000032` mesure les ticks du premier rendu complet ; `00000041` marque la fin chronométrée avant la demande PSCI. Les mises à jour successives `00000031` remplacent leur dernière ligne, sans supprimer les jalons CPU. Une garde non bloquante empêche une exception du journal de réemprunter son stockage mutable ou de boucler sur un verrou.

## Construire

```sh
source scripts/env.sh
cargo build --locked --offline --release --target aarch64-unknown-none-softfloat \
  --target-dir target/device-probe -p gen-boot-probe
LD_LIBRARY_PATH="$PWD/.tools/rust/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
  .tools/rust/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-objcopy -O binary \
  target/device-probe/aarch64-unknown-none-softfloat/release/gen-boot-probe \
  target/device-probe/probe.bin
```

La cible de vérification QEMU utilise `--features qemu` et un répertoire `target/device-probe-qemu` distinct. Elle vérifie le DTB, imprime `PROBE_QEMU_PASS` et demande un redémarrage. Avec `virt-8.2,virtualization=on`, elle exerce aussi l'entrée EL2 et le conduit PSCI SMC ; sans cette option, l'entrée EL1 et HVC sont testées.

Pour le diagnostic sans affichage, compiler avec `--features trace-only` dans `target/device-probe-trace`, convertir son ELF propre, puis utiliser `probe-package --mode trace`. Ne pas réutiliser par erreur le binaire d'une autre variante.

`probe-package` conserve uniquement les métadonnées de conteneur et le DTB du firmware original. L'exécutable compressé est intégralement remplacé par Rust. La commande firmware `bootopt` est conservée explicitement par le profil ; les arguments du système installé sont retirés. L'alignement du DTB, les tailles, l'identifiant du conteneur v1, les empreintes et le contenu décompressé sont vérifiés avant transfert.

```sh
python3 scripts/device.py probe-package --device mt6763-tablet \
  --raw target/device-probe/probe.bin --stock-boot "$TABLET_SNAPSHOT/boot.img" \
  --output target/device-probe/temporary.img
python3 scripts/device.py probe-run --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --image target/device-probe/temporary.img
```

`TABLET_SNAPSHOT` désigne le dossier privé d'une sauvegarde vérifiée, `TABLET_SERIAL` le transport USB explicitement choisi. Les sorties existantes ne sont jamais écrasées par l'emballage. Les originaux restent en lecture seule.

## Essai recovery et reprise

Un essai par `recovery` est une écriture réelle et temporaire de cette seule partition. Il vérifie les originaux, le chargeur déverrouillé, la géométrie et une batterie d'au moins 50 %. L'image d'essai conserve aussi l'overlay DTBO de la récupération d'origine. Il ne remplace pas `boot` et n'efface rien.

```sh
python3 scripts/device.py probe-package --device mt6763-tablet \
  --raw target/device-probe/probe.bin --stock-boot "$TABLET_SNAPSHOT/boot.img" \
  --stock-recovery "$TABLET_SNAPSHOT/recovery.img" \
  --output target/device-probe/recovery-trial.img
python3 scripts/device.py probe-trial --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --snapshot "$TABLET_SNAPSHOT" \
  --image target/device-probe/recovery-trial.img
```

L'intention d'écriture est enregistrée et synchronisée sur disque **avant** la commande USB. Une réponse incertaine déclenche la restauration ; l'écriture du diagnostic n'est pas répétée automatiquement. Les octets transmis sont figés dans un fichier temporaire. La restauration réécrit la sauvegarde exacte de `recovery`, puis vérifie ses 32 Mio et l'empreinte de `boot` depuis le système revenu.

Les journaux privés résident dans `state/devices/<carte>/trials/`. `restore_pending: true` signifie que la restauration n'est pas confirmée, y compris après débranchement, extinction ou interruption de l'hôte. Si le système revient seulement en mode charge, le rallumer avec son bouton. Pour reprendre depuis le bootloader ou le système habituel :

```sh
python3 scripts/device.py probe-restore --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --snapshot "$TABLET_SNAPSHOT"
```

Ajouter `--journal CHEMIN_DU_JOURNAL/session.json` pour rattacher la reprise à un essai précis. Après vérification des empreintes, son indicateur `restore_pending` est levé et les deux journaux sont reliés. Le journal d'un autre appareil ou d'une session déjà résolue est refusé.

La reprise surveille pendant 150 secondes le retour du système habituel **ou** du Fastboot sélectionné, y compris si ce dernier apparaît après le lancement de la commande. Une expiration ou une interruption conserve explicitement la restauration en attente et sa cause. L'arrivée en Fastboot ne dispense jamais des contrôles d'identité et de géométrie ; un acquittement d'écriture ne suffit pas à clore le journal sans relecture des deux partitions.

Sur la T40 observée, l'USB `0e8d:20ff` avec une seule interface HID ne fournit aucun transport ADB ou Fastboot. Un écran noir dans cet état ne permet donc pas de restaurer par ces outils. Le menu physique `Select Boot Mode` comporte `Recovery`, `Fastboot` et `Normal` ; Volume haut déplace la sélection et Volume bas la valide. Pour une reprise, sélectionner Fastboot puis brancher l'USB. Ne pas lancer un autre diagnostic tant que le précédent reste en attente de restauration.

La commande de reprise accepte uniquement l'original exact déclaré dans le profil de carte. Elle ne propose pas de nom de partition libre. Les commandes `build/package/deploy` de l'OS gardent le profil T40 en recherche jusqu'à validation de son véritable BSP.
