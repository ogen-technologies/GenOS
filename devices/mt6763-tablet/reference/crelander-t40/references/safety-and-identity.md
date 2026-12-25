# Sécurité, identité et récupération

## Identité matérielle obligatoire

Avant toute écriture ou changement d'état :

```sh
adb devices -l
adb root
adb wait-for-device
adb shell id
adb shell 'getprop ro.product.board; getprop ro.hardware; getprop ro.build.version.release'
```

Continuer seulement avec :

- `uid=0(root)` et contexte observé `u:r:su:s0` ;
- board `k63v2_64_bsp` ;
- hardware `mt6763` ;
- Android actuel `12` / SDK 32 lorsque la tâche vise cette installation.

Le modèle GSI `Phh-Treble vanilla` n'identifie pas le matériel. Si plusieurs
appareils sont visibles, sélectionner explicitement le bon numéro de série via
`ANDROID_SERIAL`. Ne jamais utiliser `sudo adb`.

## Faits matériels prouvés

- CRELANDER T40_EU, MediaTek MT6763 / Helio P23, arm64.
- Stock Android 9, SDK/VNDK 28, first API 28.
- GSI actuelle LineageOS 19.1 Android 12L.
- Environ 29,12 Gio utilisables sur eMMC nominale 32 GB ; les annonces
  128 GB / 12 GB / Android 13 sont fausses.
- Pas d'A/B, pas de dynamic partitions et pas de partition GPT `vbmeta`.
- Bootloader déverrouillé, verified boot orange.

## Frontières absolues

Ne pas flasher ni effacer `boot`, `preloader`, `lk/lk2`, `system`, `vendor`,
`userdata`, `metadata`, `nvram`, `nvdata`, `nvcfg`, `protect1/protect2` ou
`product_info` sans demande explicite, preuve forte et plan de récupération.
Ne jamais modifier les sauvegardes stock brutes.

Conserver les montages stock en lecture seule `ro,noload` :

- `/mnt/t40-stock-system` ;
- `/mnt/t40-stock-vendor`.

Utiliser `sudo` seulement pour lire ces montages côté Ubuntu. Si une
vérification ext4 est indispensable, employer uniquement `e2fsck -fn`.

Ne pas remonter les partitions Android en écriture, mélanger arbitrairement
des blobs d'un autre appareil, désactiver SELinux durablement ou remplacer
Bionic Android 12 par Android 9.

## Méthode sûre

- Préférer `/data/local/tmp/t40-camera` et `/data/local/tmp/t40-audio`.
- Vérifier les SHA-256 avant exécution.
- Garder SELinux `Enforcing` dans l'état normal.
- Une modification, un test, une conclusion.
- Ne jamais laisser une propriété temporaire comme
  `persist.vendor.mtkcam.aosp_hal_version=3` après un test.
- Ne pas confondre un PID obsolète après reboot avec un daemon actif ; vérifier
  `/proc/PID/status` et la ligne de commande exacte.

## Sauvegardes historiques

Les dumps bruts d'origine ont été créés avant les modifications, notamment
`preloader.bin`, `boot.bin`, `vendor.bin` et `system.bin`. Les utiliser pour
comparer, jamais comme fichiers de travail modifiables. Résoudre leur chemin
réel sur l'hôte avant toute opération ; ne pas supposer qu'un ancien chemin est
encore monté ou disponible.

Pour l'appareil de référence, des dumps exacts de `boot` et du `system` courant
ont aussi été créés avant le hook permanent le 11 août 2026. Leurs SHA-256 sont
consignés dans `persistence.md`; les fichiers privés ne sont pas embarqués. Ne
jamais modifier ces originaux; toute reconstruction doit partir d'une copie
distincte.
