# Inventaire des artefacts embarqués

## Ressources portables

Le paquet autonome place les ressources sous `assets/t40-bundle/` :

- `camera/` : bridge HAL3 ARM64, bibliothèques compatibles, scripts ADB,
  sources C, blob hwpipeline original et patch déterministe ;
- `audio/` : daemon tinyalsa ARM64, scripts ADB et source C ;
- `persistence/` : autostart root-only, installateur data et preuve technique ;
- `boot-logo/` : bootanimation exacte de référence et son manifest.

Chaque contexte possède un `MANIFEST.sha256`; chaque bundle tablette possède
également un `runtime/tablet/SHA256SUMS`. Vérifier les deux niveaux avant
installation. Le manifest global du skill couvre tous les fichiers exportés.

```sh
"$SKILL_DIR/scripts/t40-agent-helper.sh" bundle-verify
```

## Éléments non embarqués

Le paquet ne contient volontairement pas :

- dumps `boot`, `system`, `vendor`, preloader ou partitions NVRAM/NVData ;
- image persistante `system` de 4 Gio ;
- APK YouTube/SoundCloud ou identifiants de comptes ;
- logs bruts, tombstones, captures utilisateur et répertoires de laboratoire ;
- partition MediaTek `logo` brute.

Les hashes historiques de récupération restent documentés dans
`persistence.md`, mais les fichiers doivent être obtenus séparément auprès du
propriétaire.

## Portabilité

Le skill vise précisément `k63v2_64_bsp` / MT6763 avec LineageOS 19.1 Android
12L et vendor Android 9 VNDK28. Ne pas considérer ses blobs comme universels
pour une autre révision T40, une autre GSI ou un autre capteur sans refaire
l'inventaire et les contrôles ABI.

Les bibliothèques stock dérivées du firmware MediaTek restent destinées à la
maintenance privée du matériel correspondant. Vérifier les droits de
redistribution avant de publier ce paquet dans un dépôt public.
