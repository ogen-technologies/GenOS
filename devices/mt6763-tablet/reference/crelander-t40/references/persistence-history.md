# Journal technique — persistance T40

## 2026-08-11 — état initial

- Hypothèse : les correctifs caméra/audio validés disparaissent au reboot car
  leurs processus sous `/data` ne disposent d'aucun lanceur automatique.
- Résultat : aucun Magisk, `service.d` ou hook root générique. Le service PHH
  existant `phh_on_boot` est déclenché par `sys.boot_completed=1` et exécute
  `/system/bin/phh-on-boot.sh` sous le domaine `phhsu_daemon`.
- Conclusion : conserver toute la logique sous `/data` et ajouter seulement un
  appel balisé au script PHH est la modification minimale.

## Sauvegardes avant écriture

- `boot`, 33 554 432 octets, SHA-256
  `f9940de6849bd97317a08d307aede51afdade2cee6f1bd16e0eb7e87038efbd8`.
- `system`, 4 294 967 296 octets, SHA-256
  `768cbed239d97119910bf360aad584706e7ac125f4d510ee6253467a52e81424`.
- Hashes relus sur les blocs de la tablette et sur les fichiers hôte :
  identiques. Originaux passés en lecture seule.

## Tests sans écriture de partition

1. Exécution directe via
   `runcon u:r:phhsu_daemon:s0 runcon u:r:su:s0` : 2 caméras et audio OK.
2. Un bind mount depuis `/data` a été refusé par `execve` init : limitation du
   support source, sans AVC pertinent. Le bind a été retiré et le hash système
   original restauré.
3. Même script depuis un tmpfs exécutable, label
   `u:object_r:phhsu_exec:s0`, lancé par le vrai service init : service actif
   48 s, puis 2 caméras, audio actif, HAL vide, SELinux Enforcing.

## Construction hors ligne

- Travail exclusivement sur une copie du dump `system` exact.
- Le script PHH tient dans son bloc ext4 existant. Seul ce bloc a été remplacé
  et la taille d'inode passée de 1966 à 2188 octets.
- Inode 541, propriétaire `0:2000`, mode `0755`, label SELinux, timestamps et
  extent 57806 préservés.
- Contenu extrait après patch identique octet pour octet au script testé.
- `e2fsck -fn` complet : aucune erreur.
- Image finale SHA-256 :
  `98bc27333ebd9f02879953236801c4bd2ec3ff81929ecbade8c77e37470dfef0`.

## Flash et validation

- Fastboot : numéro de série explicitement validé contre l'appareil connecté,
  `unlocked: yes`, `secure: no`, taille `system=0x100000000`.
- Flash unique : `system`, 20 segments, tous `OKAY`, aucune autre partition.
- Premier boot sans ADB root : `phh_on_boot` a lancé provider et audio;
  `dumpsys media.camera` a montré 2 devices HAL 3.4.
- `com.android.camera2` a ouvert la caméra 0 (`Status: ok`) avec client actif et
  dernières frames présentes dans `dumpsys`.
- Second boot sans ADB root : même résultat automatique, HAL vide et SELinux
  Enforcing.

### Hash brut après boot

Le SHA-256 brut du bloc `system` après les deux boots est différent du fichier
de flash, ce qui est normal pour cet ext4 monté : le `mount count` est passé de
17 à 19 et la date de dernier montage a été actualisée. UUID, géométrie,
comptes de blocs/inodes libres et caractéristiques ext4 sont identiques. Le
vieux pied `AVBf` est toujours présent et identique octet pour octet; les
fichiers critiques, notamment le hook, ont leurs hashes attendus. Ne jamais
reflasher uniquement parce que le hash d'une partition ext4 montée diffère de
son image hors ligne.

## Rollback

Restaurer uniquement le dump `system` original après validation stricte du
numéro de série et de la taille de partition. Ne jamais flasher `boot`, vendor,
preloader, NVRAM/NVData ou userdata pour retirer ce hook.
