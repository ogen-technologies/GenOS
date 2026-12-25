# CRELANDER T40 — journal caméra HAL3

Les opérations documentées ici restent temporaires et réversibles. Aucune
partition, image stock, NVRAM, `system` ou `vendor` n'est modifiée.

## 2026-08-09 03:29–03:35 CEST — inventaire et validation du shim GraphicsEnv

- Hypothèse : le premier échec déterministe est l'ancien
  `libgraphicsenv.so` Android 9, qui importe des API `LIBC_PLATFORM` supprimées
  sous Android 12. Un shim retournant un namespace de pilote nul pourrait
  permettre au `libEGL.so` Android 9 de suivre son chemin de repli normal.
- État initial tablette : `adb shell id` retourne `uid=0(root)` et
  `context=u:r:su:s0`; `persist.vendor.mtkcam.aosp_hal_version` est vide;
  `camerahalserver` est `running`, PID 3848.
- Fichiers temporaires présents : `/data/local/tmp/probe64` et, dans
  `/data/local/tmp/compat28`, `libnativewindow.so`, `libEGL.so`,
  `libGLESv2.so`, `libgraphicsenv.so`.
- État host : dépôt propre selon `git status --short`; les copies Android 9
  temporaires sont des ELF AArch64 Android 28. SHA-256 du `libEGL.so` utilisé :
  `8d93113f1d54e67912311134465e4a957c3ee63d75b53993be2b81201ff30a51`.
- Audit ABI : `readelf -Ws`, `readelf -V` et `nm -D` montrent que ce
  `libEGL.so` importe uniquement `android_getDriverNamespace` depuis
  GraphicsEnv. Le symbole est une fonction globale non versionnée. Son
  `libgraphicsenv.so` Android 9 fournit ce symbole mais importe
  `android_create_namespace@LIBC_PLATFORM` et
  `android_get_exported_namespace@LIBC_PLATFORM`, absents du runtime Android
  12.
- Validation sémantique : le désassemblage de `libEGL.so` appelle
  `android_getDriverNamespace`, puis exécute immédiatement `cbz` sur le
  résultat. La source AOSP Pie `opengl/libs/EGL/Loader.cpp` confirme : si le
  namespace est nul, le loader appelle `load_system_driver`. La source
  `libs/graphicsenv/GraphicsEnv.cpp` confirme que la fonction d'origine peut
  normalement retourner `nullptr` lorsque le chemin ou le namespace SPHAL
  n'est pas disponible.
- Conclusion : un shim C AArch64 exportant uniquement la fonction non
  versionnée et retournant NULL est l'expérience suivante la plus ciblée. Le
  mélange d'un ancien `libdl`/linker Bionic reste explicitement exclu.
- État restauré : aucune modification de la tablette pendant cette étape;
  HAL vide et service stock resté actif.
- Prochaine étape : compiler le shim avec SONAME `libgraphicsenv.so`, inspecter
  entièrement son ELF, sauvegarder la bibliothèque temporaire actuelle, puis
  effectuer un unique probe sécurisé.

Sources AOSP Pie consultées :

- <https://android.googlesource.com/platform/frameworks/native/+/android-9.0.0_r61/opengl/libs/EGL/Loader.cpp>
- <https://android.googlesource.com/platform/frameworks/native/+/android-9.0.0_r61/libs/graphicsenv/GraphicsEnv.cpp>

## 2026-08-09 03:36–03:39 CEST — premier probe avec le shim

- Modification unique : remplacement de la seule copie temporaire
  `/data/local/tmp/compat28/libgraphicsenv.so` par le shim AArch64 (5 200
  octets, SHA-256
  `d4f75c1721948f776ce5f590c0059ca755e3aaf2266faba817cea6b31173b18d`).
  La copie précédente avait été sauvegardée pendant le diagnostic et son
  empreinte correspondait exactement à la copie Android 9 host. Ce doublon a
  ensuite été retiré du paquet exportable.
- Commande du probe :

  ```sh
  LD_LIBRARY_PATH=/data/local/tmp/compat28:/apex/com.android.vndk.v28/lib64:/vendor/lib64:/system/lib64 \
      /data/local/tmp/probe64
  ```

