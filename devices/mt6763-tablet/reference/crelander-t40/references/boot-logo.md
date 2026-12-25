# Logo MediaTek et bootanimation Android

## Distinguer les deux étapes

Le « logo de démarrage » peut désigner deux composants différents :

1. la partition brute MediaTek `logo`, affichée avant Android ;
2. `/product/media/bootanimation.zip`, animation lancée par Android.

Ne jamais modifier l'un lorsque la demande vise l'autre. Commencer par
`t40-agent-helper.sh logo-status` et demander une photo ou une description de
l'étape visée si elle reste ambiguë.

## État observé le 2026-08-10

- `/dev/block/by-name/logo -> /dev/block/mmcblk0p25`, taille 8 MiB ;
- SHA-256 de la partition logo :
  `aebcc55e6b007dd12593bf7fb919c2f1e7324acf2ec1a4d3a7dafaf5346a4337` ;
- bootanimation : `/product/media/bootanimation.zip`, 9 544 176 octets ;
- SHA-256 :
  `2a22ec2d12d5beaa98f8ef055ecda7f3a9cb90b4b148189a8d89d31a9e3c7db8` ;
- `desc.txt` : `1080 620 30`, séquences `part0` à `part4` ;
- toutes les entrées ZIP sont stockées sans compression, format attendu par
  le lecteur de bootanimation.

Ces empreintes identifient l'état actuel, pas un fichier universel pour un
autre T40. Une copie exacte de l'animation active est conservée dans
`assets/t40-bundle/boot-logo/runtime/product/bootanimation.zip`. Elle permet
une comparaison ou un rollback contrôlé, mais ne doit jamais être installée
automatiquement. Le fichier source ayant servi à générer ses frames n'est pas
conservé.

## Workflow bootanimation sûr

1. Extraire une copie de l'archive active avec `adb pull` et enregistrer son
   SHA-256 avant modification.
2. Valider `desc.txt`, dimensions de chaque PNG, noms séquentiels et absence
   de compression (`zip -0`).
3. Tester l'archive hors partition autant que possible et conserver une copie
   de rollback exacte.
4. Ne modifier `/product` qu'après autorisation explicite et plan de
   restauration, car l'installation actuelle n'offre pas un emplacement data
   prouvé pour surcharger cette animation.
5. Après redémarrage, vérifier l'animation complète puis le boot Android, ADB,
   SELinux, caméras et audio.

## Partition logo : barrière forte

Une écriture sur `/dev/block/by-name/logo` est un flash de partition. Ne jamais
l'effectuer dans un diagnostic ordinaire. Exiger simultanément : sauvegarde
brute exacte de la partition actuelle, format MediaTek confirmé, taille de
sortie exactement 8 MiB, SHA-256 archivé, alimentation stable, accès de
récupération mtkclient prouvé et consentement explicite de l'utilisateur.

Ne jamais toucher à `lk`, `lk2`, `preloader` ou `boot` pour changer seulement
un logo. Ne jamais prendre une image logo d'un autre téléphone au hasard.
