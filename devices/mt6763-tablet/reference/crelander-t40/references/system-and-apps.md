# Système, applications et maintenance

## Installation actuelle

- LineageOS 19.1 non officiel, Android 12L / SDK 32, GSI arm64 `bvN` ;
- vendor stock Android 9 / VNDK28 ;
- system-as-root, sans A/B ni dynamic partitions ;
- SELinux doit rester Enforcing ;
- ADB root est disponible sur cette build userdebug.

Ne pas remplacer la GSI ou reflasher une partition simplement pour résoudre
un problème applicatif, caméra, audio ou animation tant qu'une solution data
réversible existe.

## Applications par ADB

Avant installation, confirmer le bon T40 via board/hardware et inspecter l'APK
local : source, empreinte, package, version et ABI. Préférer un APK universel
ou arm64 compatible Android 12. Ne pas télécharger au hasard des APK système
privilégiés ou des bundles incomplets.

Installation standard :

```sh
adb install -r --user 0 /chemin/application.apk
adb shell pm list packages | rg 'youtube|soundcloud'
adb shell pm path NOM_DU_PACKAGE
```

Pour un split APK, installer tous les splits cohérents du même build avec
`adb install-multiple -r`; ne pas mélanger versions ou signatures. Si une app
échoue, inspecter d'abord la sortie `adb install` et logcat plutôt que de
désactiver les contrôles Android.

YouTube et SoundCloud ont déjà été testés avec succès au cours du travail, mais
aucun APK canonique ni empreinte validée n'est conservé dans le paquet actuel.
Leur absence dans `apps-status` signifie qu'il faut repartir d'une source APK
fiable, pas inventer un ancien fichier.

## Contrôle post-redémarrage

Après chaque reboot :

1. attendre `sys.boot_completed=1`, puis la fin de `phh_on_boot` ;
2. vérifier identité, root et SELinux ;
3. exécuter `t40-agent-helper.sh persistence-verify` ;
4. tester Wi-Fi, Bluetooth, jack, haut-parleurs et applications utiles ;
5. tester réellement photo et vidéo si les caméras sont nécessaires.

`post-boot` est seulement un fallback manuel. L'absence des deux processus une
fois `phh_on_boot=stopped` signale désormais un bundle absent/corrompu ou un
hook perdu après remplacement de `system`.

## Collecte de preuves

Utiliser `getprop`, `dumpsys`, `logcat -c` suivi d'une reproduction propre,
`readelf`, `nm`, `strings` et `sha256sum`. Éviter les logs gigantesques :
conserver la première erreur déterministe, le code retour, la restauration et
la prochaine hypothèse.