- Résultat : l'erreur `android_get_exported_namespace` disparaît. Aucun
  `cannot locate symbol`, aucun `dlopen failed` et aucun échec linker ne figure
  dans le log propre. `libmtkcam_modulefactory_aaa.so` se charge et enregistre
  ses onze modules. Les capteurs S5K3L2 et GC5025 sont tous deux détectés.
- Les anciens avertissements de symboles metadata absents persistent, mais le
  log ne contient cette fois ni `Bad metadata`, ni `Invalid argument`, ni
  `get DngInfo fail`.
- Le processus termine avec SIGSEGV (code shell 139), mais la pile est
  exclusivement un chemin de terminaison : `exit` -> `__cxa_finalize` ->
  `CameraDeviceManagerBase::~CameraDeviceManagerBase` -> destruction de la
  collection de `VirtEnumDevice`. Le crash n'a donc pas lieu dans
  `HIDL_FETCH_ICameraProvider` lui-même.
- Le tombstone contient en mémoire les noms
  `device@3.4/internal/0` et `device@3.4/internal/1`, preuve forte que les deux
  entrées HAL3.4 ont été construites avant la terminaison.
- État restauré : `persist.vendor.mtkcam.aosp_hal_version` vide;
  `camerahalserver` stock `running`, PID 4608; SELinux inchangé.
- Prochaine piste : relancer le même binaire sous PTY pour rendre stdout
  immédiatement visible et confirmer directement la valeur renvoyée par
  `HIDL_FETCH`, sans changer le compat layer.

## 2026-08-09 03:40–03:43 CEST — confirmation directe de HIDL_FETCH

- Aucun fichier ni bibliothèque n'a été changé. Le même probe a été relancé
  avec un PTY forcé (`adb shell -tt`) pour désactiver le buffering stdout.
- Résultat direct :

  ```text
  [+] HIDL_FETCH = 0x7378bcd590
  [*] requesting internal/0
  [+] provider = 0x747e80f0e0
  [+] 64-bit MediaTek provider instantiated
  ```

- Conclusion : `dlopen`, `dlsym` et
  `HIDL_FETCH_ICameraProvider("internal/0")` réussissent; le provider est non
  NULL. Les deux devices HAL 3.4 sont construits. Le défaut restant du probe
  est limité à la destruction globale après le retour de `main`; un service
  HIDL normal doit rester dans `joinRpcThreadpool` et n'emprunte pas ce chemin
  pendant son fonctionnement.
- État restauré : propriété HAL vide, service stock `running`, PID 4825.
- Prochaine piste : auditer les symboles/interfaces HIDL disponibles et
  construire un service 64 bits temporaire qui conserve le provider vivant,
  l'enregistre puis rejoint le threadpool vendor binder.

## 2026-08-09 03:44–03:50 CEST — service C 64 bits, résolution initiale

- Construction d'un exécutable C AArch64 Android 28 temporaire qui ne lie que
  `libc.so` et `libdl.so`. Il résout dynamiquement les points d'entrée HIDL et
  demande à la libc++ VNDK28 de construire elle-même le `std::__1::string` du
  nom de service; aucun objet `std::__ndk1` NDK n'est introduit.
- État de référence : le provider stock 32 bits est enregistré comme
  `android.hardware.camera.provider@2.4::ICameraProvider/internal/0`, PID 4825,
  mais `dumpsys media.camera` rapporte toujours zéro device.
- Premier lancement : échec avant `HIDL_FETCH`, car
  `dlsym(RTLD_DEFAULT, std::__1::basic_string::__init)` ne voit pas ce symbole
  faible. L'ELF VNDK28 l'exporte pourtant en visibilité DEFAULT, et le
  tombstone du probe confirme que cette exacte libc++ APEX est chargée.
- Conclusion : portée de lookup du linker Android pour les dépendances d'un
  `dlopen`, pas incompatibilité ABI. Correction minimale suivante : ouvrir
  explicitement libc++, libhidltransport et le binding camera.provider@2.4
  VNDK28 par leurs chemins APEX, puis faire `dlsym` sur chaque handle exact.
