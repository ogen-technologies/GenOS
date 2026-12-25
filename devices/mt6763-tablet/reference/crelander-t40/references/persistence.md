# Persistance caméra et audio

## État prouvé le 11 août 2026

La T40 de référence démarre automatiquement :

- `camerahalserver64_cbridge`, avec deux caméras HAL 3.4 ;
- `t40_headset_gain`, routage jack/haut-parleur et cible casque `+6 dB` ;
- SELinux reste `Enforcing` ;
- `persist.vendor.mtkcam.aosp_hal_version` est vide après initialisation.

Deux boots consécutifs ont été observés sans `adb root` ni lanceur manuel. Une
application `com.android.camera2` a ensuite ouvert la caméra 0 et reçu des
frames.

## Architecture exacte

Le service existant `phh_on_boot`, déclaré dans `/system/etc/init/vndk.rc`, est
déclenché par `sys.boot_completed=1`. À la fin de
`/system/bin/phh-on-boot.sh`, un seul bloc est ajouté :

```sh
# T40_PERSISTENCE_BEGIN
if [ -x /data/local/tmp/t40-persistence/t40-autostart.sh ]; then
    /system/bin/runcon u:r:su:s0 /system/bin/sh \
        /data/local/tmp/t40-persistence/t40-autostart.sh
fi
# T40_PERSISTENCE_END
```

Le script PHH doit rester `root:shell`, mode `0755`, label
`u:object_r:phhsu_exec:s0`. SHA-256 validé de cette version :

```text
9c5be599d2d271afc04c9572bd28eec6dafe2d441dc79ef1a9eb668b437a8aac
```

Le lanceur et les bundles restent root `0700` sous `/data/local/tmp/t40-*`.
Il vérifie board `k63v2_64_bsp`, hardware `mt6763`, SDK 32, SELinux et les
sommes SHA-256 avant de lancer quoi que ce soit. Il est idempotent, borne ses
logs et vide toujours la propriété HAL temporaire.

## Vérification normale

```sh
t40-agent-helper.sh status
t40-agent-helper.sh persistence-verify
```

Le démarrage peut prendre environ 90 secondes avant ADB, puis le service PHH
environ 40 secondes. Ne pas lancer `post-boot` tant que `phh_on_boot=running`.

## Images de récupération de l'appareil traité

Répertoire privé créé sur la station ayant servi à la réparation, non inclus
dans le paquet :

Images exactes, en lecture seule :

```text
f9940de6849bd97317a08d307aede51afdade2cee6f1bd16e0eb7e87038efbd8  boot-original.img
768cbed239d97119910bf360aad584706e7ac125f4d510ee6253467a52e81424  system-original-current.img
98bc27333ebd9f02879953236801c4bd2ec3ff81929ecbade8c77e37470dfef0  system-t40-persistent-20260811.img
```

La partition `system` et les deux images system font exactement
`0x100000000` octets. L'image persistante a été validée par `e2fsck -fn`; la
sauvegarde originale n'a jamais été modifiée.

Ces images de 4 Gio et le dump `boot` ne sont volontairement pas inclus dans
le skill exportable. Le chemin ci-dessus est une information de provenance,
pas une dépendance portable. Avant tout rollback depuis une autre machine,
obtenir explicitement les images auprès du propriétaire et vérifier leurs
SHA-256.

Après boot, ne pas exiger que le hash brut de la partition montée reste celui
du fichier de flash : ext4 met à jour son compteur et sa date de montage. Sur
la validation actuelle, le compteur est passé de 17 à 19 tandis que UUID,
géométrie, espace libre, pied AVB et fichiers critiques sont restés cohérents.
Utiliser `persistence-verify` pour l'intégrité fonctionnelle et le hash exact du
hook.

## Récupération

Si seuls les fichiers `/data` manquent, réinstaller d'abord les bundles
caméra/audio/persistence; ne pas reflasher. Si `system` a été remplacé par une
mise à jour, reconstruire le hook sur une copie de la nouvelle image et refaire
les tests de domaine avant flash.

Pour revenir exactement à l'état pré-hook, flasher uniquement
`system-original-current.img`, après contrôle du numéro de série réel avec le
propriétaire, de `unlocked: yes` et de
`partition-size:system=0x100000000`. Ne jamais
flasher `preloader`, `boot`, `vendor`, NVRAM/NVData ou une autre partition pour
ce rollback.
