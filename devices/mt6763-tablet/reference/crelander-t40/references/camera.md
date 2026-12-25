# Caméras : solution prouvée

## Matériel et cause

- arrière S5K3L2 : ID kernel `0x30c2`, flash fonctionnel ;
- avant GC5025 : ID observé `0x5025` ;
- alimentation, I2C et drivers kernel fonctionnent.

Le service stock `/vendor/bin/hw/camerahalserver` est 32 bits. Il expose par
défaut Device1, retiré de CameraService Android 12. Forcer HAL3 lui fait
demander `libmtkcam_device3.so`, disponible uniquement en 64 bits. Ne jamais
copier cette bibliothèque dans `/vendor/lib`.

La chaîne fonctionnelle est :

```text
camerahalserver64_cbridge
  -> provider@2.4 MediaTek arm64
  -> libmtkcam_device3.so arm64
  -> device@3.4/internal/{0,1}
  -> CameraProviderManager Android 12
```

## Bundle validé

Le paquet canonique se trouve dans
`assets/t40-bundle/camera/runtime/tablet` et s'installe uniquement sous
`/data/local/tmp/t40-camera` :

```text
bin/camerahalserver64_cbridge
lib64/libnativewindow.so
lib64/libEGL.so
lib64/libGLESv2.so
lib64/libgraphicsenv.so
lib64/libcam3_hwpipeline.so
```

Ordre de bibliothèques obligatoire : bundle, VNDK28, vendor64, system64. Le
shim `libgraphicsenv.so` exporte seulement `android_getDriverNamespace()` et
retourne NULL. Ne jamais charger le vieux `libdl.so` Android 9.

Le `libcam3_hwpipeline.so` validé neutralise exactement les deux arêtes vers le
nœud P2C inexistant `0x12`. Le recréer uniquement avec
`assets/t40-bundle/camera/source/patch_hwpipeline_no_p2c_edges.c`, qui vérifie
taille et octets originaux avant écriture.

## Procédure

```sh
"$SKILL_DIR/scripts/t40-agent-helper.sh" status
"$SKILL_DIR/scripts/t40-agent-helper.sh" camera-install  # si absent/différent
"$SKILL_DIR/scripts/t40-agent-helper.sh" camera-start
"$SKILL_DIR/scripts/t40-agent-helper.sh" camera-verify
```

Après un reboot, attendre la fin de `phh_on_boot`, puis lancer
`persistence-verify`. `camera-start` reste le fallback si le hook ou le bundle
est absent. Le lancement force HAL3 seulement pendant la construction, vide
ensuite la propriété et restaure automatiquement le service stock si deux
caméras ne sont pas énumérées.

## Signatures utiles

| Signature | Interprétation | Action |
|---|---|---|
| `Unsupported HIDL device HAL major version 1` | Device1 stock atteint Android 12 | utiliser le bridge arm64 |
| `libmtkcam_device3.so not found` en 32 bits | HAL3 forcé dans le mauvais processus | vider la propriété, utiliser le bridge |
| symbole `unwindstack::Maps::~Maps` absent | mauvais libunwindstack | prioriser VNDK28 |
| `sp_report_stack_pointer` | nativewindow Android 12 mélangé à VNDK28 | utiliser le Pie `libnativewindow` validé |
| `atrace_get_enabled_tags` | EGL Android 12 mélangé à VNDK28 | utiliser la paire Pie EGL/GLESv2 |
| `android_get_exported_namespace@LIBC_PLATFORM` | ancien GraphicsEnv complet chargé | utiliser le shim minimal, jamais l'ancien libdl |
| `cannot find node 0x12` | graphe P2C stock cassé | utiliser le hwpipeline patché validé |

Déjà éliminés sans nouvelle preuve : option PHH « Expose all cameras »,
`persist.vendor.camera.HAL3.enabled=1`, SELinux permissif, recherche d'un
Device3 32 bits stock, simple patch du test de version Device1 et réduction
vidéo 1080p vers 720p.

## Critères de réussite

Exiger deux devices dans `dumpsys media.camera`, provider détaché avec
`PPid: 1`, propriété HAL vide et SELinux Enforcing. Tester réellement photo
arrière/avant, flash, enregistrement vidéo, finalisation, fichier lisible et
lecture. Une preview vidéo seule ne suffit pas.

Rollback : utiliser `camera-restore`. Le service stock est alors sûr mais peut
revenir à zéro caméra sous Android 12.