- État restauré : HAL vide, service stock `running`, PID 7606.

## 2026-08-09 03:51–04:00 CEST — CameraProvider 64 bits enregistré

- Le bridge C ouvre explicitement la libc++ VNDK28, `libhidltransport` et le
  binding `camera.provider@2.4`, résout les symboles sur leurs handles exacts,
  instancie le provider MediaTek puis appelle `registerAsService("internal/0")`.
- Résultat : `registerAsService status=0`, puis le processus reste vivant dans
  `joinRpcThreadpool`. Le binaire validé a pour SHA-256
  `18664b40de39b12a402fb466392c9ce7ef84b077b811bef825746039f6d12ae0`.
- La propriété HAL est vidée juste après l'enregistrement. Le provider reste
  fonctionnel avec `HAL=<>`, SELinux reste `Enforcing` et le service stock est
  arrêté.
- `dumpsys media.camera` rapporte deux devices normaux/publics : caméra 0
  arrière S5K3L2 avec flash et caméra 1 avant GC5025. Le framework les annonce
  comme `device@3.4/internal/0` et `/1`.
- Validation utilisateur : prévisualisation et photographie fonctionnelles
  sur les deux capteurs; flash arrière fonctionnel.

## 2026-08-09 04:01–04:25 CEST — isolation de l'échec vidéo

- Le mode vidéo 1080p de `com.android.camera2` échoue avant MediaRecorder :

  ```text
  MtkCam/ppl_context: [updateConfig] cannot find node 0x12 from configuration
  ConfigHandler ... err:-2(No such file or directory)
  PipelineModel configure -19
  configureStreamsLocked ... Function not implemented (-38)
  CAM_VideoModule: startPreview failed
  ```

- Un test séparé en qualité `medium` (720p) reproduit exactement la même
  erreur. La résolution, MediaRecorder et l'encodeur ne sont donc pas la cause.
  Les préférences ont ensuite été remises à `large` pour les deux caméras.
- Audit de `libcam3_hwpipeline.so` stock 64 bits :
  `configContextLocked_Pipeline` ajoute des arêtes vers le node ID `0x12`, qui
  correspond au P2 capture (`P2C`). En revanche,
  `configContextLocked_P2CNode` partage l'adresse `0x254a0` avec une fonction
  stub de huit octets (`mov w0, wzr; ret`). Le compilateur optimise donc son
  appel et aucun P2C node n'est jamais ajouté. Ce blob HAL3 64 bits était livré
  par le stock mais le service stock 32 bits utilisait Device1; cette branche
  HAL3 incomplète n'était vraisemblablement jamais exercée.
- Le P2 streaming (`P2S`) et ses arêtes vers JPEG existent réellement. Le
  correctif le plus étroit est donc d'ignorer uniquement les deux conditions
  qui ajoutent les arêtes vers le P2C inexistant, sans désactiver P2S/JPEG.

## 2026-08-09 04:26–04:33 CEST — vidéo corrigée et capture réelle validée

- Une copie temporaire de `libcam3_hwpipeline.so` a été créée. Deux
  instructions AArch64 seulement sont modifiées, après vérification stricte
  de la taille et des octets d'origine :
  - VA `0x2e144`, offset fichier `0x2b144`;
  - VA `0x2e2e4`, offset fichier `0x2b2e4`;
  - dans les deux cas, `ldr w9, [x8, #0x1c4]` devient `mov w9, wzr`.
- SONAME conservé : `libcam3_hwpipeline.so`. SHA-256 corrigé :
  `999ce53d7f752b8081e760e9ac6a4c379732aae671792eddbfbe70c8ed7460ca`.
  Source reproductible du patcher :
  `camera/source/patch_hwpipeline_no_p2c_edges.c`.
- Le provider charge la copie depuis le compat layer. Les deux caméras restent
  énumérées. Le mode vidéo 1080p s'ouvre sans `node 0x12`, sans échec de
  pipeline et sans `startPreview failed`.
- Validation utilisateur directe : le mode vidéo fonctionne.
- Validation instrumentée : enregistrement arrière de six secondes; encodeur
  AVC MediaTek démarré, audio AAC démarré, 139 frames vidéo et 216 buffers
  audio encodés. `MPEG4Writer` écrit le MOOV et termine avec `Status:0`; taille
  finale 10 349 589 octets. MediaStore déplace le fichier vers
  `/storage/emulated/0/Movies/VID_20260809_043127.3gpp`, URI
  `content://media/external_primary/video/media/22`, puis la galerie l'ouvre.
  Les éléments déterminants du log sont consignés ici; le log brut a ensuite
  été retiré du paquet exportable.
- Aucun `cannot locate symbol`, `dlopen failed`, `cannot find node`, crash ou
  exception fatale pendant ce test.

## 2026-08-09 04:34–04:45 CEST — bundle reproductible et repli sûr

- Inventaire : aucun Magisk, aucun `service.d`, aucun hook utilisateur dans
  `phh-on-data.sh` ou `phh-on-boot.sh`. Une activation autonome au boot
  nécessiterait donc de modifier une partition ou boot, ce qui reste exclu.
- Bundle exact validé installé dans `/data/local/tmp/t40-camera`, sous-dossier
  root `0700`. Le chemin `/data/local/t40-camera` a été rejeté par le linker
  namespace Android 12; le lanceur a alors vidé la propriété et restauré le
  service stock comme prévu. Aucun fichier système/vendor n'a été touché.
- Le chemin `/data/local/tmp/t40-camera` est nécessaire car le linker autorise
  depuis celui-ci le `dlopen` explicite du provider vendor. Le sous-dossier
  root protège les fichiers même si `/data/local/tmp` appartient à shell.
- `camera/runtime/host/start-camera64.sh` effectue `adb root`, vérifie
  `uid=0`, lance
  le helper tablette, impose HAL3 uniquement pendant `HIDL_FETCH`, vide
  toujours la propriété, puis exige deux caméras dans `dumpsys`.
- Le helper tablette arrête le service stock, tue un PID persistant si init
  reste en `stopping`, démarre le provider détaché et surveille
  `registerAsService status=0`. Toute erreur ou timeout vide la propriété,
  tue le provider 64 bits et redémarre le service stock.
- Test reproductible final réussi : PID 14911, provider chargé depuis le
  bundle durable, deux caméras énumérées, `HAL=<>`, stock `stopped`, SELinux
  `Enforcing`.
- État final : fonctionnement conservé. Aucune partition, image stock ou zone
  NVRAM/NVDATA n'a été écrite.

## 2026-08-09 04:49–04:55 CEST — helper autonome pour agents

- Création du skill `crelander-t40-camera` avec contrat de sécurité, solution
  connue, signatures d'échec et helper déterministe `status/install/start/
  verify/diagnose/restore`.
- Validation structurelle par `quick_validate.py` : succès.
- Test réel non mutatif de `status` et `verify` : deux caméras, PID 14911,
  propriété HAL vide et SELinux Enforcing.
- Skill exposé par lien dans `~/.codex/skills/crelander-t40-camera` afin qu'un
  prochain agent le découvre automatiquement. La source canonique reste dans
  `camera/skill/crelander-t40-camera`.

## 2026-08-09 05:08–05:18 CEST — nettoyage du paquet exportable

- Réorganisation par contexte sous `t40/camera` : runtime tablette, scripts
  hôte, sources reproductibles, skill et documentation.
- Suppression de 14 Mio d'artefacts non nécessaires au fonctionnement ou à la
  reconstruction : APK extrait, préférences de test, logs bruts, tombstone,
  bibliothèques ABI de comparaison, binaires expérimentaux et doublons.
- Conservation de l'ELF stock original `libcam3_hwpipeline.so` requis pour
  reproduire le patch vidéo. Le patcher régénère un fichier dont le SHA-256
  correspond exactement au runtime validé (`999ce53d...7460ca`).
- Mise à jour du lien global du skill vers la nouvelle destination et nouvelle
  validation structurelle réussie.
- Aucune opération effectuée sur la tablette pendant ce nettoyage; le bundle
  actif dans `/data/local/tmp/t40-camera` reste inchangé.
